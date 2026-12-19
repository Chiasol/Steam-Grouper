import crypto from 'node:crypto';

export class UserError extends Error {
  constructor(message, code = 'USER_ERROR') {
    super(message);
    this.code = code;
  }
}

const jobs = new Map();
let active = null;

function publicJob(job) {
  return {
    id: job.id,
    kind: job.kind,
    done: job.done,
    stage: job.stage,
    pct: job.pct,
    message: job.message,
    error: job.error,
    code: job.code,
    state: job.state,
    startedAt: new Date(job.startedAt).toISOString(),
    canCancel: !job.done,
    cancelled: !!job.cancelled,
    estimate: job.estimate || null,
  };
}

function prune() {
  if (jobs.size <= 20) return;
  for (const [id, j] of jobs) {
    if (jobs.size <= 20) break;
    if (j.done) jobs.delete(id);
  }
}

function cancelError() {
  const e = new Error('任务已取消');
  e.code = 'CANCELLED';
  return e;
}

/**
 * 启动一个后台任务。同一时间只跑一个：
 * - ifBusy='reuse'（扫描用）：已有任务在跑时直接返回它的 id；
 * - ifBusy='reject'（总览分析用）：已有任务在跑时抛 JOB_BUSY。
 * work(job) 可返回结束时给用户看的提示文字；任务支持取消（job.signal / job.throwIfCancelled()）。
 */
export function runJob(kind, work, { ifBusy = 'reuse', estimate = null } = {}) {
  if (active && !active.done) {
    if (ifBusy === 'reuse') return { jobId: active.id, running: true };
    throw new UserError('有任务正在进行，请等它完成后再试。', 'JOB_BUSY');
  }
  const controller = new AbortController();
  const job = {
    id: crypto.randomUUID().slice(0, 8),
    kind,
    done: false,
    cancelled: false,
    stage: 'start',
    pct: 0,
    message: '',
    error: null,
    code: null,
    state: null,
    estimate: estimate || null,
    startedAt: Date.now(),
    controller,
    signal: controller.signal,
    throwIfCancelled() {
      if (job.cancelled || controller.signal.aborted) throw cancelError();
    },
    update(stage, pct, message) {
      if (job.cancelled) return;
      if (stage) job.stage = stage;
      job.pct = Math.min(100, Math.max(0, Math.round(Number(pct) || 0)));
      if (message != null) job.message = String(message);
    },
  };
  jobs.set(job.id, job);
  prune();
  active = job;

  Promise.resolve()
    .then(() => work(job))
    .then((finalMessage) => {
      job.done = true;
      if (job.cancelled) {
        job.stage = 'cancelled';
        job.code = 'CANCELLED';
        job.error = '任务已取消';
        job.message = '已取消';
        return;
      }
      job.pct = 100;
      job.stage = 'done';
      if (typeof finalMessage === 'string' && finalMessage) job.message = finalMessage;
      else if (!job.message) job.message = '完成';
    })
    .catch((e) => {
      job.done = true;
      const cancelled = job.cancelled || (e && (e.code === 'CANCELLED' || e.name === 'AbortError'));
      if (cancelled) {
        job.cancelled = true;
        job.stage = 'cancelled';
        job.code = 'CANCELLED';
        job.error = '任务已取消';
        job.message = '已取消';
        return;
      }
      job.stage = 'error';
      job.error = e && e.message ? e.message : String(e);
      job.code = (e && e.code) || 'ERROR';
    });

  return { jobId: job.id, running: true };
}

export function getJob(id) {
  const job = jobs.get(String(id || ''));
  return job ? publicJob(job) : null;
}

/** 取消正在运行的任务（中止大模型请求，并在下一个检查点停止） */
export function cancelJob(id = '') {
  const cur = active;
  if (!cur || cur.done) {
    throw new UserError('当前没有正在运行的任务。', 'NO_JOB');
  }
  const wanted = String(id || '').trim();
  if (wanted && cur.id !== wanted) {
    const job = jobs.get(wanted);
    if (!job) throw new UserError('任务不存在或已过期。', 'NO_JOB');
    return { jobId: job.id, alreadyDone: !!job.done };
  }
  if (cur.cancelled) return { jobId: cur.id, cancelling: true };
  cur.cancelled = true;
  cur.message = '正在取消任务…';
  try {
    cur.controller.abort();
  } catch {}
  return { jobId: cur.id, cancelling: true };
}

/** 是否有后台任务正在运行（写盘类同步接口用来避免与扫描/方案任务冲突） */
export function isJobActive() {
  return !!(active && !active.done);
}

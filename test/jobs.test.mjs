import test from 'node:test';
import assert from 'node:assert/strict';
import { runJob, getJob, cancelJob } from '../server/jobs.js';

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitDone(id, timeoutMs = 2000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    const j = getJob(id);
    if (j && j.done) return j;
    await wait(10);
  }
  throw new Error('任务等待超时：' + id);
}

test('任务取消：abort 信号发出，任务标记为 cancelled / CANCELLED 而不是失败', async () => {
  let aborted = false;
  const r = runJob('t-cancel', async (job) => {
    job.update('work', 20, '进行中');
    job.signal.addEventListener('abort', () => {
      aborted = true;
    });
    await wait(200);
    job.throwIfCancelled();
    return '不应到这里';
  });
  await wait(20);
  const running = getJob(r.jobId);
  assert.equal(running.done, false);
  assert.equal(running.canCancel, true);
  assert.equal(running.message, '进行中');

  const c = cancelJob(r.jobId);
  assert.equal(c.jobId, r.jobId);
  assert.equal(c.cancelling, true);
  await wait(10);
  assert.equal(aborted, true);
  // 任务主体在下一个检查点（await 结束后 throwIfCancelled）退出
  const j = await waitDone(r.jobId);
  assert.equal(j.done, true);
  assert.equal(j.cancelled, true);
  assert.equal(j.stage, 'cancelled');
  assert.equal(j.code, 'CANCELLED');
  assert.equal(j.error, '任务已取消');
  assert.equal(j.canCancel, false);
});

test('取消已结束的任务 / 没有任务时的返回与错误码', async () => {
  // 当前没有任务
  assert.throws(() => cancelJob(), (e) => e.code === 'NO_JOB');
  assert.throws(() => cancelJob('nope-999'), (e) => e.code === 'NO_JOB');

  const done = runJob('t-done', async () => '完成');
  assert.equal((await waitDone(done.jobId)).message, '完成');
  // 没有运行中的任务时，取消任何 id 都报 NO_JOB
  assert.throws(() => cancelJob(done.jobId), (e) => e.code === 'NO_JOB');

  // 有别的任务在跑时，按 id 取消一个已结束的旧任务：不影响当前任务，只返回 alreadyDone
  const running = runJob(
    't-run',
    async (job) => {
      await wait(60);
      job.throwIfCancelled();
      return 'ok';
    },
    { ifBusy: 'reject' },
  );
  const c = cancelJob(done.jobId);
  assert.equal(c.alreadyDone, true);
  assert.equal(c.jobId, done.jobId);
  assert.equal(getJob(running.jobId).done, false);
  const fin = await waitDone(running.jobId);
  assert.equal(fin.message, 'ok');
  assert.equal(fin.cancelled, false);
});

test('任务取消：estimate 随任务透出；上游 AbortError 也归为取消', async () => {
  const est = { calls: 3, tokens: 1200, games: 60, note: '粗估' };
  const r = runJob(
    't-est',
    async () => {
      await wait(60);
      const e = new Error('This operation was aborted');
      e.name = 'AbortError';
      throw e;
    },
    { estimate: est },
  );
  assert.deepEqual(getJob(r.jobId).estimate, est);
  await wait(10);
  // 主动取消（signal 已 abort，模拟大模型请求被中止后抛 AbortError）
  cancelJob(r.jobId);
  const j = await waitDone(r.jobId);
  assert.equal(j.done, true);
  assert.equal(j.code, 'CANCELLED');
  assert.equal(j.error, '任务已取消');
});

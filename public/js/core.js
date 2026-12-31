/* 基础工具、共享状态、接口请求与格式化（原生 ES module，无构建） */
export const $ = (sel, root = document) => root.querySelector(sel);
export const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export const esc = (s) =>
  String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

export const PRESETS = {
  deepseek: { baseUrl: 'https://api.deepseek.com/v1', model: 'deepseek-chat' },
  openai: { baseUrl: 'https://api.openai.com/v1', model: 'gpt-4o-mini' },
  qwen: { baseUrl: 'https://dashscope.aliyuncs.com/compatible-mode/v1', model: 'qwen-plus' },
  moonshot: { baseUrl: 'https://api.moonshot.cn/v1', model: 'moonshot-v1-8k' },
  siliconflow: { baseUrl: 'https://api.siliconflow.cn/v1', model: 'deepseek-ai/DeepSeek-V3' },
  ollama: { baseUrl: 'http://127.0.0.1:11434/v1', model: 'qwen2.5:7b' },
  custom: null,
};

/** 服务端状态（整体替换；其它模块用 import { S } 读取实时绑定） */
export let S = null;
export function setS(next) {
  S = next;
}

export const ui = {
  tab: 'pending',
  token: '',
  polling: false,
  currentJob: null,
  picked: new Set(),
  settingsDirty: false,
  modalWanted: false,
  lastForce: false,
  openExpect: new Set(),
  openRemoved: new Set(),
  expectDrafts: new Map(),
  rulesDirty: false,
  toastTimer: null,
  quitting: false,
};

export const APPLY_KINDS = { suggestions: '采用建议', regroup: '按规则重置', restore: '恢复备份', undo: '撤销采用' };
export const EXAMPLE_RULES =
  '按核心玩法/题材把全部游戏分成 8–12 组，每款游戏只进一个组：\n' +
  '- 有明确玩法的（Roguelite、Metroidvania、双人合作、卡牌构筑等）单列成组；\n' +
  '- 同一系列满 3 款单独成组，不足 3 款并到最接近的玩法组；\n' +
  '- 不设「其他」「杂项」组，每款游戏都必须落到最贴近的组；\n' +
  '- 组名沿用现有分组的命名风格。';

export async function api(path, body, _retried = false) {
  const headers = {};
  if (body !== undefined) {
    headers['Content-Type'] = 'application/json';
    if (ui.token) headers['X-SG-Token'] = ui.token;
  }
  const opt = body === undefined ? {} : { method: 'POST', headers, body: JSON.stringify(body) };
  let res;
  try {
    res = await fetch(path, opt);
  } catch {
    const err = new Error('本地服务未响应，请确认程序仍在运行');
    err.code = 'NETWORK';
    throw err;
  }
  let data = null;
  try {
    data = await res.json();
  } catch {}
  if (data && typeof data.csrfToken === 'string') ui.token = data.csrfToken;
  if (!res.ok) {
    // 服务重启后令牌会变：拿到新令牌后自动重试一次，用户不用手动刷新
    if (!_retried && body !== undefined && data && data.code === 'BAD_TOKEN') {
      try {
        const st = await fetch('/api/state').then((r) => r.json());
        if (st && typeof st.csrfToken === 'string') {
          ui.token = st.csrfToken;
          return api(path, body, true);
        }
      } catch {}
    }
    const err = new Error((data && data.error) || `请求失败（${res.status}）`);
    if (data && data.code) err.code = data.code;
    err.status = res.status;
    throw err;
  }
  return data;
}

export function toast(msg, isErr = false) {
  const el = $('#toast');
  el.textContent = msg;
  el.className = 'toast' + (isErr ? ' err' : '');
  el.hidden = false;
  clearTimeout(ui.toastTimer);
  ui.toastTimer = setTimeout(
    () => {
      el.hidden = true;
    },
    isErr ? 5200 : 2600,
  );
}

export function fmtPlaytime(min) {
  const m = Number(min) || 0;
  if (m < 60) return `${m} 分钟`;
  const h = m / 60;
  return h >= 100 ? `${Math.round(h)} 小时` : `${h.toFixed(1)} 小时`;
}
export function fmtTime(iso) {
  if (!iso) return '—';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return String(iso);
  return d.toLocaleString('zh-CN', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' });
}
export function confLabel(c) {
  return c === 'high' ? '把握大' : c === 'medium' ? '把握中等' : '把握低';
}

export function setPill(running) {
  const p = $('#steamPill');
  if (!p) return;
  p.className = 'pill ' + (running ? 'pill-run' : 'pill-ok');
  p.textContent = running ? 'Steam 正在运行 · 扫描前请退出' : 'Steam 未运行 · 可以扫描';
}

export async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    try {
      document.execCommand('copy');
    } catch {}
    ta.remove();
  }
}

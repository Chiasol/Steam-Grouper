/**
 * 外网请求的网络层：Steam 接口在国内直连经常超时，这里负责
 * 1) 解析可用代理（设置页手动指定 / 环境变量 / Windows 系统代理）；
 * 2) 统一走代理（undici ProxyAgent，运行时切换，不需要重开程序）；
 * 3) 超时 / 网络错误 / 429 / 5xx 自动重试。
 *
 * 只给 Steam 相关请求用：本地 127.0.0.1 的请求和用户自己配置的大模型接口不经过这里，
 * 避免把本地流量错误地送进代理。
 */
import { execFileSync } from 'node:child_process';

const DEFAULT_TIMEOUT_MS = 20000;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** 把「host:port」/「http://host:port」/「https://...」规整成代理 URL；无效或不支持的类型返回 '' */
export function parseProxyUrl(raw) {
  const s = String(raw || '').trim();
  if (!s) return '';
  if (/^socks/i.test(s)) return ''; // 只支持 HTTP(S) 代理
  let u;
  try {
    u = new URL(/^[a-z][a-z0-9+.-]*:\/\//i.test(s) ? s : `http://${s}`);
  } catch {
    return '';
  }
  if (!/^https?:$/.test(u.protocol) || !u.hostname) return '';
  return `${u.protocol}//${u.host}`;
}

/** 解析 Windows 注册表 ProxyServer 值，例如「127.0.0.1:7897」或「http=...;https=...」 */
export function parseProxyServer(raw) {
  const s = String(raw || '').trim();
  if (!s) return '';
  let picked = s;
  if (s.includes('=')) {
    const map = {};
    for (const part of s.split(';')) {
      const i = part.indexOf('=');
      if (i > 0) map[part.slice(0, i).trim().toLowerCase()] = part.slice(i + 1).trim();
    }
    picked = map.https || map.http || '';
  }
  return parseProxyUrl(picked);
}

/** 读取当前 Windows 用户的系统代理（Internet 选项 / 大多数代理软件默认会设置它） */
export function detectWindowsSystemProxy({ execFileSyncImpl = execFileSync } = {}) {
  try {
    const txt = String(
      execFileSyncImpl(
        'reg',
        ['query', 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings'],
        { encoding: 'latin1', windowsHide: true, timeout: 4000 },
      ) || '',
    );
    const enabled = /ProxyEnable\s+REG_DWORD\s+(0x[0-9a-f]+|\d+)/i.exec(txt);
    if (!enabled || Number(enabled[1]) !== 1) return '';
    const server = /ProxyServer\s+REG_SZ\s+([^\r\n]+)/i.exec(txt);
    if (!server) return '';
    return parseProxyServer(server[1]);
  } catch {
    return '';
  }
}

/**
 * 决定这次用哪个代理。优先级：
 * 1) 设置页的值（空 / auto = 自动；direct / off = 强制直连；具体的代理地址）；
 * 2) 环境变量 SG_PROXY，其次 HTTPS_PROXY / HTTP_PROXY；
 * 3) Windows 系统代理；
 * 4) 直连。
 * 返回 { proxyUrl, source, note }，source 用于界面显示。
 */
export function resolveProxySetting(explicitValue, opts = {}) {
  const env = opts.env || process.env;
  const raw = String(explicitValue ?? '').trim();
  if (raw && !/^auto$/i.test(raw)) {
    if (/^(off|none|direct|直连)$/i.test(raw)) {
      return { proxyUrl: '', source: 'off', note: '已按设置强制直连' };
    }
    if (/^socks/i.test(raw)) {
      return { proxyUrl: '', source: 'off', note: '不支持 SOCKS 代理，已直连' };
    }
    const u = parseProxyUrl(raw);
    if (u) return { proxyUrl: u, source: 'config', note: '' };
    return { proxyUrl: '', source: 'off', note: `代理地址格式不对（应为 http://主机:端口），已直连` };
  }

  for (const key of ['SG_PROXY', 'HTTPS_PROXY', 'https_proxy', 'HTTP_PROXY', 'http_proxy']) {
    const v = String(env[key] || '').trim();
    if (!v || /^socks/i.test(v)) continue;
    const u = parseProxyUrl(v);
    if (u) return { proxyUrl: u, source: `env:${key}`, note: '' };
  }

  // 启动器（launcher.ps1）读取 Windows 系统代理后传进来的值
  const sysEnv = String(env.SG_SYSTEM_PROXY || '').trim();
  if (sysEnv) {
    const u = parseProxyUrl(sysEnv);
    if (u) return { proxyUrl: u, source: 'system', note: '' };
  }

  if ((opts.platform || process.platform) === 'win32') {
    const detect = opts.detectSystemProxy || detectWindowsSystemProxy;
    const u = detect(opts);
    if (u) return { proxyUrl: u, source: 'system', note: '' };
  }

  return { proxyUrl: '', source: 'direct', note: '' };
}

let current = { proxyUrl: '', source: 'direct', note: '', active: false, error: '' };
let agent = null;
let undiciMod = null;
let undiciTried = false;

async function loadUndici() {
  if (undiciTried) return undiciMod;
  undiciTried = true;
  try {
    undiciMod = await import('undici');
  } catch {
    undiciMod = null;
  }
  return undiciMod;
}

/** 根据配置启用/更新代理（可在设置保存后随时调用；不传 opts 时探测本机系统代理） */
export async function configureProxy(value, opts = {}) {
  const resolved = resolveProxySetting(value, opts);
  if (agent && current.active && current.proxyUrl === resolved.proxyUrl && resolved.proxyUrl) {
    current = { ...resolved, active: true, error: '' };
    return getProxyInfo();
  }
  current = { ...resolved, active: false, error: '' };
  if (!resolved.proxyUrl) {
    agent = null;
    return getProxyInfo();
  }
  const mod = await loadUndici();
  if (!mod || typeof mod.ProxyAgent !== 'function') {
    agent = null;
    current.error = '缺少 undici 依赖，无法使用代理（请重新运行 launcher.ps1 安装依赖）';
    return getProxyInfo();
  }
  try {
    agent = new mod.ProxyAgent(resolved.proxyUrl);
    current.active = true;
  } catch (e) {
    agent = null;
    current.error = `代理地址无法使用：${e.message}`;
  }
  return getProxyInfo();
}

/** 当前网络层状态，供 /api/state 与设置页显示 */
export function getProxyInfo() {
  return {
    proxyUrl: current.proxyUrl,
    source: current.source,
    note: current.note || '',
    active: !!agent && current.active,
    error: current.error || '',
  };
}

/** 发一个走代理（若已启用）的请求；未启用代理时退回 Node 自带 fetch */
export async function netFetch(url, opts = {}) {
  if (agent) {
    const mod = undiciMod || (await loadUndici());
    if (mod && typeof mod.fetch === 'function') {
      return mod.fetch(url, { ...opts, dispatcher: agent });
    }
  }
  return fetch(url, opts);
}

/** 把异常翻译成简短中文原因（超时、解析失败、连接被拒等） */
export function netErrorReason(e) {
  if (!e) return '未知错误';
  const cause = e.cause || {};
  const code = String(cause.code || e.code || '');
  if (e.name === 'TimeoutError' || e.name === 'AbortError' || /TIMEOUT/i.test(code)) return '连接超时';
  if (code === 'ENOTFOUND' || code === 'EAI_AGAIN') return '域名解析失败';
  if (code === 'ECONNREFUSED') return '连接被拒绝';
  if (/ECONNRESET|UND_ERR_SOCKET|EPIPE/.test(code)) return '连接被重置';
  if (/CERT|TLS|SSL/i.test(code) || /certificate/i.test(String(e.message || ''))) return 'HTTPS 证书校验失败';
  return code || String(e.message || '网络错误').slice(0, 80);
}

function isRetryableStatus(status) {
  return status === 429 || status >= 500;
}

/**
 * 带重试的请求：网络异常 / 超时 / HTTP 429 / 5xx 重试，4xx 其余不重试。
 * 每次尝试都带独立的超时信号；外部传入的 opts.signal 仍有效。
 * retry: { attempts=3, timeoutMs=20000, delayMs=700, fetchImpl, sleep }
 */
export async function fetchWithRetry(url, opts = {}, retry = {}) {
  const attempts = Math.max(1, Number(retry.attempts) || 3);
  const timeoutMs = Math.max(1000, Number(retry.timeoutMs) || DEFAULT_TIMEOUT_MS);
  const delayMs = Math.max(0, Number(retry.delayMs ?? 700));
  const fetchImpl = retry.fetchImpl || netFetch;
  const sleepFn = retry.sleep || sleep;
  let lastErr = null;
  for (let i = 1; i <= attempts; i++) {
    const timeoutSignal = AbortSignal.timeout(timeoutMs);
    const signal = opts.signal ? AbortSignal.any([opts.signal, timeoutSignal]) : timeoutSignal;
    try {
      const res = await fetchImpl(url, { ...opts, signal });
      if (isRetryableStatus(res.status) && i < attempts) {
        try {
          res.body?.cancel?.();
        } catch {}
        await sleepFn(delayMs * i);
        continue;
      }
      return res;
    } catch (e) {
      lastErr = e;
      if (opts.signal && opts.signal.aborted) throw e;
      if (i < attempts) {
        await sleepFn(delayMs * i);
        continue;
      }
    }
  }
  const err = lastErr instanceof Error ? lastErr : new Error(String(lastErr || '网络请求失败'));
  if (!err.attempts) err.attempts = attempts;
  throw err;
}

export { sleep };

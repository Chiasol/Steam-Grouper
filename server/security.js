/**
 * 本地 HTTP 接口防护（纯函数，便于单测）：
 * - 只接受本机 Host（防 DNS rebinding）
 * - 写操作必须带启动时生成的 X-SG-Token，且 Content-Type 为 JSON（强制跨域预检）
 * - 浏览器带 Origin 时必须与当前 Host 同源
 * 说明：静态页面与 GET 接口仍可直接访问；写接口无 token 一律拒绝。
 */

const LOCAL_HOSTS = new Set(['127.0.0.1', 'localhost', '[::1]', '::1']);

/** 从 Host 请求头取出主机名（去掉端口，保留 IPv6 方括号） */
export function hostNameOf(hostHeader) {
  const raw = String(hostHeader || '').trim().toLowerCase();
  if (!raw) return '';
  if (raw.startsWith('[')) {
    const end = raw.indexOf(']');
    return end > 0 ? raw.slice(0, end + 1) : raw;
  }
  const i = raw.indexOf(':');
  return i >= 0 ? raw.slice(0, i) : raw;
}

export function isAllowedHost(hostHeader) {
  const name = hostNameOf(hostHeader);
  return LOCAL_HOSTS.has(name);
}

/** 同源判断：Origin 必须等于当前请求的 http://<host>（忽略末尾斜杠） */
export function isAllowedOrigin(origin, hostHeader) {
  if (!origin) return true; // 非浏览器客户端（本机脚本 / 测试）
  try {
    const u = new URL(String(origin));
    if (u.protocol !== 'http:') return false;
    return u.host.toLowerCase() === String(hostHeader || '').trim().toLowerCase();
  } catch {
    return false;
  }
}

export function isJsonRequest(headers) {
  const ct = String((headers && headers['content-type']) || '').toLowerCase();
  return ct.split(';')[0].trim() === 'application/json';
}

export function headerValue(headers, name) {
  const v = headers ? headers[String(name).toLowerCase()] : '';
  return Array.isArray(v) ? String(v[0] || '') : String(v || '');
}

export function isMutationMethod(method) {
  return !['GET', 'HEAD', 'OPTIONS'].includes(String(method || '').toUpperCase());
}

/**
 * 返回 { ok: true } 或 { ok: false, status, code, error }
 * @param {{ method?: string, headers?: Record<string, any>, token?: string }} input
 */
export function checkApiRequest({ method = 'GET', headers = {}, token = '' } = {}) {
  const host = headerValue(headers, 'host');
  if (!isAllowedHost(host)) {
    return { ok: false, status: 403, code: 'BAD_HOST', error: '只接受本机地址访问（127.0.0.1 / localhost）。' };
  }
  if (!isMutationMethod(method)) return { ok: true };

  if (!isJsonRequest(headers)) {
    return { ok: false, status: 415, code: 'BAD_CONTENT_TYPE', error: '请求必须使用 application/json。' };
  }
  const origin = headerValue(headers, 'origin');
  if (!isAllowedOrigin(origin, host)) {
    return { ok: false, status: 403, code: 'BAD_ORIGIN', error: '拒绝跨站请求。' };
  }
  const given = headerValue(headers, 'x-sg-token');
  if (!token || given !== token) {
    return { ok: false, status: 403, code: 'BAD_TOKEN', error: '请求令牌无效（服务可能已重启），请刷新页面后重试。' };
  }
  return { ok: true };
}

export const ALLOWED_HOSTS = LOCAL_HOSTS;

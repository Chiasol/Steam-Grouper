import { fetchWithRetry } from './net.js';

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export const META_TTL_MS = 45 * 24 * 3600 * 1000;
export const META_FAIL_TTL_MS = 12 * 3600 * 1000;

function cleanText(s, max) {
  return String(s || '')
    .replace(/\s+/g, ' ')
    .replace(/[\u0000-\u001f]/g, ' ')
    .trim()
    .slice(0, max);
}

/**
 * 抓一款游戏的商店资料：类型/简介来自 Steam 商店，标签来自 SteamSpy。
 * 两个源并行请求，都走网络层（代理 + 超时/5xx 重试）；任一失败仍尽量返回。
 */
export async function fetchGameMeta(appid, deps = {}) {
  const out = { tags: [], genres: [], desc: '' };
  let ok = false;

  const storeTask = (async () => {
    try {
      const r = await fetchWithRetry(
        `https://store.steampowered.com/api/appdetails?appids=${appid}&l=schinese&cc=cn`,
        { headers: { 'Accept-Language': 'zh-CN,zh;q=0.9' } },
        { fetchImpl: deps && deps.fetchImpl, attempts: 2, timeoutMs: 10000, delayMs: 600 },
      );
      if (!r.ok) return;
      const j = await r.json();
      const d = j && j[String(appid)] && j[String(appid)].data;
      if (d) {
        ok = true;
        if (d.genres) out.genres = d.genres.map((g) => g.description).filter(Boolean).slice(0, 5);
        out.desc = cleanText(d.short_description, 150);
        out.type = d.type || 'game';
      }
    } catch {}
  })();

  const spyTask = (async () => {
    try {
      const r = await fetchWithRetry(
        `https://steamspy.com/api.php?request=appdetails&appid=${appid}`,
        {},
        { fetchImpl: deps && deps.fetchImpl, attempts: 2, timeoutMs: 8000, delayMs: 600 },
      );
      if (!r.ok) return;
      const j = await r.json();
      if (j && j.tags && typeof j.tags === 'object') {
        ok = true;
        out.tags = Object.entries(j.tags)
          .sort((a, b) => b[1] - a[1])
          .slice(0, 10)
          .map(([t]) => t);
      }
    } catch {}
  })();

  await Promise.all([storeTask, spyTask]);
  return ok ? out : null;
}

export function metaIsFresh(entry) {
  if (!entry) return false;
  const ttl = entry.failed ? META_FAIL_TTL_MS : META_TTL_MS;
  return Date.now() - (entry.fetchedAt || 0) < ttl;
}

/**
 * 按顺序补全缺失的资料，最多消耗 budget 次网络抓取。
 * 返回 { used, truncated }：used 为本轮实际抓取数，truncated 表示还有未补全的。
 */
export async function ensureMetas(appids, db, { budget = 30, onProgress, signal } = {}) {
  const unique = [...new Set(appids.map(Number).filter((n) => Number.isFinite(n)))];
  if (!db.metaCache) db.metaCache = {};
  let used = 0;
  let truncated = false;
  for (const appid of unique) {
    if (signal && signal.aborted) {
      const e = new Error('任务已取消');
      e.code = 'CANCELLED';
      throw e;
    }
    const key = String(appid);
    const cached = db.metaCache[key];
    if (metaIsFresh(cached)) continue;
    if (used >= budget) {
      truncated = true;
      break;
    }
    used++;
    onProgress?.(used, budget);
    const m = await fetchGameMeta(appid);
    if (signal && signal.aborted) {
      const e = new Error('任务已取消');
      e.code = 'CANCELLED';
      throw e;
    }
    if (m) db.metaCache[key] = { ...m, fetchedAt: Date.now() };
    else db.metaCache[key] = { tags: [], genres: [], desc: '', failed: true, fetchedAt: Date.now() };
    if (used < budget) await sleep(950); // 对商店接口温和一些
  }
  return { used, truncated };
}

export { sleep };

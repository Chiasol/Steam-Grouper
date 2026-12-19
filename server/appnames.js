/**
 * 分组里「已不在账户库存」的残留 appid：名称解析（只读、尽力而为）。
 *
 * 这些 appid 常见于喜加一领取后通过客服移除、退款、共享失效等：Steam 收藏（分组）里
 * 仍保留 appid，但 GetOwnedGames / 家庭共享库都不再返回，程序读不到名称与时长。
 * 这里用 Steam 商店公开的 appdetails 接口补名称（不需要 API Key），成功后缓存在
 * db.removedNames，之后扫描不再重复请求；查不到或网络失败不影响扫描。
 */

import { netFetch } from './net.js';

/** 已从商店下架、公开接口查不到名称的 appid 兜底（名称来自 SteamDB） */
export const REMOVED_NAME_FALLBACK = {
  760080: 'Hazardous Space',
  760620: 'Deiland',
  956100: "Lovers ' Smiles",
  1368440: 'Armor Of Heroes',
};

const STORE_APPDETAILS = 'https://store.steampowered.com/api/appdetails';

export function fallbackRemovedName(appid) {
  return REMOVED_NAME_FALLBACK[Number(appid)] || '';
}

/** 查单个 appid 的商店名称：成功返回名称，确认查不到返回 ''，网络/HTTP 失败返回 null */
async function fetchStoreAppName(appid, deps = {}) {
  const fetchImpl = deps.fetchImpl || netFetch;
  const timeoutMs = Number(deps.timeoutMs) || 12000;
  let lastErr = null;
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      const url = `${STORE_APPDETAILS}?appids=${appid}&l=schinese&cc=cn`;
      const r = await fetchImpl(url, {
        signal: AbortSignal.timeout(timeoutMs),
        headers: { Accept: 'application/json', 'User-Agent': 'steam-grouper/1.0' },
      });
      if (!r.ok) {
        lastErr = new Error(`HTTP ${r.status}`);
        continue;
      }
      const j = await r.json();
      const v = j && j[String(appid)];
      if (v && v.success && v.data && v.data.name) return String(v.data.name).trim();
      return ''; // 商店确认没有（已下架 / 不可见）：不重试
    } catch (e) {
      lastErr = e;
    }
  }
  if (typeof deps.onError === 'function') deps.onError(appid, lastErr);
  return null;
}

/**
 * 批量解析残留 appid 的名称；返回 Map<appid, name>，查不到的 appid 不在 Map 里。
 * 并发默认 4，总耗时有限；任何失败都静默跳过（下次扫描可重试）。
 */
export async function resolveRemovedNames(appids, deps = {}) {
  const ids = [...new Set((appids || []).map(Number).filter((n) => Number.isFinite(n) && n > 0))];
  const out = new Map();
  const queue = [];
  for (const id of ids) {
    const fb = fallbackRemovedName(id);
    if (fb) out.set(id, fb);
    else queue.push(id);
  }
  const concurrency = Math.max(1, Math.min(Number(deps.concurrency) || 4, 6));
  let next = 0;
  const worker = async () => {
    while (next < queue.length) {
      const id = queue[next++];
      const name = await fetchStoreAppName(id, deps);
      if (name) out.set(id, name);
    }
  };
  await Promise.all(Array.from({ length: Math.min(concurrency, queue.length) }, () => worker()));
  return out;
}

/**
 * 扫描时调用：把当前分组里「已不在账户库存」的 appid 名称补进 db.removedNames 缓存。
 * 只保留本轮仍是残留条目的缓存键；成功缓存的以后不再请求 (名称写入后永久复用)。
 */
export async function ensureRemovedNames(db, appids, deps = {}) {
  if (!db.removedNames || typeof db.removedNames !== 'object' || Array.isArray(db.removedNames)) db.removedNames = {};
  const now = deps.now || new Date().toISOString();
  const all = new Set();
  const need = [];
  for (const raw of appids || []) {
    const id = Number(raw);
    if (!Number.isFinite(id) || id <= 0 || all.has(id)) continue;
    all.add(id);
    const cached = db.removedNames[String(id)];
    if (cached && cached.name) continue;
    need.push(id);
  }
  if (need.length) {
    const found = await resolveRemovedNames(need, deps);
    for (const [id, name] of found) {
      db.removedNames[String(id)] = { appid: id, name, at: now };
    }
  }
  for (const k of Object.keys(db.removedNames)) {
    if (!all.has(Number(k))) delete db.removedNames[k];
  }
  return need.length;
}

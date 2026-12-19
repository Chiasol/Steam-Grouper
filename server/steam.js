import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { ClassicLevel } from 'classic-level';
import { findLevelDbDir, getSteamPath } from './paths.js';
import { fetchWithRetry, netErrorReason, getProxyInfo } from './net.js';

export function isSteamRunning() {
  try {
    if (process.platform === 'win32') {
      const out = execFileSync('tasklist', ['/FI', 'IMAGENAME eq steam.exe', '/NH'], {
        encoding: 'latin1',
        windowsHide: true,
        timeout: 8000,
      }).toString();
      return /steam\.exe/i.test(out);
    }
    const name = process.platform === 'darwin' ? 'Steam' : 'steam';
    execFileSync('pgrep', ['-x', name], { windowsHide: true, timeout: 5000 });
    return true;
  } catch {
    return false;
  }
}

/** Chromium Local Storage 的值：首字节是格式标记，0 = UTF-16LE，1 = UTF-8/Latin-1 */
export function decodeLsValue(buf) {
  if (!buf || buf.length === 0) return '';
  const tag = buf[0];
  const body = buf.subarray(1);
  if (tag === 0) return body.toString('utf16le');
  const s = body.toString('utf8');
  return s.includes('\uFFFD') ? body.toString('latin1') : s;
}

const NON_CUSTOM_COLLECTION_IDS = new Set(['favorite', 'hidden']);

/** 从「key -> meta」的存储表里取出有效自定义分组（跳过收藏夹、已隐藏、旧标签、动态筛选分组） */
export function extractCollections(map) {
  const collections = [];
  for (const [k, meta] of map) {
    if (!k.startsWith('user-collections.')) continue;
    const cid = k.slice('user-collections.'.length);
    if (NON_CUSTOM_COLLECTION_IDS.has(cid) || cid.startsWith('from-tag-')) continue;
    if (!meta || typeof meta !== 'object' || typeof meta.value !== 'string') continue;
    let c;
    try {
      c = JSON.parse(meta.value);
    } catch {
      continue;
    }
    if (!c || !Array.isArray(c.added)) continue; // 动态/筛选型分组没有 added 列表，忽略
    const removed = new Set((Array.isArray(c.removed) ? c.removed : []).map(Number));
    const appids = [
      ...new Set(
        c.added
          .map(Number)
          .filter((n) => Number.isFinite(n) && n > 0 && !removed.has(n)),
      ),
    ];
    if (appids.length === 0) continue;
    const name = String(c.name ?? cid).trim() || cid;
    collections.push({ id: String(c.id ?? cid), name, appids });
  }
  return collections;
}

/**
 * 从 LevelDB 的原始条目里解析出各账户的用户分组。
 * entries: [{ key: latin1 字符串, value: Buffer }]
 * 返回按「可用分组数」降序排列的 [{ uid, collectionCount, collections: [{ id, name, appids }] }]
 */
export function parseStorageEntries(entries) {
  const perUser = new Map();
  for (const { key, value } of entries) {
    const m = /^_https:\/\/steamloopback\.host\u0000\u0001U(\d+)-cloud-storage-namespace-(\d+)$/.exec(key);
    if (!m) continue;
    const uid = m[1];
    let arr;
    try {
      arr = JSON.parse(decodeLsValue(value));
    } catch {
      continue;
    }
    if (!Array.isArray(arr)) continue;
    if (!perUser.has(uid)) perUser.set(uid, new Map());
    const map = perUser.get(uid);
    for (const item of arr) {
      if (!Array.isArray(item) || item.length < 2) continue;
      const k = String(item[0] ?? '');
      const meta = item[1];
      if (!meta || typeof meta !== 'object') continue;
      if (meta.is_deleted) {
        map.delete(k);
        continue;
      }
      map.set(k, meta);
    }
  }

  const users = [];
  for (const [uid, map] of perUser) {
    users.push({ uid, collectionCount: map.size, collections: extractCollections(map) });
  }
  users.sort(
    (a, b) =>
      b.collections.length - a.collections.length ||
      b.collectionCount - a.collectionCount ||
      a.uid.localeCompare(b.uid),
  );
  return users;
}

const STEAMID64_BASE = 76561197960265728n;

/** SteamID64 → 32 位账户 ID（userdata 目录名） */
export function steamId64ToAccountId(steamId64) {
  const s = String(steamId64 ?? '').trim();
  if (!/^\d{17}$/.test(s)) return '';
  try {
    const n = BigInt(s) - STEAMID64_BASE;
    if (n <= 0n || n > 4294967295n) return '';
    return n.toString();
  } catch {
    return '';
  }
}

/**
 * 新版 Steam 客户端把收藏夹/分组保存在
 *   <Steam>/userdata/<accountId>/config/cloudstorage/cloud-storage-namespace-N.json
 * 文件内容是 [[key, meta], ...] 数组，meta.value 为分组 JSON 字符串。
 */
export function readCloudStorageCollections(steamPath, accountId) {
  if (!steamPath || !accountId) return null;
  const dir = path.join(steamPath, 'userdata', String(accountId), 'config', 'cloudstorage');
  let names;
  try {
    names = fs.readdirSync(dir);
  } catch {
    return null;
  }
  const files = names
    .filter((n) => /^cloud-storage-namespace-\d+\.json$/i.test(n))
    .sort((a, b) => Number((a.match(/(\d+)\.json$/i) || [])[1] || 0) - Number((b.match(/(\d+)\.json$/i) || [])[1] || 0));
  if (!files.length) return null;

  const byId = new Map();
  let seen = 0;
  for (const f of files) {
    let items;
    try {
      items = JSON.parse(fs.readFileSync(path.join(dir, f), 'utf8'));
    } catch {
      continue;
    }
    if (!Array.isArray(items)) continue;
    const map = new Map();
    for (const it of items) {
      if (!Array.isArray(it) || it.length < 2) continue;
      const k = String(it[0] ?? '');
      const meta = it[1];
      if (!meta || typeof meta !== 'object') continue;
      if (meta.is_deleted) {
        map.delete(k);
        continue;
      }
      map.set(k, meta);
    }
    if (map.size) seen += map.size;
    for (const c of extractCollections(map)) byId.set(c.id, c);
  }
  if (!seen) return null;
  return { dir, collections: [...byId.values()] };
}

/** 复制 LevelDB 到临时目录再读（避免锁库、避免影响 Steam 数据） */
async function readLevelDbCollections(preferredUid = '') {
  const dir = findLevelDbDir();
  if (!dir) {
    const err = new Error(
      '没有找到 Steam 本地分组数据（云端存储文件与 htmlcache 下的 Local Storage/leveldb 都不存在）。请确认这台电脑装过 Steam 并登录过。',
    );
    err.code = 'NO_LEVELDB';
    throw err;
  }
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'sg-lv-'));
  let db;
  try {
    let names;
    try {
      names = fs.readdirSync(dir);
    } catch (e) {
      const err = new Error(`无法读取目录 ${dir}：${e.message}`);
      err.code = 'LEVELDB_READ_FAILED';
      throw err;
    }
    for (const name of names) {
      if (name === 'LOCK') continue;
      const src = path.join(dir, name);
      try {
        if (fs.statSync(src).isFile()) fs.copyFileSync(src, path.join(tmp, name));
      } catch (e) {
        const err = new Error(
          `读取 Steam 数据库文件失败（${name}）：${e.message}。请完全退出 Steam 后重试。`,
        );
        err.code = 'LEVELDB_READ_FAILED';
        throw err;
      }
    }
    db = new ClassicLevel(tmp, {
      keyEncoding: 'buffer',
      valueEncoding: 'buffer',
      readOnly: true,
    });
    await db.open();
    const entries = [];
    for await (const [k, v] of db.iterator()) {
      entries.push({ key: k.toString('latin1'), value: v });
    }
    await db.close();
    db = null;

    const users = parseStorageEntries(entries);
    let chosenUid = '';
    let collections = [];
    if (preferredUid) {
      const hit = users.find((u) => u.uid === String(preferredUid));
      if (hit) {
        chosenUid = hit.uid;
        collections = hit.collections;
      }
    }
    if (!chosenUid && users.length) {
      chosenUid = users[0].uid;
      collections = users[0].collections;
    }
    return { dbPath: dir, users, chosenUid, collections };
  } finally {
    if (db) {
      try {
        await db.close();
      } catch {}
    }
    try {
      fs.rmSync(tmp, { recursive: true, force: true });
    } catch {}
  }
}

/**
 * 读取当前 Steam 账户的自定义分组。
 * 优先读新版客户端的 userdata/<accountId>/config/cloudstorage 文件（账户由 SteamID64 推出），
 * 读不到或里面没有分组时，再回退到旧的 htmlcache LevelDB（只读副本）。
 *
 * 返回 { source: 'cloudstorage' | 'leveldb', dbPath, chosenUid, accountId, users, collections }
 */
export async function readSteamCollections(preferredUid = '', opts = {}) {
  const steamPath = getSteamPath();
  const wanted = steamId64ToAccountId(opts.steamId64) || String(preferredUid || '').trim();

  let cloud = null;
  if (steamPath && wanted) {
    cloud = readCloudStorageCollections(steamPath, wanted);
  }

  let level = null;
  let levelError = null;
  try {
    level = await readLevelDbCollections(preferredUid);
  } catch (e) {
    levelError = e;
  }

  if (!cloud && !level) throw levelError;

  const cloudHas = !!(cloud && cloud.collections.length > 0);
  const levelHas = !!(level && level.collections.length > 0);
  const useCloud = !!cloud && (cloudHas || !levelHas);

  if (useCloud) {
    return {
      source: 'cloudstorage',
      dbPath: cloud.dir,
      chosenUid: wanted,
      accountId: wanted,
      users: [{ uid: wanted, collections: cloud.collections }],
      collections: cloud.collections,
    };
  }
  return {
    source: 'leveldb',
    dbPath: level.dbPath,
    chosenUid: level.chosenUid,
    accountId: level.chosenUid,
    users: level.users.map((u) => ({ uid: u.uid, collections: u.collections })),
    collections: level.collections,
  };
}

const IGNORED_NON_GAMES = new Set([228980]); // Steamworks Common Redistributables

export async function fetchOwnedGames(apiKey, steamId64) {
  if (!/^\d{17}$/.test(String(steamId64 || '').trim())) {
    const err = new Error('SteamID64 格式不对：应为 17 位数字（例如 7656119xxxxxxxxxx）。');
    err.code = 'BAD_STEAMID';
    throw err;
  }
  if (!apiKey || !String(apiKey).trim()) {
    const err = new Error('还没有填写 Steam Web API Key。');
    err.code = 'NO_STEAM_KEY';
    throw err;
  }
  const url = new URL('https://api.steampowered.com/IPlayerService/GetOwnedGames/v1/');
  url.search = new URLSearchParams({
    key: String(apiKey).trim(),
    steamid: String(steamId64).trim(),
    include_appinfo: '1',
    include_played_free_games: '1',
    format: 'json',
  }).toString();

  let res;
  try {
    res = await fetchWithRetry(url, {}, { attempts: 3, timeoutMs: 20000, delayMs: 800 });
  } catch (e) {
    const reason = netErrorReason(e);
    const p = getProxyInfo();
    const tip = p.active
      ? `当前已启用代理 ${p.proxyUrl}，请确认代理软件能正常访问 Steam；也可在「设置 → Steam 连接 → 网络代理」改为 direct 直连。`
      : '请检查网络后重试；如果本机开着代理软件，可到「设置 → Steam 连接 → 网络代理」手动填代理地址（或留空自动使用系统代理）。';
    const err = new Error(`连接 Steam API 失败（${reason}，已尝试 3 次）。${tip}`);
    err.code = 'STEAM_NETWORK';
    throw err;
  }
  if (res.status === 403) {
    const err = new Error('Steam API Key 无效，或没有访问该账户的权限。请重新到设置里检查 Key。');
    err.code = 'STEAM_AUTH';
    throw err;
  }
  if (!res.ok) {
    const err = new Error(`Steam API 返回错误 ${res.status}。`);
    err.code = 'STEAM_HTTP';
    throw err;
  }
  let json;
  try {
    json = await res.json();
  } catch {
    const err = new Error('Steam API 返回的不是 JSON。');
    err.code = 'STEAM_HTTP';
    throw err;
  }
  const response = json && json.response;
  const rawGames = response && Array.isArray(response.games) ? response.games : null;
  if (!rawGames) {
    const err = new Error(
      'Steam 没有返回任何游戏。请检查：① SteamID64 是否正确；② 个人资料 → 隐私设置 → 「游戏详情」设为「公开」；③ 取消勾选「即使用户可以查看我的游戏详情，也始终将总游戏时间设为私密」。',
    );
    err.code = 'STEAM_PRIVATE_OR_EMPTY';
    throw err;
  }
  if (rawGames.length === 0) {
    const err = new Error(
      '读取到 0 款游戏。请确认 SteamID64 正确、游戏详情已设为公开（包括「总游戏时间」不隐藏），且该账户确实有游戏。',
    );
    err.code = 'STEAM_PRIVATE_OR_EMPTY';
    throw err;
  }
  const games = rawGames
    .filter((g) => !IGNORED_NON_GAMES.has(Number(g.appid)))
    .map((g) => ({
      appid: Number(g.appid),
      name: String(g.name || `App ${g.appid}`),
      playtime: Number(g.playtime_forever) || 0,
    }))
    .sort((a, b) => a.name.localeCompare(b.name, 'zh'));

  return { games, gameCount: games.length };
}

export async function testSteamConnection(apiKey, steamId64) {
  try {
    const r = await fetchOwnedGames(apiKey, steamId64);
    const sample = r.games.slice(0, 3).map((g) => g.name).join('、');
    return { ok: true, count: r.gameCount, message: `连接成功，读到 ${r.gameCount} 款游戏（例如：${sample}）` };
  } catch (e) {
    return { ok: false, error: e.message, code: e.code || 'ERROR' };
  }
}

/** 从 Steam 安装目录的 config/loginusers.vdf 里找最近登录的 SteamID64 */
export function detectSteamIdFromLoginUsers(file) {
  try {
    const txt = fs.readFileSync(file, 'utf8');
    const re = /"(\d{17})"\s*\{([\s\S]*?)\}/g;
    let m;
    let fallback = '';
    while ((m = re.exec(txt))) {
      fallback = fallback || m[1];
      if (/"MostRecent"\s+"1"/.test(m[2])) return m[1];
    }
    return fallback;
  } catch {
    return '';
  }
}

export function detectSteamId() {
  const sp = getSteamPath();
  if (!sp) return '';
  return detectSteamIdFromLoginUsers(path.join(sp, 'config', 'loginusers.vdf'));
}

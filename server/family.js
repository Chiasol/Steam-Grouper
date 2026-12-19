/**
 * Steam 家庭共享库（Steam Families）。
 * 注意：IPlayerService/GetOwnedGames 只返回自己拥有的游戏；家庭共享的游戏只能通过未公开的
 * IFamilyGroupsService/GetSharedLibraryApps 读取，它需要网页会话令牌 access_token
 * （登录 store.steampowered.com 后 Cookie steamLoginSecure 里 || 后面的 JWT，约 24 小时有效），
 * 不能用 Steam Web API Key 代替。
 */
import { fetchOwnedGames } from './steam.js';

const DEFAULT_API_BASE = 'https://api.steampowered.com';

function apiBaseOf(deps) {
  return String((deps && deps.apiBase) || process.env.SG_STEAM_API_BASE || DEFAULT_API_BASE).replace(/\/+$/, '');
}

function fetchOf(deps) {
  return (deps && deps.fetchImpl) || fetch;
}

function b64urlDecode(s) {
  const t = String(s || '').replace(/-/g, '+').replace(/_/g, '/');
  return Buffer.from(t + '='.repeat((4 - (t.length % 4)) % 4), 'base64').toString('utf8');
}

/** 解析令牌（JWT）：只读 payload 里的 sub（SteamID64）与 exp，不校验签名 */
export function familyTokenInfo(token, nowMs = Date.now()) {
  const t = String(token || '').trim();
  if (!t) return { present: false, ok: false, expired: false, exp: 0, steamId: '', error: '未填写家庭库令牌' };
  const parts = t.split('.');
  if (parts.length !== 3) {
    return { present: true, ok: false, expired: false, exp: 0, steamId: '', error: '令牌格式不对（应为 eyJ 开头的三段式 JWT）' };
  }
  let payload;
  try {
    payload = JSON.parse(b64urlDecode(parts[1]));
  } catch {
    return { present: true, ok: false, expired: false, exp: 0, steamId: '', error: '令牌无法解析' };
  }
  const exp = Number(payload && payload.exp) || 0;
  const steamId = String((payload && payload.sub) || '');
  if (exp && exp * 1000 <= nowMs) {
    return { present: true, ok: false, expired: true, exp, steamId, error: '令牌已过期' };
  }
  if (!steamId) {
    return { present: true, ok: false, expired: false, exp, steamId: '', error: '令牌里没有账户信息（sub）' };
  }
  return { present: true, ok: true, expired: false, exp, steamId, error: '' };
}

/**
 * 从 GetSharedLibraryApps 的 apps[] 里挑出「家庭共享给我、当前可玩」的游戏：
 * - 自有以 GetOwnedGames 的结果（ownedIds）为准：在里面的按自有游戏处理，不算家庭库；
 *   不能只看 owner_steamids 是否含自己——有的共享游戏（如双影奇境）会同时列出本人和实际拥有者，
 *   但 GetOwnedGames 里没有，仍应算家庭库；
 * - exclude_reason !== 0（被所有者排除 / 不可共享 / 区域或 DRM 限制等）：不列入；
 * - 未传 ownedIds 时（如单独测试连接）退回旧判断：owner_steamids 含自己则跳过；
 * - 返回 [{ appid, name, playtime }]，按时长无关、去重。
 */
export function pickSharedGames(apps, opts = {}) {
  const ownedIds = opts && opts.ownedIds ? new Set([...opts.ownedIds].map(Number)) : null;
  const me = String((opts && opts.mySteamId) || '');
  const out = [];
  const seen = new Set();
  for (const a of Array.isArray(apps) ? apps : []) {
    const appid = Number(a && a.appid);
    if (!Number.isFinite(appid) || appid <= 0 || seen.has(appid)) continue;
    const owners = (Array.isArray(a.owner_steamids) ? a.owner_steamids : []).map(String);
    if (ownedIds) {
      if (ownedIds.has(appid)) continue;
    } else if (me && owners.includes(me)) {
      continue;
    }
    const reason = a.exclude_reason == null ? 0 : Number(a.exclude_reason);
    if (reason !== 0) continue;
    seen.add(appid);
    out.push({
      appid,
      name: String(a.name || `App ${appid}`),
      playtime: Number(a.rt_playtime) || 0,
    });
  }
  return out;
}

async function apiGetJson(url, fetchImpl) {
  let res = null;
  let netErr = null;
  // Steam 接口偶发连接超时：连续失败时重试 3 次，避免一次抖动就让令牌刷新失败、整轮沿用旧缓存
  for (let attempt = 1; attempt <= 3; attempt++) {
    try {
      res = await fetchImpl(url, {
        signal: AbortSignal.timeout(30000),
        headers: { Accept: 'application/json', 'User-Agent': 'steam-grouper/1.0' },
      });
      netErr = null;
      if (res.status >= 500 && attempt < 3) {
        res = null;
        await new Promise((r) => setTimeout(r, 700 * attempt));
        continue;
      }
      break;
    } catch (e) {
      netErr = e;
      res = null;
      if (attempt < 3) await new Promise((r) => setTimeout(r, 700 * attempt));
    }
  }
  if (!res) {
    const err = new Error(`连接 Steam 家庭组接口失败（${(netErr && netErr.message) || '无响应'}）`);
    err.code = 'FAMILY_NETWORK';
    throw err;
  }
  if (res.status === 401 || res.status === 403) {
    const err = new Error(`家庭库令牌无效或已过期（HTTP ${res.status}）`);
    err.code = 'FAMILY_AUTH';
    throw err;
  }
  if (!res.ok) {
    const err = new Error(`Steam 家庭组接口返回错误 ${res.status}`);
    err.code = 'FAMILY_HTTP';
    throw err;
  }
  let j;
  try {
    j = await res.json();
  } catch {
    const err = new Error('Steam 家庭组接口返回的不是 JSON');
    err.code = 'FAMILY_HTTP';
    throw err;
  }
  return (j && j.response) || {};
}

/** 请求家庭组与共享库，返回 { isMember, group: {groupId, groupName, members}, apps: 共享且可玩的游戏, totalApps } */
export async function pullFamilyLibrary(config, deps = {}) {
  const token = String((config && config.familyToken) || '').trim();
  const info = familyTokenInfo(token, deps.now);
  if (!info.present) {
    const e = new Error('未填写家庭库令牌');
    e.code = 'FAMILY_NO_TOKEN';
    throw e;
  }
  if (!info.ok) {
    const e = new Error(info.error);
    e.code = info.expired ? 'FAMILY_TOKEN_EXPIRED' : 'FAMILY_TOKEN_BAD';
    throw e;
  }
  const configured = String((config && config.steamId64) || '').trim();
  if (configured && info.steamId && configured !== info.steamId) {
    const e = new Error(`令牌属于账户 ${info.steamId}，与设置里的 SteamID64（${configured}）不一致`);
    e.code = 'FAMILY_ACCOUNT_MISMATCH';
    throw e;
  }
  const mySteamId = info.steamId || configured;
  const base = apiBaseOf(deps);
  const f = fetchOf(deps);

  const u1 = new URL(base + '/IFamilyGroupsService/GetFamilyGroupForUser/v1/');
  u1.search = new URLSearchParams({
    access_token: token,
    steamid: mySteamId,
    include_family_group_response: 'true',
  }).toString();
  const fam = await apiGetJson(u1.toString(), f);
  const groupId = String(fam.family_groupid || '');
  const fg = fam.family_group || {};
  if (!groupId || fam.is_not_member_of_any_group) {
    return { isMember: false, group: null, apps: [], totalApps: 0 };
  }
  const group = {
    groupId,
    groupName: String(fg.name || ''),
    members: (Array.isArray(fg.members) ? fg.members : [])
      .map((m) => String(m && m.steamid != null ? m.steamid : m))
      .filter(Boolean),
  };

  const u2 = new URL(base + '/IFamilyGroupsService/GetSharedLibraryApps/v1/');
  u2.search = new URLSearchParams({
    access_token: token,
    family_groupid: groupId,
    include_own: 'true',
    include_excluded: 'true',
    include_free: 'false',
    include_non_games: 'false',
    language: 'schinese',
  }).toString();
  const lib = await apiGetJson(u2.toString(), f);
  const rawApps = Array.isArray(lib.apps) ? lib.apps : [];
  return {
    isMember: true,
    group,
    apps: pickSharedGames(rawApps, { ownedIds: deps && deps.ownedIds, mySteamId }),
    totalApps: rawApps.length,
  };
}

/**
 * 扫描时取家庭共享库：
 * - 成功：写入 db.family 缓存并返回最新共享游戏列表；
 * - 没填令牌：不启用家庭库，返回空列表（清空令牌即可停用）；
 * - 令牌过期 / 接口失败：沿用上次缓存，并在 notes 里给出提示（显示在页面顶部「上次扫描备注」）。
 */
export async function loadFamilyForScan(config, db, deps = {}) {
  const cached = db.family && Array.isArray(db.family.apps) ? db.family : null;
  const cacheGroup = cached
    ? {
        groupId: cached.groupId || '',
        groupName: cached.groupName || '',
        memberCount: cached.memberCount || 0,
        fetchedAt: cached.fetchedAt || '',
        apps: cached.apps,
      }
    : null;
  const token = String((config && config.familyToken) || '').trim();
  if (!token) {
    // 没填令牌 = 不启用家庭共享库；清空令牌后下次扫描不再把家庭库游戏算进来
    return { apps: [], source: 'none', group: null, notes: [] };
  }
  try {
    const r = await pullFamilyLibrary(config, deps);
    if (!r.isMember) {
      return {
        apps: cacheGroup ? cacheGroup.apps : [],
        source: cacheGroup ? 'cache' : 'none',
        group: cacheGroup,
        notes: ['这个账户不在 Steam 家庭组里，没有家庭共享库可读'],
      };
    }
    db.family = {
      fetchedAt: new Date(deps.now || Date.now()).toISOString(),
      groupId: r.group.groupId,
      groupName: r.group.groupName,
      memberCount: r.group.members.length,
      apps: r.apps,
    };
    return {
      apps: r.apps,
      source: 'api',
      group: { ...db.family, apps: r.apps },
      notes: [],
    };
  } catch (e) {
    const why = (e && e.message) || '未知错误';
    const notes = cacheGroup
      ? [`家庭库读取失败（${why}），本次沿用 ${String(cacheGroup.fetchedAt || '').slice(0, 10) || '上次'} 的缓存；可到「设置 → 家庭共享库」更新令牌`]
      : [`家庭库读取失败（${why}），本次未读取家庭共享库；可到「设置 → 家庭共享库」检查令牌`];
    return { apps: cacheGroup ? cacheGroup.apps : [], source: cacheGroup ? 'cache' : 'none', group: cacheGroup, notes };
  }
}

/** 设置页「测试家庭库令牌」 */
export async function testFamilyConnection(familyToken, steamId64, deps = {}) {
  try {
    let ownedIds = deps.ownedIds;
    if (!ownedIds && deps.steamApiKey) {
      try {
        const { games } = await fetchOwnedGames(deps.steamApiKey, steamId64);
        ownedIds = new Set(games.map((g) => Number(g.appid)));
      } catch {
        // 拿不到自有列表时退回按 owner_steamids 判断，不影响令牌本身是否有效
      }
    }
    const r = await pullFamilyLibrary({ familyToken, steamId64 }, { ...deps, ownedIds });
    if (!r.isMember) return { ok: false, error: '这个账户不在 Steam 家庭组里' };
    const g = r.group.groupName || r.group.groupId;
    return {
      ok: true,
      message: `连接成功：家庭组「${g}」${r.group.members.length} 人，共享给你 ${r.apps.length} 款可玩的游戏`,
    };
  } catch (e) {
    return { ok: false, error: (e && e.message) || '未知错误' };
  }
}

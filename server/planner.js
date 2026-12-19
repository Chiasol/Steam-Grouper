import crypto from 'node:crypto';

export function computePending({
  owned,
  groups,
  suggestedOnce = {},
  ignoredNames = [],
  ignoredGames = {},
  groupedPerRun = 20,
}) {
  const ownedIds = new Set(owned.map((g) => g.appid));
  const ignored = new Set(ignoredNames || []);
  const skipIds = new Set(Object.keys(ignoredGames || {}).map(Number)); // 用户手动忽略的游戏：照常算在分组里，但不进入任何待办
  const membership = new Map(); // appid -> [groupName]
  const groupViews = [];

  for (const g of groups || []) {
    if (!g || !g.name || ignored.has(g.name)) continue;
    const ids = (g.appids || []).filter((id) => ownedIds.has(id));
    if (ids.length === 0) continue; // 空分组 / 不含已拥有游戏的动态分组，忽略
    groupViews.push({ name: g.name, appids: ids });
    for (const id of ids) {
      if (!membership.has(id)) membership.set(id, []);
      membership.get(id).push(g.name);
    }
  }

  const newGames = [];
  const groupedCandidates = [];
  for (const game of owned) {
    if (skipIds.has(game.appid)) continue;
    const grps = membership.get(game.appid) || [];
    if (grps.length === 0) {
      newGames.push({ ...game, mode: 'new', currentGroups: [] });
    } else if (!suggestedOnce[game.appid] && !suggestedOnce[String(game.appid)]) {
      groupedCandidates.push({ ...game, mode: 'grouped', currentGroups: grps });
    }
  }

  const byName = (a, b) => a.name.localeCompare(b.name, 'zh') || a.appid - b.appid;
  newGames.sort(byName);
  groupedCandidates.sort(byName);

  const cap = Math.max(0, Number(groupedPerRun) || 0);
  const groupedThisRun = groupedCandidates.slice(0, cap);
  const deferred = groupedCandidates.slice(cap);

  let archivedCount = 0;
  let ungroupedCount = 0;
  let ignoredCount = 0;
  for (const game of owned) {
    if (skipIds.has(game.appid)) {
      ignoredCount++;
      continue;
    }
    const grps = membership.get(game.appid) || [];
    if (grps.length === 0) ungroupedCount++;
    else if (suggestedOnce[game.appid] || suggestedOnce[String(game.appid)]) archivedCount++;
  }

  return {
    groupViews,
    membership,
    newGames,
    groupedThisRun,
    deferred,
    archivedCount,
    ungroupedCount,
    ignoredCount,
  };
}

/**
 * Steam Web API 的「已拥有游戏」是账户许可证列表：已从库里移除、但许可证未撤销的测试版/试玩版仍会被返回。
 * 名称里带这些字样的未分组游戏在卡片上给个提示，方便决定是否忽略（只做提示，不自动排除）。
 */
const TRANSIENT_NAME_RE = /(\bbeta\b|\bplaytest\b|\bplay\s?test\b|\btest\s+(build|server|version)\b|\bdemo\b|\btrial\b|测试版|测试服|公开测试|封闭测试|删档测试|技术测试|试玩版)/i;

export function transientHint(name) {
  return TRANSIENT_NAME_RE.test(String(name || '')) ? '名称像测试版 / 试玩版' : '';
}

/** 只由现有分组「名字」和引擎配置决定：分组结构没变时，新游戏的旧建议继续复用 */
export function collectionSignature(groupNames, engineSig) {
  const s = [...groupNames].sort().join('|') + '#' + engineSig;
  return crypto.createHash('sha1').update(s).digest('hex').slice(0, 16);
}

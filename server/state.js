import { isSteamRunning, detectSteamId } from './steam.js';
import { listSteamBackups } from './steam-write.js';
import { loadConfig, loadDb } from './store.js';
import { computePending, transientHint } from './planner.js';
import { buildOverview } from './overview.js';
import { familyTokenInfo } from './family.js';
import { getProxyInfo } from './net.js';
import { createGroupNameAllocator } from './naming.js';
import { estimateScan, estimateRegroup } from './estimate.js';

function headerUrl(appid) {
  return `https://cdn.cloudflare.steamstatic.com/steam/apps/${appid}/header.jpg`;
}

function pickSuggestion(db, appid, mode, alloc) {
  const s = db.suggestions[String(appid)];
  if (!s || s.mode !== mode) return null;
  const raw = s.group || '';
  const n = raw && alloc ? alloc.normalize(raw) : { group: raw, isNewGroup: !!s.isNewGroup };
  return {
    group: n.group,
    isNewGroup: n.isNewGroup,
    confidence: s.confidence || 'low',
    reason: s.reason || '',
    engine: s.engine || '',
    createdAt: s.createdAt || '',
  };
}

export function buildState() {
  const config = loadConfig();
  const db = loadDb();
  const owned = Object.entries(db.games).map(([id, g]) => ({
    appid: Number(id),
    name: g.name,
    playtime: g.playtime,
    family: !!g.family,
  }));

  const plan = computePending({
    owned,
    groups: db.groups,
    suggestedOnce: db.suggestedOnce,
    ignoredNames: config.ignoreCollections,
    ignoredGames: db.ignoredGames,
    groupedPerRun: config.scan.groupedPerRun,
  });

  const groupNames = plan.groupViews.map((g) => g.name);
  // 旧数据里可能存着省略编号前缀的组名：展示时按当前分组统一校正（命中现有分组 / 新组名补齐编号格式）
  const nameAlloc = createGroupNameAllocator(groupNames);
  const pendingNew = plan.newGames.map((g) => ({
    ...g,
    headerUrl: headerUrl(g.appid),
    hint: transientHint(g.name),
    suggestion: pickSuggestion(db, g.appid, 'new', nameAlloc),
  }));
  const pendingGrouped = plan.groupedThisRun.map((g) => ({
    ...g,
    headerUrl: headerUrl(g.appid),
    hint: transientHint(g.name),
    suggestion: pickSuggestion(db, g.appid, 'grouped', nameAlloc),
  }));

  const ignoredSet = new Set(Object.keys(db.ignoredGames || {}).map(Number));
  let ownCount = 0;
  let familyCount = 0;
  for (const g of owned) {
    if (ignoredSet.has(g.appid)) continue;
    if (g.family) familyCount++;
    else ownCount++;
  }

  const famMeta = db.family && typeof db.family === 'object' ? db.family : null;
  const tok = familyTokenInfo(config.familyToken);
  const allApplies = Array.isArray(db.applies) ? db.applies : [];
  // 能否「只撤销这一次」：
  // - 采用建议：新记录按 changes/localUndo 判断；旧记录有备份时由撤销逻辑按相邻备份推断
  // - 按规则重置：新记录带 changes 与本地快照；旧记录没有，只能整体回退
  const isUndoable = (a) => {
    if (!a || typeof a !== 'object' || a.undone) return false;
    if (a.kind === 'suggestions') {
      if (Array.isArray(a.changes)) return a.changes.length > 0 || (Number(a.kept) || 0) > 0;
      return !!a.backupId;
    }
    if (a.kind === 'regroup') return Array.isArray(a.changes) && (a.changes.length > 0 || !!a.localUndo);
    return false;
  };
  const applies = allApplies.slice(0, 20).map((a) => {
    if (!a || typeof a !== 'object') return a;
    const { changes, localUndo, ...rest } = a;
    return { ...rest, canUndo: isUndoable(a) };
  });
  const backups = listSteamBackups().map((b) => {
    const linked = allApplies.find((a) => a && a.backupId === b.id && isUndoable(a));
    return { ...b, undoApplyId: linked ? linked.id : '', undoApplyKind: linked ? linked.kind : '' };
  });

  const ignoredCount = Object.keys(db.ignoredGames || {}).length;
  const libraryCount = Math.max(0, Object.keys(db.games || {}).length - ignoredCount);
  const scanBase = {
    config,
    pendingNew: plan.newGames,
    pendingGrouped: plan.groupedThisRun,
    suggestions: db.suggestions || {},
  };
  const scanEst = estimateScan({ ...scanBase, force: false });
  const forceEst = estimateScan({ ...scanBase, force: true });
  const regroupEst = estimateRegroup({ config, gameCount: libraryCount, rules: (config.regroup && config.regroup.rules) || '' });
  const estimate = {
    scan: {
      ...scanEst,
      force: { calls: forceEst.calls, tokens: forceEst.tokens, games: forceEst.games, note: forceEst.note },
    },
    regroup: regroupEst,
  };

  return {
    ok: true,
    steamRunning: isSteamRunning(),
    lastScanAt: db.lastScanAt,
    collectionsUserId: db.collectionsUserId || '',
    collectionsSource: db.collectionsSource || '',
    detectedSteamId: detectSteamId(),
    setup: {
      steamConfigured: !!(config.steamId64 && config.steamApiKey),
      llmConfigured: config.engine === 'rules' ? true : !!(config.llm.baseUrl && config.llm.model),
      hasGroups: groupNames.length > 0,
    },
    network: getProxyInfo(),
    stats: {
      owned: ownCount,
      family: familyCount,
      ignored: plan.ignoredCount,
      groups: groupNames.length,
      newCount: pendingNew.length,
      groupedPending: pendingGrouped.length,
      groupedDeferred: plan.deferred.length,
      archived: plan.archivedCount,
    },
    familyInfo: {
      count: familyCount,
      groupId: (famMeta && famMeta.groupId) || '',
      groupName: (famMeta && famMeta.groupName) || '',
      memberCount: (famMeta && famMeta.memberCount) || 0,
      fetchedAt: (famMeta && famMeta.fetchedAt) || '',
    },
    familyToken: {
      present: !!tok.present,
      ok: !!tok.ok,
      expired: !!tok.expired,
      expAt: tok.exp ? new Date(tok.exp * 1000).toISOString() : '',
      steamId: tok.steamId || '',
      error: tok.error || '',
    },
    groups: plan.groupViews.map((g) => ({ name: g.name, count: g.appids.length })),
    allGroupNames: (db.groups || []).map((g) => g.name),
    pendingNew,
    pendingGrouped,
    ignoredGames: Object.values(db.ignoredGames || {})
      .map((g) => ({ appid: g.appid, name: g.name || `#${g.appid}`, playtime: g.playtime || 0, at: g.at || '' }))
      .sort((a, b) => String(a.name).localeCompare(String(b.name), 'zh') || a.appid - b.appid),
    overview: buildOverview(db, config),
    regroupPlan: db.regroupPlan && typeof db.regroupPlan === 'object' ? db.regroupPlan : null,
    applies,
    backups,
    estimate,
    history: [...db.runs].slice(-30).reverse(),
    warnings: db.warnings || [],
    config,
  };
}

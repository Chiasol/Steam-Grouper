import { isSteamRunning, detectSteamId } from './steam.js';
import { loadConfig, loadDb } from './store.js';
import { computePending, transientHint } from './planner.js';
import { buildOverview } from './overview.js';
import { familyTokenInfo } from './family.js';

function headerUrl(appid) {
  return `https://cdn.cloudflare.steamstatic.com/steam/apps/${appid}/header.jpg`;
}

function pickSuggestion(db, appid, mode) {
  const s = db.suggestions[String(appid)];
  if (!s || s.mode !== mode) return null;
  return {
    group: s.group || '',
    isNewGroup: !!s.isNewGroup,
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

  const pendingNew = plan.newGames.map((g) => ({
    ...g,
    headerUrl: headerUrl(g.appid),
    hint: transientHint(g.name),
    suggestion: pickSuggestion(db, g.appid, 'new'),
  }));
  const pendingGrouped = plan.groupedThisRun.map((g) => ({
    ...g,
    headerUrl: headerUrl(g.appid),
    hint: transientHint(g.name),
    suggestion: pickSuggestion(db, g.appid, 'grouped'),
  }));

  const ignoredSet = new Set(Object.keys(db.ignoredGames || {}).map(Number));
  let ownCount = 0;
  let familyCount = 0;
  for (const g of owned) {
    if (ignoredSet.has(g.appid)) continue;
    if (g.family) familyCount++;
    else ownCount++;
  }

  const groupNames = plan.groupViews.map((g) => g.name);
  const famMeta = db.family && typeof db.family === 'object' ? db.family : null;
  const tok = familyTokenInfo(config.familyToken);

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
    history: [...db.runs].slice(-30).reverse(),
    warnings: db.warnings || [],
    config,
  };
}

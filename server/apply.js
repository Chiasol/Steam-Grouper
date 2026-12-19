/**
 * 把已有的「新游戏 / 待确认」建议直接写入 Steam 分组：
 *   - 新游戏：加入建议的现有分组；若是新分组名则自动新建收藏集
 *   - 待确认：建议保留当前分组 → 只归档；建议换组 → 从原有分组移出并加入目标组（没有则新建）
 * 写入前自动备份，写入后更新本地状态（已采用的不再出现在待办里）。
 */
import crypto from 'node:crypto';
import { loadConfig, loadDb, saveDb } from './store.js';
import { computePending } from './planner.js';
import { readManagedCollections, writeSteamCollections } from './steam-write.js';
import { steamId64ToAccountId } from './steam.js';
import { buildState } from './state.js';
import { UserError, isJobActive } from './jobs.js';
import { createGroupNameAllocator } from './naming.js';

function nowIso() {
  return new Date().toISOString();
}

function loadPending(db, config) {
  const owned = Object.entries(db.games || {}).map(([id, g]) => ({
    appid: Number(id),
    name: g.name,
    playtime: g.playtime,
    family: !!g.family,
  }));
  return computePending({
    owned,
    groups: db.groups || [],
    suggestedOnce: db.suggestedOnce || {},
    ignoredNames: config.ignoreCollections || [],
    ignoredGames: db.ignoredGames || {},
    groupedPerRun: config.scan.groupedPerRun,
  });
}

function suggestionFor(db, appid, mode) {
  const s = db.suggestions && db.suggestions[String(appid)];
  if (!s || s.mode !== mode || !s.group) return null;
  return s;
}

/** 纯函数：根据当前待办与建议，算出需要执行的操作（不读写磁盘） */
export function buildSuggestionOps({
  pendingNew = [],
  pendingGrouped = [],
  suggestions = {},
  appids = null,
  scope = '',
  overrides = {},
} = {}) {
  const wantedIds =
    Array.isArray(appids) && appids.length
      ? new Set(appids.map((n) => Number(n)).filter((n) => Number.isFinite(n) && n > 0))
      : null;

  let items = [];
  const keepsOnly = scope === 'grouped-keeps';
  if (scope === 'new') {
    items = pendingNew.map((it) => ({ it, mode: 'new' }));
  } else if (scope === 'grouped' || keepsOnly) {
    items = pendingGrouped.map((it) => ({ it, mode: 'grouped' }));
  } else if (wantedIds) {
    for (const id of wantedIds) {
      const n = pendingNew.find((x) => Number(x.appid) === id);
      if (n) {
        items.push({ it: n, mode: 'new' });
        continue;
      }
      const g = pendingGrouped.find((x) => Number(x.appid) === id);
      if (g) items.push({ it: g, mode: 'grouped' });
    }
  } else {
    throw new UserError('没有指定要采用的游戏或范围。', 'BAD_REQUEST');
  }

  const ops = [];
  const keeps = [];
  const missingSuggestion = [];
  for (const { it, mode } of items) {
    let s = suggestionFor({ suggestions }, it.appid, mode);
    if (!s) {
      missingSuggestion.push({ appid: it.appid, name: it.name });
      continue;
    }
    const ov = overrides && overrides[String(it.appid)];
    if (typeof ov === 'string' && ov.trim()) s = { ...s, group: ov.replace(/\s+/g, ' ').trim() };
    if (keepsOnly) {
      const cur = (it.currentGroups || []).map(String);
      if (cur.includes(s.group)) keeps.push({ appid: it.appid, name: it.name, group: s.group });
      continue;
    }
    if (mode === 'new') {
      ops.push({ appid: it.appid, name: it.name, type: 'add', toGroup: s.group, fromGroups: [] });
      continue;
    }
    const cur = (it.currentGroups || []).map(String);
    if (cur.includes(s.group)) {
      keeps.push({ appid: it.appid, name: it.name, group: s.group });
    } else {
      ops.push({ appid: it.appid, name: it.name, type: 'move', toGroup: s.group, fromGroups: cur });
    }
  }
  return { ops, keeps, missingSuggestion };
}

/**
 * 对当前待处理的建议执行「采用并写入 Steam」。
 * body: { appids?: number[] } 单条/指定若干条；{ scope: 'new' | 'grouped' } 整页采用
 */
export async function applySuggestions(body = {}) {
  if (isJobActive()) {
    throw new UserError('有任务正在进行（扫描/分析/生成方案），请等它完成后再采用建议。', 'JOB_BUSY');
  }
  const config = loadConfig();
  const db = loadDb();
  const plan = loadPending(db, config);

  const scope = String(body.scope || '').trim();
  const canScope = scope === 'new' || scope === 'grouped' || scope === 'grouped-keeps';
  const appids = Array.isArray(body.appids) ? body.appids : body.appid != null ? [body.appid] : null;
  if (!canScope && (!appids || !appids.length)) {
    throw new UserError('请指定要采用的游戏或范围。', 'BAD_REQUEST');
  }

  // 页面上手动改过的目标分组（appid -> 组名）；未带的沿用已保存建议
  const overrides = {};
  if (body.overrides && typeof body.overrides === 'object' && !Array.isArray(body.overrides)) {
    for (const [k, v] of Object.entries(body.overrides)) {
      const id = Number(k);
      if (!Number.isFinite(id) || id <= 0) continue;
      const g = String(v == null ? '' : v)
        .replace(/\s+/g, ' ')
        .trim();
      if (!g) throw new UserError('建议分组不能为空，请填一个分组名再采用。', 'BAD_GROUP_NAME');
      if (g.length > 100) throw new UserError('分组名过长（最多 100 字）。', 'BAD_GROUP_NAME');
      overrides[String(id)] = g;
    }
  }

  const pendingNew = plan.newGames;
  const pendingGrouped = plan.groupedThisRun;

  // 老建议里可能省略了分组编号前缀（如「Strategy & Sim」实际是「09 | Strategy & Sim」）：
  // 采用前按当前分组统一校正，命中现有分组就直接归入，真正的新分组按命名规律补编号
  const nameAlloc = createGroupNameAllocator((db.groups || []).map((g) => g.name));
  const suggestions = {};
  for (const [key, s] of Object.entries(db.suggestions || {})) {
    if (!s || !s.group) {
      suggestions[key] = s;
      continue;
    }
    const raw = overrides[key] || s.group;
    const n = nameAlloc.normalize(raw);
    suggestions[key] = { ...s, group: n.group, isNewGroup: n.isNewGroup };
  }
  const { ops, keeps, missingSuggestion } = buildSuggestionOps({
    pendingNew,
    pendingGrouped,
    suggestions,
    appids: canScope ? null : appids,
    scope: canScope ? scope : '',
  });

  if (!canScope && appids && appids.length && !ops.length && !keeps.length) {
    const id = Number(appids[0]);
    const exists = pendingNew.some((x) => x.appid === id) || pendingGrouped.some((x) => x.appid === id);
    if (!exists) {
      throw new UserError('这款游戏不在当前待处理列表里（可能已经处理过，或分组已变化），请重新扫描后再试。', 'NOT_PENDING');
    }
    throw new UserError('这款游戏还没有可采用的建议，请先点「生成建议」或「重新生成」。', 'NO_SUGGESTION');
  }
  if (!ops.length && !keeps.length) {
    if (scope === 'grouped-keeps') {
      throw new UserError('「已分组 · 待确认」里没有可归档的「保留当前分组」建议（可能都已处理，或建议都是换组 / 新分组）。', 'NO_SUGGESTION');
    }
    const scopeLabel = scope === 'new' ? '「未分组」' : '「已分组 · 待确认」';
    throw new UserError(
      missingSuggestion.length
        ? `${scopeLabel}里的游戏还没有生成建议，请先扫描生成建议后再采用。`
        : `${scopeLabel}里没有可采用的建议（可能都已处理）。`,
      'NO_SUGGESTION',
    );
  }

  let writeResult = null;
  const preserveNames = config.ignoreCollections || [];

  // 撤销这次采用所需的本地快照：受影响游戏的旧建议与归档标记（写入成功后会删除它们）
  const localUndo = [
    ...ops.map((op) => ({ appid: op.appid, kind: op.type })),
    ...keeps.map((k) => ({ appid: k.appid, kind: 'keep' })),
  ].map(({ appid, kind }) => {
    const key = String(appid);
    const s = db.suggestions && db.suggestions[key];
    const prev = db.suggestedOnce ? db.suggestedOnce[key] : undefined;
    return {
      appid,
      kind,
      prevSuggestedOnce: prev == null ? null : String(prev),
      suggestion: s ? JSON.parse(JSON.stringify(s)) : null,
    };
  });

  if (ops.length) {
    if (!config.steamId64) {
      throw new UserError('还没有填写 SteamID64，无法定位并写入 Steam 分组。请先到「设置」填写。', 'NEED_STEAM_ID');
    }
    const live = readManagedCollections({ steamId64: config.steamId64, preserveNames });
    // 以磁盘上的实时分组为准（保留项在 writer 里原样不动）
    const working = live.managed.map((c) => ({ id: c.id, name: c.name, appids: new Set(c.appids) }));
    // 按实时分组再校正一次组名（上次扫描后用户在 Steam 里改过分组名的情况）
    const liveAlloc = createGroupNameAllocator(working.map((c) => c.name));
    for (const op of ops) {
      const n = liveAlloc.normalize(op.toGroup);
      if (n.group) op.toGroup = n.group;
    }
    for (const op of ops) {
      // 写入前在实时分组里的位置，供「只撤销这次采用」把游戏移回原分组
      op.liveFromGroups = working
        .filter((c) => c.appids.has(op.appid) && c.name !== op.toGroup)
        .map((c) => c.name);
      let target = working.find((c) => c.name === op.toGroup);
      if (!target) {
        target = { id: null, name: op.toGroup, appids: new Set() };
        working.push(target);
      }
      if (op.type === 'move') {
        for (const c of working) {
          if (c !== target) c.appids.delete(op.appid);
        }
      }
      target.appids.add(op.appid);
    }
    const desired = working.map((c) => ({
      id: c.id || undefined,
      name: c.name,
      appids: [...c.appids],
    }));
    const reason =
      ops.length === 1
        ? `采用建议：《${ops[0].name}》→「${ops[0].toGroup}」`
        : `采用 ${ops.length} 条分组建议`;
    writeResult = await writeSteamCollections({
      steamId64: config.steamId64,
      desired,
      preserveNames,
      reason,
    });

    // 写入成功后同步本地分组状态（只存非空分组，与扫描后的结构一致）
    db.groups = (writeResult.collections || [])
      .filter((c) => c.appids.length > 0)
      .map((c) => ({ name: c.name, appids: c.appids }));
    db.collectionsSource = 'cloudstorage';
    db.collectionsUserId = steamId64ToAccountId(config.steamId64) || db.collectionsUserId || '';
  }

  const now = nowIso();
  for (const op of ops) {
    db.suggestedOnce[String(op.appid)] = now;
    delete db.suggestions[String(op.appid)];
  }
  for (const k of keeps) {
    db.suggestedOnce[String(k.appid)] = now;
    delete db.suggestions[String(k.appid)];
  }

  const added = ops.filter((o) => o.type === 'add').length;
  const moved = ops.filter((o) => o.type === 'move').length;
  const createdGroups = (writeResult && writeResult.stats && writeResult.stats.created) || [];
  const backupId = (writeResult && writeResult.backup && writeResult.backup.id) || '';

  const parts = [];
  if (ops.length) {
    const bits = [];
    if (added) bits.push(`${added} 款未分组游戏入组`);
    if (moved) bits.push(`${moved} 款换组`);
    parts.push(`已写入 Steam：${bits.join('、')}${createdGroups.length ? `（新建分组：${createdGroups.join('、')}）` : ''}`);
    if (writeResult && writeResult.changed) parts.push('原分组已备份，可在「记录与备份」页撤销这次采用');
    else parts.push('分组内容本来一致，无需改动');
  }
  if (keeps.length) parts.push(`${keeps.length} 条「保留当前分组」建议已归档`);

  // 这次写入的逐条改动：撤销时按此把游戏移回写入前的分组（只动这些游戏，不影响之后的操作）
  const changes = ops.map((op) => ({
    appid: op.appid,
    name: op.name,
    type: op.type,
    toGroup: op.toGroup,
    fromGroups: [...(op.liveFromGroups || op.fromGroups || [])],
  }));

  const entry = {
    id: crypto.randomUUID().slice(0, 8),
    at: now,
    kind: 'suggestions',
    summary: parts.join('；'),
    added,
    moved,
    kept: keeps.length,
    groupsTouched: [...new Set(ops.map((o) => o.toGroup))],
    createdGroups,
    backupId,
    changes,
    localUndo,
  };
  db.applies = [entry, ...(Array.isArray(db.applies) ? db.applies : [])].slice(0, 30);
  saveDb(db);

  return {
    ok: true,
    state: buildState(),
    message: parts.join('；'),
    summary: {
      appliedGames: ops.length + keeps.length,
      added,
      moved,
      kept: keeps.length,
      createdGroups,
      backupId,
    },
  };
}

/** 重新导出，route 层做错误码映射时使用 */
export { UserError };

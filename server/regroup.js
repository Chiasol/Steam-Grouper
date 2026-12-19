/**
 * 按用户自定义的分组规则重置并重新分组全部游戏（仅大模型引擎）——后台任务、规则保存与写入：
 *   1) regroupPlanJob：补抓资料 → 调用 regroup-plan.js 生成方案 → 保存预览
 *   2) applyRegroupPlan：确认后整组替换现有自定义分组（写前备份），同步本地分组与归档记录
 *   3) 备份恢复（restoreBackupToSteam）与方案放弃
 * 方案生成、解析与校验的实现在 regroup-plan.js，这里一并再导出。
 */
import crypto from 'node:crypto';
import { loadConfig, loadDb, saveDb, saveConfig } from './store.js';
import { callChat } from './engine.js';
import { ensureMetas, metaIsFresh } from './metadata.js';
import { isSteamRunning } from './steam.js';
import { memberSig } from './overview.js';
import {
  readManagedCollections,
  restoreSteamBackup,
  writeSteamCollections,
} from './steam-write.js';
import { buildState } from './state.js';
import { runJob, UserError, isJobActive } from './jobs.js';
import {
  MAX_RULES_LENGTH,
  generateRegroupPlanData,
  libraryForRegroup,
  librarySignature,
  nowIso,
} from './regroup-plan.js';

export * from './regroup-plan.js';

/* ---------------- 后台任务 ---------------- */

function validateRegroupConfig(config) {
  if (!config.steamId64) {
    throw new UserError('还没有填写 SteamID64。请先到「设置」填写并扫描一次。', 'NEED_STEAM_ID');
  }
  if (config.engine !== 'llm') {
    throw new UserError(
      '「按规则重置并重新分组」需要大模型：请到「设置 → 建议引擎」切到「大模型」并填好接口，再回来生成方案。',
      'NEED_LLM',
    );
  }
  if (!config.llm || !config.llm.baseUrl || !config.llm.model) {
    throw new UserError('大模型配置不完整（缺少接口地址或模型名称），请先到「设置」补全。', 'NEED_LLM');
  }
}

/** 规则生成任务主体（导出供测试或直接调用） */
export async function regroupPlanJob(job, { rules } = {}) {
  const ruleText = String(rules == null ? '' : rules).replace(/\r\n/g, '\n').trim();
  if (!ruleText) throw new UserError('请先写下你的分组规则，再生成方案。', 'NEED_RULES');
  if (ruleText.length > MAX_RULES_LENGTH) {
    throw new UserError(`分组规则太长了（${ruleText.length} 字，最多 ${MAX_RULES_LENGTH} 字），请精简。`, 'RULES_TOO_LONG');
  }

  job.throwIfCancelled();
  const config = loadConfig();
  validateRegroupConfig(config);
  const db = loadDb();
  const library = libraryForRegroup(db);
  if (!library.length) {
    throw new UserError('库存里还没有游戏。请先在设置里填好 Steam 连接并扫描一次。', 'EMPTY_LIBRARY');
  }
  const preserveNames = config.ignoreCollections || [];

  job.update('check', 2, '读取当前 Steam 分组…');
  let liveState;
  try {
    liveState = readManagedCollections({ steamId64: config.steamId64, preserveNames });
  } catch (e) {
    throw new UserError(
      e.code === 'NO_CLOUDSTORAGE'
        ? e.message
        : `无法读取 Steam 分组文件：${e.message}`,
      e.code || 'NO_CLOUDSTORAGE',
    );
  }

  // 规则持久化（生成失败也保留用户输入，方便调整）
  saveConfig({ regroup: { rules: ruleText } });

  // 缺资料的按预算补抓（不阻塞太久；剩余的下次生成继续补）
  const extraWarnings = [];
  const needMeta = library
    .filter((g) => !metaIsFresh(db.metaCache && db.metaCache[String(g.appid)]))
    .map((g) => g.appid);
  job.throwIfCancelled();
  if (needMeta.length) {
    const budget = Math.max(0, Math.min(300, Number(config.regroup && config.regroup.metaBudget) || 80));
    job.update('meta', 5, `补全游戏资料（缺 ${needMeta.length} 款，本轮最多抓 ${Math.min(needMeta.length, budget)} 款）…`);
    const r = await ensureMetas(needMeta, db, {
      budget,
      signal: job.signal,
      onProgress: (used, total) =>
        job.update(
          'meta',
          5 + Math.floor((used / Math.max(1, total)) * 13),
          `补全游戏资料（本轮 ${used}/${total}）…`,
        ),
    });
    saveDb(db);
    if (r.truncated) {
      extraWarnings.push(
        `本轮资料补全额度（${budget} 款）已用完，还有游戏缺少商店资料；本次先按名称判断，再生成一次会继续补全。`,
      );
    }
  }

  job.throwIfCancelled();
  job.update('design', 20, '正在让大模型设计分组方案…');
  const configNow = loadConfig();
  const plan = await generateRegroupPlanData({
    config: configNow,
    db,
    rules: ruleText,
    liveState,
    callChatFn: callChat,
    onProgress: (frac, msg) => {
      const f = Math.max(0, Math.min(1, frac));
      job.update(f < 0.28 ? 'design' : 'assign', 20 + Math.floor(f * 76), msg);
    },
    signal: job.signal,
  });
  if (isSteamRunning()) {
    extraWarnings.push('生成方案时检测到 Steam 正在运行：写入前请先从系统托盘完全退出 Steam。');
  }
  plan.warnings = [...extraWarnings, ...(plan.warnings || [])];
  job.throwIfCancelled();

  const latest = loadDb();
  latest.regroupPlan = plan;
  saveDb(latest);

  const st = plan.stats;
  return (
    `分组方案已生成：${st.totalGames} 款游戏 → ${st.groupCount} 个分组` +
    `（沿用旧组名 ${st.reusedGroups.length} 个、新建 ${st.createdGroups.length} 个；写入后会清理 ${st.deletedGroups.length} 个旧分组）。` +
    '请在下方预览，确认后再写入 Steam。'
  );
}

export function startRegroupPlan(body, buildStateFn, estimate = null) {
  const rules = String(body && body.rules != null ? body.rules : '').replace(/\r\n/g, '\n').trim();
  if (!rules) throw new UserError('请先写下你的分组规则，再生成方案。', 'NEED_RULES');
  if (rules.length > MAX_RULES_LENGTH) {
    throw new UserError(`分组规则太长了（${rules.length} 字，最多 ${MAX_RULES_LENGTH} 字），请精简。`, 'RULES_TOO_LONG');
  }
  const config = loadConfig();
  validateRegroupConfig(config); // 配置问题同步报错，不占用后台任务
  return runJob(
    'regroup-plan',
    async (job) => {
      job.update('start', 1, '准备按规则重新分组…');
      const msg = await regroupPlanJob(job, { rules });
      job.state = buildStateFn();
      return msg;
    },
    { ifBusy: 'reject', estimate },
  );
}

/* ---------------- 应用方案 / 备份恢复 / 规则保存 ---------------- */

function validateRules(rules, { allowEmpty = false } = {}) {
  const ruleText = String(rules == null ? '' : rules).replace(/\r\n/g, '\n').trim();
  if (!allowEmpty && !ruleText) throw new UserError('请先写下你的分组规则。', 'NEED_RULES');
  if (ruleText.length > MAX_RULES_LENGTH) {
    throw new UserError(`分组规则太长了（${ruleText.length} 字，最多 ${MAX_RULES_LENGTH} 字），请精简。`, 'RULES_TOO_LONG');
  }
  return ruleText;
}

export function saveRegroupRules(rules) {
  const ruleText = validateRules(rules);
  saveConfig({ regroup: { rules: ruleText } });
  return buildState();
}

/** 把本地分组状态与 profile 调整到“刚写完分组”的状态：所有已分组游戏归档，清空旧建议 */
function syncAfterFullReset(db, collections, now, planGroups = null) {
  db.groups = (collections || [])
    .filter((c) => c.appids.length > 0)
    .map((c) => ({ name: c.name, appids: c.appids }));
  db.suggestions = {};
  db.suggestedOnce = {};
  for (const g of db.groups) {
    for (const id of g.appids) db.suggestedOnce[String(id)] = now;
  }
  db.groupProfiles = {};
  if (Array.isArray(planGroups)) {
    for (const pg of planGroups) {
      const g = db.groups.find((x) => x.name === pg.name);
      if (!g) continue;
      db.groupProfiles[pg.name] = {
        description: pg.description || '',
        descSource: 'regroup',
        descAt: now,
        descSig: memberSig(g.appids),
        expectation: '',
        expectationAt: '',
      };
    }
  }
}

/**
 * 纯函数：对比重置前（Steam 实时分组）与方案，算出每款游戏要执行的改动，供「撤销这次重置」反做。
 * 返回 { appid, name, type: 'move' | 'add' | 'remove', toGroup, fromGroups }
 */
export function buildRegroupChanges({ before = [], desired = [], games = {} } = {}) {
  const beforeMap = new Map();
  for (const c of before || []) {
    for (const raw of c.appids || []) {
      const id = Number(raw);
      if (!Number.isFinite(id)) continue;
      if (!beforeMap.has(id)) beforeMap.set(id, []);
      if (!beforeMap.get(id).includes(c.name)) beforeMap.get(id).push(c.name);
    }
  }
  const targetSet = new Set();
  const changes = [];
  for (const g of desired || []) {
    for (const raw of g.appids || []) {
      const appid = Number(raw);
      if (!Number.isFinite(appid)) continue;
      targetSet.add(appid);
      const prev = beforeMap.get(appid) || [];
      if (prev.length === 1 && prev[0] === g.name) continue;
      changes.push({
        appid,
        name: (games && games[String(appid)] && games[String(appid)].name) || '',
        type: prev.length ? 'move' : 'add',
        toGroup: g.name,
        fromGroups: prev.filter((n) => n !== g.name),
      });
    }
  }
  for (const [appid, prev] of beforeMap) {
    if (targetSet.has(appid) || !prev.length) continue;
    changes.push({
      appid,
      name: (games && games[String(appid)] && games[String(appid)].name) || '',
      type: 'remove',
      toGroup: '',
      fromGroups: [...prev],
    });
  }
  return changes;
}

/** 确认写入：重置现有自定义分组为方案中的分组（保留忽略名单里的分组） */
export async function applyRegroupPlan({ planId } = {}) {
  if (isJobActive()) {
    throw new UserError('有任务正在进行（扫描/分析/生成方案），请等它完成后再写入。', 'JOB_BUSY');
  }
  const config = loadConfig();
  if (!config.steamId64) throw new UserError('还没有填写 SteamID64，无法写入。', 'NEED_STEAM_ID');
  const db = loadDb();
  const plan = db.regroupPlan;
  if (!plan || !Array.isArray(plan.groups) || !plan.groups.length) {
    throw new UserError('还没有可写入的分组方案，请先生成方案。', 'NO_PLAN');
  }
  if (planId && String(planId) !== String(plan.id)) {
    throw new UserError('分组方案已更新，请刷新页面确认后再写入。', 'STALE_PLAN');
  }
  if (plan.librarySig && plan.librarySig !== librarySignature(db)) {
    throw new UserError('生成方案后库存发生了变化（新游戏、忽略名单或扫描结果变了），请重新生成方案。', 'STALE_PLAN');
  }

  const preserveNames = config.ignoreCollections || [];
  const live = readManagedCollections({ steamId64: config.steamId64, preserveNames });
  if (plan.baseSig && live.baseSig !== plan.baseSig) {
    throw new UserError(
      '生成方案后 Steam 里的分组发生了变化（可能你在 Steam 里改过，或刚同步了新数据），请重新生成方案再写入。',
      'STALE_PLAN',
    );
  }

  const desired = plan.groups.map((g) => ({
    name: g.name,
    appids: g.members.map((m) => m.appid),
  }));
  const totalGames = desired.reduce((n, g) => n + g.appids.length, 0);
  // 撤销这次重置所需：逐款改动 + 重置前的本地建议 / 首次审视 / 描述快照
  const changes = buildRegroupChanges({ before: live.managed, desired, games: db.games });
  const localUndo = {
    suggestions: JSON.parse(JSON.stringify(db.suggestions || {})),
    suggestedOnce: JSON.parse(JSON.stringify(db.suggestedOnce || {})),
    groupProfiles: JSON.parse(JSON.stringify(db.groupProfiles || {})),
  };
  const res = await writeSteamCollections({
    steamId64: config.steamId64,
    desired,
    preserveNames,
    reason: `按规则重置并重新分组（${desired.length} 组 / ${totalGames} 款）`,
  });

  const now = nowIso();
  syncAfterFullReset(db, res.collections, now, plan.groups);
  db.collectionsSource = 'cloudstorage';
  db.collectionsUserId = live.paths.accountId || db.collectionsUserId || '';
  db.regroupPlan = null;
  const backupId = (res.backup && res.backup.id) || '';
  const entry = {
    id: crypto.randomUUID().slice(0, 8),
    at: now,
    kind: 'regroup',
    summary:
      `按规则重置并重新分组：${desired.length} 个分组、${totalGames} 款游戏；` +
      `新建组名 ${res.stats.created.length} 个、更新 ${res.stats.updated.length} 个、删除旧组 ${res.stats.deleted.length} 个`,
    backupId,
    createdGroups: res.stats.created,
    updatedGroups: res.stats.updated,
    deletedGroups: res.stats.deleted,
    changes,
    localUndo,
  };
  db.applies = [entry, ...(Array.isArray(db.applies) ? db.applies : [])].slice(0, 30);
  saveDb(db);

  const msg = res.changed
    ? `已重置并写入 Steam：${desired.length} 个分组、${totalGames} 款游戏${backupId ? `；原分组已备份（${backupId}），可在「记录与备份」页恢复` : ''}。`
    : '当前 Steam 分组已经和方案完全一致，无需改动（本地记录已同步）。';
  return { ok: true, state: buildState(), message: msg, changed: res.changed, backupId };
}

export function discardRegroupPlan() {
  if (isJobActive()) {
    throw new UserError('有任务正在进行，等它完成后再放弃方案。', 'JOB_BUSY');
  }
  const db = loadDb();
  db.regroupPlan = null;
  saveDb(db);
  return { ok: true, state: buildState(), message: '已放弃当前方案（没有改动 Steam）。' };
}

/** 从本地备份恢复分组（走同一套安全写入，恢复前也会再备份当前状态） */
export async function restoreBackupToSteam({ backupId } = {}) {
  if (isJobActive()) {
    throw new UserError('有任务正在进行（扫描/分析/生成方案），请等它完成后再恢复备份。', 'JOB_BUSY');
  }
  const config = loadConfig();
  if (!config.steamId64) throw new UserError('还没有填写 SteamID64，无法定位并恢复 Steam 分组。', 'NEED_STEAM_ID');
  const preserveNames = config.ignoreCollections || [];
  let res;
  try {
    res = await restoreSteamBackup({
      backupId,
      steamId64: config.steamId64,
      preserveNames,
    });
  } catch (e) {
    throw new UserError(e.message, e.code || 'BAD_BACKUP');
  }
  const db = loadDb();
  const now = nowIso();
  syncAfterFullReset(db, res.collections, now, null);
  db.collectionsSource = 'cloudstorage';
  db.collectionsUserId = steamId64ToAccountIdSafe(config.steamId64) || db.collectionsUserId || '';
  db.regroupPlan = null;
  const backupIdNew = (res.backup && res.backup.id) || '';
  const groups = db.groups.length;
  const games = db.groups.reduce((n, g) => n + g.appids.length, 0);
  const entry = {
    id: crypto.randomUUID().slice(0, 8),
    at: now,
    kind: 'restore',
    summary: `从备份 ${res.restoredFrom} 恢复：${groups} 个分组、${games} 款游戏${res.changed ? '' : '（与当前一致，无需改动）'}`,
    backupId: backupIdNew,
  };
  db.applies = [entry, ...(Array.isArray(db.applies) ? db.applies : [])].slice(0, 30);
  saveDb(db);
  return {
    ok: true,
    state: buildState(),
    message: res.changed
      ? `已从备份 ${res.restoredFrom} 恢复 Steam 分组：${groups} 个分组、${games} 款游戏${backupIdNew ? `；恢复前的分组也已备份（${backupIdNew}）` : ''}。`
      : `当前 Steam 分组已经与备份 ${res.restoredFrom} 一致，无需改动。`,
  };
}

function steamId64ToAccountIdSafe(steamId64) {
  const s = String(steamId64 || '').trim();
  if (!/^\d{17}$/.test(s)) return '';
  try {
    const n = BigInt(s) - 76561197960265728n;
    return n > 0n ? n.toString() : '';
  } catch {
    return '';
  }
}

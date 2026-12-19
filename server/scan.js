import { isSteamRunning, readSteamCollections, fetchOwnedGames } from './steam.js';
import { loadConfig, loadDb, saveDb, engineSignature } from './store.js';
import { computePending, collectionSignature } from './planner.js';
import { ensureMetas, metaIsFresh } from './metadata.js';
import { generateSuggestions, metaOrderFor } from './suggest-runner.js';
import { buildState } from './state.js';
import { runJob, UserError } from './jobs.js';
import { describeGroupsJob, memberSig, analysisSig } from './overview.js';
import { loadFamilyForScan } from './family.js';
import { ensureRemovedNames } from './appnames.js';

export { UserError };

export function startScan(force = false) {
  return runJob(
    'scan',
    async (job) => {
      job.update('start', 1, '准备扫描…');
      await performScan(job, { force: !!force });
      return '扫描完成';
    },
    { ifBusy: 'reuse' },
  );
}

function nowIso() {
  return new Date().toISOString();
}

async function performScan(job, { force }) {
  job.throwIfCancelled();
  const config = loadConfig();

  job.update('check', 3, '检查 Steam 是否正在运行…');
  if (process.env.SG_ALLOW_STEAM_RUNNING !== '1' && isSteamRunning()) {
    const e = new Error('Steam 正在运行。请先从系统托盘完全退出 Steam，再点「重新检查」。');
    e.code = 'STEAM_RUNNING';
    throw e;
  }
  if (!config.steamId64) throw new UserError('还没有填写 SteamID64，请先到「设置」里填写并测试连接。', 'NEED_STEAM_ID');
  if (!config.steamApiKey) throw new UserError('还没有填写 Steam Web API Key，请先到「设置」里填写。', 'NEED_STEAM_KEY');
  if (config.engine === 'llm' && (!config.llm.baseUrl || !config.llm.model)) {
    throw new UserError('大模型配置不完整（缺少接口地址或模型名称）。请到「设置」里补全，或把引擎改为「标签规则」。', 'NEED_LLM');
  }

  job.update('leveldb', 10, '读取 Steam 本地分组数据（只读）…');
  const restored = await readSteamCollections(config.leveldbUser, { steamId64: config.steamId64 });
  const ignored = new Set(config.ignoreCollections || []);
  const groups = restored.collections
    .filter((c) => !ignored.has(c.name))
    .map((c) => ({ name: c.name, appids: c.appids }));

  job.update('owned', 20, '从 Steam 读取拥有的游戏与时长…');
  const { games: owned } = await fetchOwnedGames(config.steamApiKey, config.steamId64);

  job.update('family', 26, '读取 Steam 家庭共享库…');
  const db = loadDb();
  const fam = await loadFamilyForScan(config, db, { ownedIds: new Set(owned.map((g) => Number(g.appid))) });

  job.throwIfCancelled();
  job.update('plan', 35, '比对库存与现有分组…');
  db.games = {};
  for (const g of owned) db.games[String(g.appid)] = { name: g.name, playtime: g.playtime };
  for (const g of fam.apps) {
    const k = String(g.appid);
    if (!db.games[k]) db.games[k] = { name: g.name, playtime: g.playtime || 0, family: true };
  }
  db.groups = groups;

  // 分组里仍残留、但已不在账户库存（喜加一后经客服移除 / 退款 / 共享失效等）的 appid：
  // 只补一份名称缓存供总览展开查看，不参与建议、分类与统计；网络失败不影响扫描。
  const removedIds = [];
  const seenRemoved = new Set();
  for (const g of groups) {
    for (const raw of g.appids || []) {
      const id = Number(raw);
      if (!Number.isFinite(id) || seenRemoved.has(id)) continue;
      seenRemoved.add(id);
      if (!db.games[String(id)]) removedIds.push(id);
    }
  }
  if (removedIds.length) {
    job.update('names', 31, '解析已移除/失效残留条目的名称…');
    await ensureRemovedNames(db, removedIds);
  }

  // 自有 + 家庭共享一起参与分组建议；family 标记用于卡片上的「家庭库」标签
  const library = Object.entries(db.games).map(([id, g]) => ({
    appid: Number(id),
    name: g.name,
    playtime: g.playtime,
    family: !!g.family,
  }));
  const familyCount = library.filter((g) => g.family).length;
  const ownedMap = new Map(library.map((g) => [g.appid, g]));
  const plan = computePending({
    owned: library,
    groups,
    suggestedOnce: db.suggestedOnce,
    ignoredNames: config.ignoreCollections,
    ignoredGames: db.ignoredGames,
    groupedPerRun: config.scan.groupedPerRun,
  });

  // 分组画像：只保留仍存在且有已拥有成员的分组；成员或预期变化后旧分析作废（保留预期文字，便于重新分析）
  if (!db.groupProfiles || typeof db.groupProfiles !== 'object') db.groupProfiles = {};
  const viewAppids = new Map(plan.groupViews.map((g) => [g.name, g.appids]));
  for (const key of Object.keys(db.groupProfiles)) {
    if (!viewAppids.has(key)) {
      delete db.groupProfiles[key];
      continue;
    }
    const prof = db.groupProfiles[key];
    if (prof.analysis && prof.analysis.sig !== analysisSig(memberSig(viewAppids.get(key)), prof.expectation || '')) {
      delete prof.analysis;
    }
  }

  job.throwIfCancelled();
  const engineSig = engineSignature(config);
  const sig = collectionSignature(
    plan.groupViews.map((g) => g.name),
    engineSig,
  );
  const candidates = [...plan.newGames, ...plan.groupedThisRun];

  const toGenerate = [];
  let reused = 0;
  for (const c of candidates) {
    const existing = db.suggestions[String(c.appid)];
    const valid = existing && existing.mode === c.mode && existing.sig === sig && existing.group && !force;
    if (valid) {
      reused++;
    } else {
      toGenerate.push(c);
    }
  }

  let metaUsed = 0;
  let metaTruncated = false;
  const metaOrder = metaOrderFor(toGenerate, config, plan.groupViews, ownedMap);
  if (metaOrder.length) {
    job.update('meta', 42, '补全游戏资料（商店类型/标签）…');
    const r = await ensureMetas(metaOrder, db, {
      budget: config.scan.metaPerRun,
      signal: job.signal,
      onProgress: (used, budget) =>
        job.update('meta', 42 + Math.floor((used / Math.max(1, budget)) * 28), `补全游戏资料（本轮 ${used}/${budget}，已缓存的不计）…`),
    });
    metaUsed = r.used;
    metaTruncated = r.truncated;
  }

  job.throwIfCancelled();
  job.update('suggest', 72, '生成分组建议…');
  const { results, errors } = await generateSuggestions({
    config,
    db,
    candidates: toGenerate,
    groupViews: plan.groupViews,
    ownedMap,
    signal: job.signal,
    onProgress: (i, n) => {
      const total = Math.max(1, n || 1);
      job.update('suggest', 72 + Math.floor(((Math.min(i + 1, total)) / total) * 22), `正在用${config.engine === 'llm' ? '大模型' : '标签规则'}生成建议（第 ${Math.min(i + 1, total)}/${total} 批）…`);
    },
  });

  job.throwIfCancelled();
  const now = nowIso();
  let generated = 0;
  let failed = 0;
  for (const c of toGenerate) {
    const r = results.get(c.appid);
    if (!r) {
      failed++;
      continue;
    }
    db.suggestions[String(c.appid)] = {
      appid: c.appid,
      name: c.name,
      mode: c.mode,
      group: r.group || '',
      isNewGroup: !!r.isNewGroup,
      confidence: r.confidence || 'low',
      reason: r.reason || '',
      engine: r.engine || config.engine,
      sig,
      createdAt: now,
      source: 'generated',
    };
    // 未分组游戏给过建议就记下来：之后它被分进任何组，都不会再出现在「待确认」里。
    // 已分组游戏的「待确认」建议不在这里记：要留在页面上让你看到，点「归档」才归档。
    if (r.group && c.mode === 'new') db.suggestedOnce[String(c.appid)] = now;
    generated++;
  }

  // 清理已不在库存里的记录
  for (const k of Object.keys(db.suggestions)) if (!db.games[k]) delete db.suggestions[k];
  for (const k of Object.keys(db.suggestedOnce)) if (!db.games[k]) delete db.suggestedOnce[k];
  // 已忽略的游戏不需要保留建议（取消忽略后会重新生成）
  for (const k of Object.keys(db.ignoredGames || {})) {
    delete db.suggestions[k];
    delete db.suggestedOnce[k];
  }

  // 先落盘本轮扫描结果（检查点）：随后生成分类描述期间若取消任务，已生成的建议不会丢失
  const notes = [...errors, ...(fam.notes || [])];
  if (failed > 0) notes.push(`${failed} 款游戏没有拿到建议（引擎未返回对应 appid），下次扫描会重试`);
  if (metaTruncated) notes.push(`本轮资料补全额度（${config.scan.metaPerRun}）已用完，剩余游戏下次扫描继续补全`);
  const run = {
    id: crypto.randomUUID().slice(0, 8),
    at: now,
    engine: config.engine,
    owned: library.length,
    familyCount,
    newCount: plan.newGames.length,
    groupedSuggested: plan.groupedThisRun.length,
    groupedDeferred: plan.deferred.length,
    generated,
    reused,
    failed,
    metaUsed,
    notes,
  };
  db.runs.push(run);
  db.runs = db.runs.slice(-40);
  db.lastScanAt = now;
  db.collectionsUserId = restored.chosenUid || '';
  db.collectionsSource = restored.source || '';
  db.warnings = notes;
  saveDb(db);

  // 分类描述：随扫描补齐缺失或成员已变动的分组描述；复用本轮剩余的资料抓取额度，计入资料抓取数
  job.throwIfCancelled();
  let descMsg = '';
  let descError = '';
  let descMeta = { used: 0, truncated: false };
  try {
    descMsg = await describeGroupsJob(job, {
      db,
      config,
      pct: (v) => 94 + Math.floor((v / 100) * 5),
      signal: job.signal,
      persist: false,
      metaBudget: Math.max(0, Number(config.scan.metaPerRun) - metaUsed),
      onMeta: (m) => {
        descMeta = m || descMeta;
      },
    });
  } catch (e) {
    if (job.cancelled || job.signal.aborted || (e && (e.code === 'CANCELLED' || e.name === 'AbortError'))) throw e;
    descError = e && e.message ? e.message : String(e);
  }
  job.throwIfCancelled();

  if (descMeta.used > 0) {
    metaUsed += descMeta.used;
    run.metaUsed = metaUsed;
  }
  if (descMeta.truncated && !metaTruncated) {
    metaTruncated = true;
    notes.push(`本轮资料补全额度（${config.scan.metaPerRun}）已用完，剩余游戏下次扫描继续补全`);
  }
  if (descError) notes.push(`分组分类描述生成失败：${descError}`);
  else if (descMsg && !descMsg.includes('都是最新')) notes.push(descMsg);
  db.warnings = notes;

  saveDb(db);
  job.state = buildState();
}

/** 对单款游戏重新生成建议（同步执行） */
export async function resuggestAppid(appidRaw) {
  const appid = Number(appidRaw);
  if (!Number.isFinite(appid) || appid <= 0) throw new UserError('appid 不正确');
  const config = loadConfig();
  const db = loadDb();
  const game = db.games[String(appid)];
  if (!game) throw new UserError('库存里没有这款游戏，请先完整扫描一次。');
  if (db.ignoredGames && db.ignoredGames[String(appid)]) {
    throw new UserError('这款游戏已被忽略，不再生成建议；如需重新生成，请先到「设置 → 已忽略的游戏」取消忽略。', 'IGNORED');
  }

  const owned = Object.entries(db.games).map(([id, g]) => ({
    appid: Number(id),
    name: g.name,
    playtime: g.playtime,
    family: !!g.family,
  }));
  const ownedMap = new Map(owned.map((g) => [g.appid, g]));
  const plan = computePending({
    owned,
    groups: db.groups,
    suggestedOnce: {},
    ignoredNames: config.ignoreCollections,
    ignoredGames: db.ignoredGames,
    groupedPerRun: 1000000,
  });
  const currentGroups = plan.membership.get(appid) || [];
  const mode = currentGroups.length > 0 ? 'grouped' : 'new';
  const candidate = { appid, name: game.name, playtime: game.playtime, family: !!game.family, mode, currentGroups };

  // 资料：先补候选本身，再补规则引擎所需的组内样本；手动点「重新生成」时允许重试此前抓取失败的游戏
  const order = metaOrderFor([candidate], config, plan.groupViews, ownedMap);
  for (const id of order) {
    const cached = db.metaCache && db.metaCache[String(id)];
    if (cached && cached.failed) delete db.metaCache[String(id)];
  }
  const need = order.filter((id) => !metaIsFresh(db.metaCache && db.metaCache[String(id)]));
  if (need.length) {
    await ensureMetas(order, db, { budget: Math.max(12, need.length) });
  }

  const { results, errors } = await generateSuggestions({
    config,
    db,
    candidates: [candidate],
    groupViews: plan.groupViews,
    ownedMap,
  });
  const r = results.get(appid);
  if (!r) throw new UserError(errors[0] || '没有拿到建议，请检查大模型设置后重试。', 'NO_RESULT');

  const now = nowIso();
  const sig = collectionSignature(
    plan.groupViews.map((g) => g.name),
    engineSignature(config),
  );
  db.suggestions[String(appid)] = {
    appid,
    name: game.name,
    mode,
    group: r.group || '',
    isNewGroup: !!r.isNewGroup,
    confidence: r.confidence || 'low',
    reason: r.reason || '',
    engine: r.engine || config.engine,
    sig,
    createdAt: now,
    source: 'generated',
  };
  if (r.group && mode === 'new') db.suggestedOnce[String(appid)] = now;
  saveDb(db);
  return buildState();
}

/** 「待确认」里点「归档」：把该游戏归档，之后不再出现在待确认列表 */
export function ackAppid(appidRaw) {
  const appid = Number(appidRaw);
  if (!Number.isFinite(appid) || appid <= 0) throw new UserError('appid 不正确');
  const db = loadDb();
  if (!db.games[String(appid)]) throw new UserError('库存里没有这款游戏，请先完整扫描一次。');
  db.suggestedOnce[String(appid)] = nowIso();
  saveDb(db);
  return buildState();
}

/**
 * 忽略一款游戏：Steam Web API 仍会返回许可证没撤销的测试版/试玩版/已从库里移除的游戏，
 * 忽略后它不再出现在「未分组」「待确认」「分组总览」里，也不会再生成建议；可在设置里取消忽略。
 */
export function ignoreAppid(appidRaw) {
  const appid = Number(appidRaw);
  if (!Number.isFinite(appid) || appid <= 0) throw new UserError('appid 不正确');
  const db = loadDb();
  const game = db.games[String(appid)];
  if (!game) throw new UserError('库存里没有这款游戏，请先完整扫描一次。');
  db.ignoredGames[String(appid)] = {
    appid,
    name: game.name,
    playtime: Number(game.playtime) || 0,
    at: nowIso(),
  };
  delete db.suggestions[String(appid)];
  delete db.suggestedOnce[String(appid)];
  saveDb(db);
  return buildState();
}

/** 取消忽略：该游戏重新出现在待处理列表，下次扫描会重新生成建议 */
export function unignoreAppid(appidRaw) {
  const appid = Number(appidRaw);
  if (!Number.isFinite(appid) || appid <= 0) throw new UserError('appid 不正确');
  const db = loadDb();
  if (db.ignoredGames && db.ignoredGames[String(appid)]) {
    delete db.ignoredGames[String(appid)];
    saveDb(db);
  }
  return buildState();
}

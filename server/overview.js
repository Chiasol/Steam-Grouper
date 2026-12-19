import crypto from 'node:crypto';
import { loadConfig, loadDb, saveDb } from './store.js';
import { callChat, parseJsonLoose } from './engine.js';
import { createGroupNameAllocator, describeNamingConvention, parseSeriesPrefix, stripSeriesPrefix } from './naming.js';
import { ensureMetas, metaIsFresh } from './metadata.js';
import { runJob, UserError } from './jobs.js';

export function headerUrl(appid) {
  return `https://cdn.cloudflare.steamstatic.com/steam/apps/${appid}/header.jpg`;
}

/** 分组成员签名：成员（含顺序无关）变化后，旧的分类描述 / 预期分析就过期了 */
export function memberSig(appids) {
  const ids = (appids || [])
    .map(Number)
    .filter(Number.isFinite)
    .sort((a, b) => a - b);
  return crypto.createHash('sha1').update(ids.join(',')).digest('hex').slice(0, 12);
}

export function analysisSig(membersSig, expectation) {
  return crypto
    .createHash('sha1')
    .update(`${membersSig}#${String(expectation || '').trim()}`)
    .digest('hex')
    .slice(0, 12);
}

function gamesMapOf(db) {
  const ignored = db.ignoredGames || {};
  const map = new Map();
  for (const [id, g] of Object.entries(db.games || {})) {
    if (ignored[id]) continue; // 用户已忽略的游戏：不参与总览与「按预期重新分类」
    map.set(Number(id), {
      appid: Number(id),
      name: g.name,
      playtime: Number(g.playtime) || 0,
      family: !!g.family,
    });
  }
  return map;
}

/** 现有分组，只保留「组内有已拥有游戏」的分组（空组/被忽略的分组不参与） */
function groupViewsOf(db, config) {
  const ownedIds = new Set(gamesMapOf(db).keys());
  const ignored = new Set(config.ignoreCollections || []);
  return (db.groups || [])
    .filter((g) => g && g.name && !ignored.has(g.name))
    .map((g) => {
      const all = [...new Set((g.appids || []).map(Number).filter(Number.isFinite))];
      const owned = all.filter((id) => ownedIds.has(id));
      const removed = all.filter((id) => !ownedIds.has(id));
      return { name: g.name, appids: owned, removed, total: all.length };
    })
    .filter((g) => g.appids.length > 0);
}

function sortByPlaytime(appids, gamesMap) {
  return [...appids].sort((a, b) => {
    const ga = gamesMap.get(a) || { playtime: 0, name: '' };
    const gb = gamesMap.get(b) || { playtime: 0, name: '' };
    return gb.playtime - ga.playtime || ga.name.localeCompare(gb.name, 'zh') || a - b;
  });
}

/** 供大模型参考的一行游戏资料 */
function gameDetailLine(appid, game, meta) {
  const parts = [`appid=${appid}`, `名称=${game.name}`];
  if (game.playtime != null) parts.push(`时长=${(game.playtime / 60).toFixed(1)}h`);
  if (meta && !meta.failed) {
    if (meta.genres && meta.genres.length) parts.push(`类型=${meta.genres.join('/')}`);
    if (meta.tags && meta.tags.length) parts.push(`标签=${meta.tags.slice(0, 10).join('/')}`);
    if (meta.desc) parts.push(`简介=${meta.desc}`);
  }
  return '- ' + parts.join(' | ');
}

/* ---------------- 总览数据 ---------------- */

function shapeAnalysis(raw, gamesMap, membersSig, expectation) {
  const nameOf = (id) => (gamesMap.get(Number(id)) || {}).name || `#${id}`;
  const members = Array.isArray(raw.members) ? raw.members : [];
  const newGames = Array.isArray(raw.newGames) ? raw.newGames : [];
  const moves = members
    .filter((m) => m.action === 'move' && m.toGroup)
    .map((m) => ({
      appid: m.appid,
      name: nameOf(m.appid),
      toGroup: m.toGroup,
      isNewGroup: !!m.isNewGroup,
      reason: m.reason || '',
    }));
  const adds = newGames
    .filter((m) => m.action === 'add')
    .map((m) => ({ appid: m.appid, name: nameOf(m.appid), reason: m.reason || '' }));
  const skips = newGames
    .filter((m) => m.action !== 'add')
    .map((m) => ({ appid: m.appid, name: nameOf(m.appid), reason: m.reason || '', missing: !!m.missing }));
  return {
    suggestedName: raw.suggestedName || '',
    nameReason: raw.nameReason || '',
    description: raw.description || '',
    at: raw.at || '',
    engine: raw.engine || 'llm',
    stale: !!raw.sig && raw.sig !== analysisSig(membersSig, expectation),
    keepCount: members.filter((m) => m.action !== 'move').length,
    moveCount: moves.length,
    addCount: adds.length,
    skipCount: skips.length,
    moves,
    adds,
    skips,
  };
}

export function buildOverview(db, config) {
  const gamesMap = gamesMapOf(db);
  const views = groupViewsOf(db, config);
  const memberOf = new Set();
  for (const g of views) for (const id of g.appids) memberOf.add(id);

  const profiles = db.groupProfiles || {};
  const removedNames = db.removedNames || {};
  const allRemoved = new Set();
  const groups = views.map((g) => {
    const prof = profiles[g.name] || {};
    const mSig = memberSig(g.appids);
    const games = sortByPlaytime(g.appids, gamesMap)
      .map((id) => gamesMap.get(id))
      .filter(Boolean)
      .map((x) => ({ appid: x.appid, name: x.name, playtime: x.playtime, family: !!x.family, headerUrl: headerUrl(x.appid) }));
    const removed = g.removed
      .map((id) => {
        allRemoved.add(id);
        const cached = removedNames[String(id)];
        return { appid: id, name: (cached && cached.name) || '' };
      })
      .sort((a, b) => {
        if (!a.name && b.name) return 1;
        if (a.name && !b.name) return -1;
        return a.name.localeCompare(b.name, 'zh') || a.appid - b.appid;
      });
    const analysis = prof.analysis ? shapeAnalysis(prof.analysis, gamesMap, mSig, prof.expectation || '') : null;
    return {
      name: g.name,
      count: g.appids.length,
      removedCount: removed.length,
      notOwnedCount: removed.length, // 旧字段名，保留兼容
      removed,
      games,
      description: prof.description || '',
      descriptionStale: !!(prof.description && prof.descSig && prof.descSig !== mSig),
      descSource: prof.descSource || '',
      descAt: prof.descAt || '',
      expectation: prof.expectation || '',
      expectationAt: prof.expectationAt || '',
      analysis,
    };
  });
  // 分组卡片按名称排序（中文按拼音、英文按字母），不依赖 Steam 收藏夹的原始顺序
  groups.sort((a, b) => a.name.localeCompare(b.name, 'zh'));

  const ungrouped = [...gamesMap.values()]
    .filter((g) => !memberOf.has(g.appid))
    .sort((a, b) => a.name.localeCompare(b.name, 'zh') || a.appid - b.appid)
    .map((x) => ({ appid: x.appid, name: x.name, playtime: x.playtime, family: !!x.family, headerUrl: headerUrl(x.appid) }));

  return {
    totalOwned: gamesMap.size,
    groupedCount: gamesMap.size - ungrouped.length,
    ungroupedCount: ungrouped.length,
    removedTotal: allRemoved.size,
    ungrouped,
    groups,
  };
}

/* ---------------- 分组分类描述 ---------------- */

/** 无大模型时的兜底：按组内游戏最常见的类型/标签拼一句描述 */
export function statsDescription(db, appids) {
  const genreCount = new Map();
  const tagCount = new Map();
  let withMeta = 0;
  for (const id of appids) {
    const m = db.metaCache && db.metaCache[String(id)];
    if (!m || m.failed) continue;
    withMeta++;
    for (const g of m.genres || []) genreCount.set(g, (genreCount.get(g) || 0) + 1);
    for (const t of (m.tags || []).slice(0, 8)) tagCount.set(t, (tagCount.get(t) || 0) + 1);
  }
  if (!withMeta) return `共 ${appids.length} 款游戏；暂时没有足够的类型/标签资料来自动概括。`;
  const top = (map, n) =>
    [...map.entries()]
      .sort((a, b) => b[1] - a[1])
      .slice(0, n)
      .map(([k]) => k);
  const parts = [];
  const genres = top(genreCount, 3);
  const tags = top(tagCount, 5);
  if (genres.length) parts.push(`主要类型：${genres.join('、')}`);
  if (tags.length) parts.push(`常见标签：${tags.join('、')}`);
  return `共 ${appids.length} 款游戏（${withMeta} 款有标签资料），${parts.join('；')}。`;
}

export const DESCRIBE_SYSTEM_PROMPT = `你是 Steam 游戏库整理助手。用户会给出他现有的自定义分组，以及每个分组里已拥有的游戏名单（含商店类型、标签、简介）。
请为每个分组写一段「分类描述」，帮用户核对这个组实际收的是什么游戏。
要求：
1. 每个分组用 1–2 句中文（不超过 140 字）：先概括这个组共同的核心类型/玩法/题材，或它明显是按什么标准在分（系列、来源、人数、类型等）；再点出边界——什么样的游戏适合放进来、什么样的不适合。
2. 必须基于给出的游戏实际特征，不要臆测没有的成员；分组名有个人含义时（如 ~Humble Pile、2-Player Adventure）要结合成员解释它实际在收什么。
3. 每个给出的分组都必须输出且只输出一次，name 用分组原名。
4. 只输出 JSON，不要 Markdown 或解释文字。
输出格式：{"groups":[{"name":"分组原名","description":"分类描述"}]}`;

export function buildDescribeUserPrompt(db, targets, gamesMap) {
  const lines = ['【分组与成员】'];
  for (const g of targets) {
    const list = sortByPlaytime(g.appids, gamesMap)
      .map((id) => {
        const game = gamesMap.get(id) || { name: `#${id}` };
        const m = db.metaCache && db.metaCache[String(id)];
        const extra = [];
        if (m && !m.failed) {
          if (m.genres && m.genres.length) extra.push(`类型：${m.genres.join('/')}`);
          if (m.tags && m.tags.length) extra.push(`标签：${m.tags.slice(0, 10).join('/')}`);
          if (m.desc) extra.push(String(m.desc).slice(0, 60));
        }
        return `${game.name}（${extra.join('；') || '暂无资料'}）`;
      })
      .join('、');
    lines.push(`- ${g.name}（${g.appids.length} 款）：${list}`);
  }
  lines.push('', '请按系统要求为每个分组输出分类描述，只输出 JSON。');
  return lines.join('\n');
}

export function parseDescribePayload(text, names) {
  const data = parseJsonLoose(text);
  const arr = Array.isArray(data) ? data : data && (data.groups || data.results || data.items || data.data);
  if (!Array.isArray(arr)) throw new Error('大模型输出的 JSON 里没有 groups 数组');
  const wanted = new Set((names || []).map(String));
  const out = new Map();
  for (const raw of arr) {
    if (!raw || typeof raw !== 'object') continue;
    const name = String(raw.name ?? raw.group ?? raw.title ?? '').trim();
    const description = String(raw.description ?? raw.desc ?? raw.summary ?? '')
      .replace(/\s+/g, ' ')
      .trim()
      .slice(0, 240);
    if (!name || !description || (wanted.size && !wanted.has(name)) || out.has(name)) continue;
    out.set(name, description);
  }
  return out;
}

export async function requestGroupDescriptions(config, db, targets, { signal } = {}) {
  const gamesMap = gamesMapOf(db);
  const user = buildDescribeUserPrompt(db, targets, gamesMap);
  const content = await callChat(config.llm, { system: DESCRIBE_SYSTEM_PROMPT, user, temperature: 0.2, signal });
  return parseDescribePayload(
    content,
    targets.map((t) => t.name),
  );
}

/* ---------------- 按玩家预期：组名建议 + 重新分类 ---------------- */

export const ANALYZE_SYSTEM_PROMPT = `你是 Steam 游戏库整理助手。用户觉得某个现有分组的实际分类与他的预期不一致，给出了他对这个分组的新预期。
请按新预期完成：
1. 组名建议：给出一个简短、贴切的组名（2–10 个字/词），必须沿用下方【现有分组命名规律】的语言、大小写与连接符风格，与用户其它分组协调；若现名已经贴切可给原名。
2. 分类描述：按新预期重新写 1–2 句该组的分类描述（适合收什么、不适合收什么，不超过 140 字）。
3. 重新分类组内游戏：逐款判断是否符合新预期。符合 → action 填 keep；不符合 → action 填 move，并在 to_group 给出去处：优先从现有分组中选最合适的一个；现有分组都不合适时给出一个新分组名并把 new_group 设为 true，新分组名同样必须符合【现有分组命名规律】（同一语言、大小写与连接符习惯，不用占位名，不与现有分组重名）。不要因为「现有分组都不贴合」就勉强留在本组。
4. 重新判断未分组的新游戏：符合这个组新定位的 → action 填 add（加入本组）；不符合的 → action 填 skip。
要求：
- 列出的每款组内游戏都必须出现在 members 里、每款未分组新游戏都必须出现在 new_games 里，各自只出现一次。
- 理由写一句具体、可核对的中文（不超过 60 字）。
- 只输出 JSON，不要 Markdown 或解释文字。
输出格式：
{"suggested_name":"组名","name_reason":"一句话","description":"分类描述","members":[{"appid":123,"action":"keep","reason":"..."},{"appid":124,"action":"move","to_group":"目标组名","new_group":false,"reason":"..."}],"new_games":[{"appid":200,"action":"add","reason":"..."}]}`;

export function buildAnalyzeUserPrompt({ db, target, targetDesc, otherGroups, newGames, expectation }) {
  const gamesMap = gamesMapOf(db);
  const metaOf = (id) => db.metaCache && db.metaCache[String(id)];
  const lines = [];
  lines.push('【这个分组的现状】');
  lines.push(`名称：${target.name}（共 ${target.appids.length} 款已拥有游戏）`);
  lines.push(`现有分类描述：${targetDesc || '（暂无）'}`);
  lines.push('组内游戏：');
  for (const id of sortByPlaytime(target.appids, gamesMap)) {
    lines.push(gameDetailLine(id, gamesMap.get(id) || { name: `#${id}`, playtime: 0 }, metaOf(id)));
  }

  lines.push('', '【其他现有分组】（不合适的组内游戏可移到这里；也可新建分组）');
  for (const g of otherGroups) {
    const ex = sortByPlaytime(g.appids, gamesMap)
      .slice(0, 4)
      .map((id) => (gamesMap.get(id) || {}).name)
      .filter(Boolean)
      .join('、');
    lines.push(`- ${g.name}（${g.appids.length} 款${ex ? `；示例：${ex}` : ''}）`);
  }

  const namingBlock = describeNamingConvention([target.name, ...otherGroups.map((g) => g.name)]);
  if (namingBlock) lines.push('', namingBlock);

  lines.push('', '【未分组的新游戏】');
  if (!newGames.length) lines.push('（没有未分组的新游戏）');
  else {
    for (const id of newGames) {
      lines.push(gameDetailLine(id, gamesMap.get(id) || { name: `#${id}`, playtime: 0 }, metaOf(id)));
    }
  }

  lines.push('', '【玩家的预期】', expectation);
  lines.push('', '请按系统要求输出 JSON。');
  return lines.join('\n');
}

const cleanText = (v, max) =>
  String(v ?? '')
    .replace(/\s+/g, ' ')
    .trim()
    .slice(0, max);

export function parseAnalyzePayload(text, { name, memberIds = [], newIds = [], existingNames = [] }) {
  const data = parseJsonLoose(text);
  const d = Array.isArray(data) ? {} : data || {};
  const alloc = createGroupNameAllocator(existingNames || []);
  let suggestedName = cleanText(d.suggested_name ?? d.suggestedName ?? d.group_name ?? d.name, 40) || name;
  // 现有分组带编号前缀（如「09 | Strategy & Sim」）时，改后的组名沿用本组原编号前缀
  const targetPrefix = parseSeriesPrefix(name);
  if (targetPrefix) {
    const core = stripSeriesPrefix(suggestedName) || cleanText(name, 40);
    const rawName = String(name || '').trim();
    const prefixText = rawName.slice(0, rawName.length - targetPrefix.rest.length);
    suggestedName = `${prefixText}${core}`.slice(0, 60);
  }
  const nameReason = cleanText(d.name_reason ?? d.nameReason, 160);

  const rawMembers = Array.isArray(d.members) ? d.members : Array.isArray(d.games) ? d.games : [];
  const memberMap = new Map();
  for (const r of rawMembers) {
    if (!r || typeof r !== 'object') continue;
    const id = Number(r.appid ?? r.appId ?? r.id);
    if (Number.isFinite(id) && !memberMap.has(id)) memberMap.set(id, r);
  }
  const members = [];
  for (const id of (memberIds || []).map(Number)) {
    const r = memberMap.get(id);
    if (!r) {
      members.push({ appid: id, action: 'keep', toGroup: '', isNewGroup: false, reason: '模型未判断，暂按保留显示，请手动确认', missing: true });
      continue;
    }
    const actionRaw = String(r.action ?? r.verdict ?? '').toLowerCase();
    const reason = cleanText(r.reason ?? r.why, 120);
    if (actionRaw === 'move' || actionRaw === 'remove' || actionRaw === '移出') {
      const rawTo = cleanText(r.to_group ?? r.toGroup ?? r.target ?? r.group, 60);
      const norm = rawTo ? alloc.normalize(rawTo) : { group: '', isNewGroup: false };
      const toGroup = norm.group;
      if (toGroup && toGroup !== name) {
        members.push({ appid: id, action: 'move', toGroup, isNewGroup: norm.isNewGroup, reason: reason || `建议移到「${toGroup}」` });
        continue;
      }
      members.push({ appid: id, action: 'keep', toGroup: '', isNewGroup: false, reason: reason || '模型未给出有效目标分组，暂按保留显示', missing: true });
      continue;
    }
    members.push({ appid: id, action: 'keep', toGroup: '', isNewGroup: false, reason: reason || '符合新预期，保留' });
  }

  const rawNew = Array.isArray(d.new_games)
    ? d.new_games
    : Array.isArray(d.newGames)
      ? d.newGames
      : Array.isArray(d.ungrouped)
        ? d.ungrouped
        : [];
  const newMap = new Map();
  for (const r of rawNew) {
    if (!r || typeof r !== 'object') continue;
    const id = Number(r.appid ?? r.appId ?? r.id);
    if (Number.isFinite(id) && !newMap.has(id)) newMap.set(id, r);
  }
  const newGames = [];
  for (const id of (newIds || []).map(Number)) {
    const r = newMap.get(id);
    if (!r) {
      newGames.push({ appid: id, action: 'skip', reason: '模型未判断，暂不加入', missing: true });
      continue;
    }
    const actionRaw = String(r.action ?? r.verdict ?? '').toLowerCase();
    const add = ['add', 'join', 'include', 'yes', '加入', 'keep'].includes(actionRaw) || r.add === true;
    newGames.push({ appid: id, action: add ? 'add' : 'skip', reason: cleanText(r.reason ?? r.why, 120) });
  }

  return {
    suggestedName,
    nameReason,
    description: cleanText(d.description ?? d.desc, 240),
    members,
    newGames,
  };
}

/* ---------------- 后台任务 ---------------- */

function nowIso() {
  return new Date().toISOString();
}

function llmReady(config) {
  return !!(config.llm && config.llm.baseUrl && config.llm.model);
}

/** 补全指定游戏的资料（跳过有效缓存；手动触发时允许重试此前失败的）；budgetLimit 为调用方可给的抓取上限 */
async function refreshMetas(job, db, ids, { fromPct, toPct, label, signal, persist = true, budgetLimit = null }) {
  const need = [...new Set(ids.map(Number).filter(Number.isFinite))].filter((id) => !metaIsFresh(db.metaCache[String(id)]));
  if (!need.length) return { used: 0, truncated: false };
  for (const id of need) {
    const m = db.metaCache[String(id)];
    if (m && m.failed) delete db.metaCache[String(id)];
  }
  const limited = budgetLimit != null && Number.isFinite(Number(budgetLimit));
  const budget = limited ? Math.max(0, Math.min(60, need.length, Math.floor(Number(budgetLimit)))) : Math.min(60, need.length);
  if (budget <= 0) return { used: 0, truncated: true };
  job.update('meta', fromPct, `${label}（需要补 ${need.length} 款资料）…`);
  const r = await ensureMetas(need, db, {
    budget,
    signal: signal || job.signal,
    onProgress: (used, total) =>
      job.update('meta', fromPct + Math.floor((used / Math.max(1, total)) * (toPct - fromPct)), `${label}（补资料 ${used}/${total}）…`),
  });
  if (persist) saveDb(db);
  return { used: (r && r.used) || 0, truncated: !!(r && r.truncated) };
}

const DESCRIBE_BATCH_SIZE = 8;

function chunkList(arr, size) {
  const out = [];
  for (let i = 0; i < arr.length; i += size) out.push(arr.slice(i, i + size));
  return out;
}

/**
 * 生成分组分类描述。
 * 默认独立读写数据库；扫描任务会传入现有 db/config 并设 persist=false，把描述生成并入扫描的进度与保存。
 * pct 用于把本函数的内部进度（0–100）映射到调用方的进度区间；
 * metaBudget 为资料抓取上限（扫描传入剩余额度），onMeta 回调告知本次实际抓取数与是否被截断。
 */
export async function describeGroupsJob(
  job,
  { names, force, db: dbIn, config: configIn, pct = (v) => v, signal, persist = true, metaBudget = null, onMeta = null } = {},
) {
  const config = configIn || loadConfig();
  const db = dbIn || loadDb();
  const gamesMap = gamesMapOf(db);
  const views = groupViewsOf(db, config);
  const wanted = Array.isArray(names) && names.length ? new Set(names.map(String)) : null;

  const targets = [];
  for (const g of views) {
    if (wanted && !wanted.has(g.name)) continue;
    const prof = db.groupProfiles[g.name] || {};
    const stale = !prof.description || prof.descSig !== memberSig(g.appids);
    // 指定了分组：点了就重新生成；未指定：只补缺失或过期的
    if (wanted || force || stale) targets.push(g);
  }
  if (!targets.length) {
    if (wanted) throw new UserError('没有找到这个分组，或组内没有已拥有的游戏（若刚在 Steam 里改动过，请先重新扫描）。', 'BAD_GROUP');
    return '所有分组的分类描述都是最新的';
  }

  if (config.engine !== 'llm') {
    job.update('desc', pct(55), '按标签统计生成分类描述…');
    const now = nowIso();
    for (const g of targets) {
      const prof = db.groupProfiles[g.name] || {};
      prof.description = statsDescription(db, g.appids);
      prof.descSource = 'stats';
      prof.descAt = now;
      prof.descSig = memberSig(g.appids);
      db.groupProfiles[g.name] = prof;
    }
    if (persist) saveDb(db);
    return `已为 ${targets.length} 个分组生成分类描述（标签统计）`;
  }

  if (!llmReady(config)) throw new UserError('大模型配置不完整（缺少接口地址或模型名称），请先到「设置」补全。', 'NEED_LLM');

  const ids = [];
  for (const g of targets) ids.push(...g.appids);
  const metaRes = await refreshMetas(job, db, ids, {
    fromPct: pct(8),
    toPct: pct(48),
    label: '补全游戏资料',
    signal,
    persist,
    budgetLimit: metaBudget,
  });
  if (typeof onMeta === 'function') onMeta(metaRes);

  // 分组多时分批请求，避免单次提示词过长导致超时或返回不完整
  const batches = chunkList(targets, DESCRIBE_BATCH_SIZE);
  const map = new Map();
  const batchErrors = [];
  for (let i = 0; i < batches.length; i++) {
    if (typeof job.throwIfCancelled === 'function') job.throwIfCancelled();
    if (job.cancelled || (job.signal && job.signal.aborted)) {
      const e = new Error('任务已取消');
      e.code = 'CANCELLED';
      throw e;
    }
    const batch = batches[i];
    job.update('desc', pct(52 + Math.floor((i / batches.length) * 38)), `正在生成分类描述（第 ${i + 1}/${batches.length} 批，共 ${targets.length} 个分组）…`);
    try {
      const part = await requestGroupDescriptions(config, db, batch, { signal });
      for (const [name, description] of part) if (!map.has(name)) map.set(name, description);
    } catch (e) {
      if (job.cancelled || (job.signal && job.signal.aborted) || (e && (e.code === 'CANCELLED' || e.name === 'AbortError'))) throw e;
      batchErrors.push(e && e.message ? e.message : String(e));
    }
  }
  if (!map.size) {
    throw new UserError(batchErrors.length ? `大模型没有返回可用的分类描述（${batchErrors[0]}），请重试。` : '大模型没有返回可用的分类描述，请重试。', 'NO_RESULT');
  }
  job.update('desc', pct(92), '保存分类描述…');

  const now = nowIso();
  for (const g of targets) {
    const description = map.get(g.name);
    if (!description) continue;
    const prof = db.groupProfiles[g.name] || {};
    prof.description = description;
    prof.descSource = 'llm';
    prof.descAt = now;
    prof.descSig = memberSig(g.appids);
    db.groupProfiles[g.name] = prof;
  }
  if (persist) saveDb(db);
  const missing = targets.filter((g) => !map.has(g.name)).map((g) => g.name);
  return `已生成 ${map.size} 个分组的分类描述${missing.length ? `；${missing.length} 个分组模型未返回（${missing.join('、')}），可在分组总览里对该组点「重新生成描述」` : ''}`;
}

export async function analyzeGroupJob(job, { name, expectation } = {}) {
  const groupName = String(name || '').trim();
  const exp = cleanText(expectation, 300);
  if (!groupName) throw new UserError('缺少分组名。', 'BAD_GROUP');
  if (!exp) throw new UserError('请先写下你对这个分组的预期（例如：这个组只收能双人同屏的合作游戏）。', 'NEED_EXPECTATION');

  const config = loadConfig();
  if (config.engine !== 'llm') {
    throw new UserError('「按预期重新分类」需要大模型：请到「设置」把引擎切到「大模型」并填写接口地址、模型名与 API Key。', 'NEED_LLM');
  }
  if (!llmReady(config)) throw new UserError('大模型配置不完整（缺少接口地址或模型名称），请先到「设置」补全。', 'NEED_LLM');

  const db = loadDb();
  const gamesMap = gamesMapOf(db);
  const views = groupViewsOf(db, config);
  const target = views.find((g) => g.name === groupName);
  if (!target) {
    throw new UserError('没有找到这个分组，或组内没有已拥有的游戏（若刚在 Steam 里改动过，请先重新扫描）。', 'BAD_GROUP');
  }

  const groupedAny = new Set();
  for (const g of views) for (const id of g.appids) groupedAny.add(id);
  const ungroupedIds = [...gamesMap.keys()]
    .filter((id) => !groupedAny.has(id))
    .sort((a, b) => gamesMap.get(a).name.localeCompare(gamesMap.get(b).name, 'zh') || a - b);

  await refreshMetas(job, db, [...target.appids, ...ungroupedIds], { fromPct: 8, toPct: 40, label: '补全游戏资料' });

  const profile = db.groupProfiles[groupName] || {};
  job.update('analyze', 46, '正在让大模型按预期给组名建议并重新分类（组内游戏 + 未分组游戏）…');
  const user = buildAnalyzeUserPrompt({
    db,
    target,
    targetDesc: profile.description || '',
    otherGroups: views.filter((g) => g.name !== groupName),
    newGames: ungroupedIds,
    expectation: exp,
  });
  const content = await callChat(config.llm, { system: ANALYZE_SYSTEM_PROMPT, user, temperature: 0.2 });
  const parsed = parseAnalyzePayload(content, {
    name: groupName,
    memberIds: target.appids,
    newIds: ungroupedIds,
    existingNames: views.map((g) => g.name),
  });

  job.update('save', 92, '保存分析结果…');
  const now = nowIso();
  const mSig = memberSig(target.appids);
  const prof = { ...profile };
  prof.expectation = exp;
  prof.expectationAt = now;
  if (parsed.description) {
    prof.description = parsed.description;
    prof.descSource = 'llm';
    prof.descAt = now;
    prof.descSig = mSig;
  }
  prof.analysis = {
    suggestedName: parsed.suggestedName,
    nameReason: parsed.nameReason,
    description: parsed.description || prof.description || '',
    members: parsed.members,
    newGames: parsed.newGames,
    at: now,
    engine: 'llm',
    sig: analysisSig(mSig, exp),
  };
  db.groupProfiles[groupName] = prof;
  saveDb(db);

  const moved = parsed.members.filter((m) => m.action === 'move').length;
  const added = parsed.newGames.filter((m) => m.action === 'add').length;
  return `「${groupName}」已按预期重新分析：组名建议「${parsed.suggestedName}」，建议移出 ${moved} 款、未分组加入 ${added} 款`;
}

/* ---------------- 路由层调用的启动函数 ---------------- */

export function startDescribeGroups(body, buildStateFn) {
  const opts = {
    names: Array.isArray(body && body.names) ? body.names.map(String) : null,
    force: !!(body && body.force),
  };
  return runJob(
    'overview-describe',
    async (job) => {
      job.update('start', 2, '准备生成分类描述…');
      const msg = await describeGroupsJob(job, opts);
      job.state = buildStateFn();
      return msg;
    },
    { ifBusy: 'reject' },
  );
}

export function startAnalyzeGroup(body, buildStateFn) {
  const opts = { name: body && body.name, expectation: body && body.expectation };
  return runJob(
    'overview-analyze',
    async (job) => {
      job.update('start', 2, '准备按预期分析…');
      const msg = await analyzeGroupJob(job, opts);
      job.state = buildStateFn();
      return msg;
    },
    { ifBusy: 'reject' },
  );
}

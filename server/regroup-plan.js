/**
 * 「按规则重置并重新分组」的方案生成部分（仅大模型引擎，纯计算 + LLM 调用，不读不写本地文件）：
 *   1) 库存清点与统计、提示词构建（设计 → 批量分配 → 漏项补充分组）
 *   2) 解析与校验：方案组名、命名规律、分配结果
 *   3) generateRegroupPlanData：生成可预览方案（不修改 Steam）
 * 后台任务、规则保存与写入在 regroup.js。
 */
import crypto from 'node:crypto';
import { callChat, parseJsonLoose } from './engine.js';
import {
  GENERIC_TAGS,
  analyzeNamingStyle,
  describeNamingConvention,
  formatSeriesPrefix,
  namingIssue,
  parseSeriesPrefix,
  resolveExistingGroupName,
  stripSeriesPrefix,
} from './naming.js';
import { collectionsSignature } from './steam-write.js';
import { UserError } from './jobs.js';

export const MAX_RULES_LENGTH = 6000;
export const MAX_GROUPS = 30;

function cleanText(v, max) {
  return String(v == null ? '' : v)
    .replace(/\s+/g, ' ')
    .trim()
    .slice(0, max);
}

function cleanGroupName(v) {
  return cleanText(v, 40).replace(/^["'“”‘’「」『』]+|["'“”‘’「」『』]+$/g, '').trim();
}

export function nowIso() {
  return new Date().toISOString();
}

/* ---------------- 库存与统计 ---------------- */

export function libraryForRegroup(db) {
  const ignored = db.ignoredGames || {};
  return Object.entries(db.games || {})
    .filter(([id, g]) => g && !ignored[id])
    .map(([id, g]) => ({
      appid: Number(id),
      name: String(g.name || `#${id}`),
      playtime: Number(g.playtime) || 0,
      family: !!g.family,
    }))
    .sort((a, b) => a.name.localeCompare(b.name, 'zh') || a.appid - b.appid);
}

export function librarySignature(db) {
  const ids = libraryForRegroup(db)
    .map((g) => g.appid)
    .sort((a, b) => a - b);
  return crypto.createHash('sha1').update(ids.join(',')).digest('hex').slice(0, 12);
}

export function collectMetaStats(db, library) {
  const genreCount = new Map();
  const tagCount = new Map();
  let withMeta = 0;
  let missing = 0;
  for (const g of library) {
    const m = db.metaCache && db.metaCache[String(g.appid)];
    if (!m || m.failed) {
      missing++;
      continue;
    }
    withMeta++;
    for (const genre of Array.isArray(m.genres) ? m.genres : []) {
      const k = String(genre).trim();
      if (k) genreCount.set(k, (genreCount.get(k) || 0) + 1);
    }
    for (const tag of Array.isArray(m.tags) ? m.tags.slice(0, 10) : []) {
      const k = String(tag).trim();
      if (!k || GENERIC_TAGS.has(k.toLowerCase())) continue;
      tagCount.set(k, (tagCount.get(k) || 0) + 1);
    }
  }
  const top = (map, n) =>
    [...map.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0], 'zh')).slice(0, n);
  return {
    withMeta,
    missing,
    genres: top(genreCount, 18),
    tags: top(tagCount, 45),
  };
}

/* ---------------- 提示词 ---------------- */

export const REGROUP_DESIGN_SYSTEM_PROMPT = `你是 Steam 游戏库整理助手。用户要按他自己写的【分组规则】把整个库存重新分组：重置现有分组，再让每款游戏归入一个组。
你会看到：用户的分组规则、现有分组的命名规律、库存概览（类型/标签统计、代表游戏）和游戏名单。现有分组只用来参考命名风格，不要照搬它的成员划分（除非规则要求）。
请先设计一套完整的分组方案（每个组一个名字 + 一句分类描述）：
1. 严格遵循【用户的分组规则】：规则里写明的分组名、分组数量、粒度、必须单列/合并/禁止的主题，全部照做；规则优先于下面的默认建议。
2. 组名：除非规则明确指定组名，否则沿用【现有分组命名规律】的语言、大小写、词数与连接符风格；只写简短的主题词，不用「其他 / 杂项 / 未分类 / 新分组 / Group 1」这类占位名，不重名、不为同一主题起近义名。
3. 分组要能覆盖库存里的主要玩法/题材/模式/系列；避免为只有 1 款且无特殊含义的游戏单独建组；组数通常控制在 5–15 个（规则另有要求时以规则为准），最多不超过 30 个。
4. 只输出 JSON，不要 Markdown 或解释文字。
输出格式：
{"groups":[{"name":"组名","description":"一句话：这个组收什么、不收什么（不超过 80 字）"}]}`;

export const REGROUP_ASSIGN_SYSTEM_PROMPT = `你是 Steam 游戏库整理助手。已经按用户规则设计好了【分组方案】，现在请把给定的一批游戏逐款分到方案中的一个组。
要求：
1. 每款游戏必须给出且只输出一个 group，值必须是【分组方案】里的组名之一（照抄组名，不要改写、翻译或另造新组名）。
2. 按核心玩法、游戏模式、题材判断；游玩时长只作辅助，不要因为时长高就放错组。
3. 只有当确实没有任何组适合这款游戏时，group 才填空字符串 ""，并在 reason 说明它缺什么样的组；能合理归入某个组就不要留空。
4. reason 写一句中文（不超过 40 字），具体、可核对（例如：双人同屏合作闯关，属于「Co-op」组）。
5. 只输出 JSON，不要 Markdown 或解释文字。
输出格式：
{"assignments":[{"appid":123,"group":"组名","reason":"一句话理由"}]}`;

export const REGROUP_EXTRA_GROUPS_SYSTEM_PROMPT = `你是 Steam 游戏库整理助手。下面这批游戏按现有分组方案没有合适归属。请判断是否需要为它们补充 1–4 个新分组：
1. 只有确实代表一种成类主题、且现有分组都装不下时才新建；如果这些游戏可以合理并入现有组，或数量太少不值得单独建组，请返回空数组。
2. 新组名沿用【现有分组命名规律】的语言、大小写、词数与连接符风格（规则明确指定组名的除外）；不用「其他 / 杂项 / 未分类 / 新分组 / Group 1」这类占位名，不与现有组名重名。
3. 只输出 JSON，不要 Markdown 或解释文字。
输出格式：
{"groups":[{"name":"组名","description":"一句话：这个组收什么（不超过 80 字）"}]}`;

function gameLine(g, db, { withDesc = false } = {}) {
  const m = db.metaCache && db.metaCache[String(g.appid)];
  const parts = [`appid=${g.appid}`, `名称=${g.name}`];
  if (g.family) parts.push('家庭共享库');
  if (m && !m.failed) {
    if (Array.isArray(m.genres) && m.genres.length) parts.push(`类型=${m.genres.join('/')}`);
    if (Array.isArray(m.tags) && m.tags.length) parts.push(`标签=${m.tags.slice(0, 8).join('/')}`);
    if (withDesc && m.desc) parts.push(`简介=${String(m.desc).replace(/\s+/g, ' ').slice(0, 90)}`);
  }
  parts.push(`时长=${((Number(g.playtime) || 0) / 60).toFixed(1)}h`);
  return '- ' + parts.join(' | ');
}

/** 设计阶段用户提示词：规则 + 命名规律 + 库存概览 + 代表游戏 + 游戏名单 */
export function buildRegroupDesignPrompt({ db, config, rules, library, namingNames }) {
  const stats = collectMetaStats(db, library);
  const ignoredCount = Object.keys(db.ignoredGames || {}).length;
  const familyCount = library.filter((g) => g.family).length;
  const lines = [];
  lines.push('【用户的分组规则】', String(rules || '').trim() || '（未填写）', '');
  lines.push(describeNamingConvention(namingNames), '');
  lines.push('【库存概览】');
  lines.push(
    `- 共 ${library.length} 款游戏（其中家庭共享库 ${familyCount} 款；另有 ${ignoredCount} 款已忽略游戏不参与分组）。`,
  );
  lines.push(
    `- 已有商店资料 ${stats.withMeta} 款${stats.missing ? `，缺少资料 ${stats.missing} 款（名字可判断）` : ''}。`,
  );
  if (stats.genres.length) {
    lines.push('- 类型统计：' + stats.genres.map(([k, n]) => `${k} ${n}`).join('、'));
  }
  if (stats.tags.length) {
    lines.push('- 标签统计：' + stats.tags.map(([k, n]) => `${k} ${n}`).join('、'));
  }

  const byPlaytime = [...library].sort(
    (a, b) => b.playtime - a.playtime || a.name.localeCompare(b.name, 'zh') || a.appid - b.appid,
  );
  const detailN = Math.min(160, byPlaytime.length);
  lines.push('', `【代表游戏】（按时长取前 ${detailN} 款，共 ${library.length} 款）`);
  for (const g of byPlaytime.slice(0, detailN)) lines.push(gameLine(g, db));

  const names = library.map((g) => g.name);
  const showN = Math.min(800, names.length);
  lines.push('', `【全部游戏名称】（共 ${names.length} 款${showN < names.length ? `，先列前 ${showN} 款` : ''}）`);
  lines.push(names.slice(0, showN).join('、') + (showN < names.length ? ' …' : ''));

  if (config && config.llm && String(config.llm.extraRules || '').trim()) {
    lines.push('', '【补充偏好】', String(config.llm.extraRules).trim());
  }
  lines.push('', '请按系统要求设计分组方案，只输出 JSON。');
  return lines.join('\n');
}

export function buildRegroupAssignPrompt({ groups, rules, games, db, allowBlank = true, note = '' }) {
  const lines = ['【分组方案】（每款游戏必须从这些组里选一个，组名照抄）'];
  for (const g of groups) {
    lines.push(`- ${g.name}${g.description ? `：${g.description}` : ''}`);
  }
  lines.push('', '【用户的分组规则】', String(rules || '').trim() || '（未填写）', '');
  lines.push('【待归类游戏】');
  for (const g of games) lines.push(gameLine(g, db, { withDesc: true }));
  if (!allowBlank) {
    lines.push('', '注意：这次不允许留空——必须为每款游戏选择一个最接近的组名，不要输出 ""。');
  }
  if (note) lines.push('', '【补充要求】', note);
  lines.push('', '请输出 JSON（只包含 assignments 数组）。');
  return lines.join('\n');
}

export function buildRegroupExtraGroupsPrompt({ existingGroups, leftovers, rules, db, namingNames, note = '' }) {
  const lines = ['【现有分组方案】（新组名不能与这些重名）'];
  for (const g of existingGroups) lines.push(`- ${g.name}${g.description ? `：${g.description}` : ''}`);
  lines.push('', '【没有合适归组的游戏】');
  for (const g of leftovers) lines.push(gameLine(g, db, { withDesc: true }));
  lines.push('', '【用户的分组规则】', String(rules || '').trim() || '（未填写）', '');
  lines.push(describeNamingConvention(namingNames), '');
  if (note) lines.push('【补充要求】', note, '');
  lines.push('请判断是否需要补充新分组，按系统要求只输出 JSON。');
  return lines.join('\n');
}

/* ---------------- 解析与校验 ---------------- */

export function parseDesignPayload(text) {
  const data = parseJsonLoose(text);
  const arr = Array.isArray(data)
    ? data
    : data && (data.groups || data.collections || data.categories || data.results || data.items);
  if (!Array.isArray(arr)) throw new Error('大模型输出的 JSON 里没有 groups 数组');
  const out = [];
  const seen = new Set();
  for (const raw of arr) {
    if (!raw || typeof raw !== 'object') continue;
    const name = cleanGroupName(raw.name ?? raw.group ?? raw.title ?? raw.collection);
    if (!name) continue;
    const key = name.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    const description = cleanText(raw.description ?? raw.desc ?? raw.summary ?? raw.rule ?? '', 180);
    out.push({ name, description });
  }
  return { groups: out };
}

/** 校验整套方案：组数、命名规律（规则里明确给出的组名不受命名规律约束） */
export function validateDesign({ groups, namingNames = [], rules = '', preserveNames = [], minGroups = 2, maxGroups = MAX_GROUPS } = {}) {
  const issues = [];
  const style = analyzeNamingStyle(namingNames);
  const preserve = new Set((preserveNames || []).map((n) => String(n).trim()).filter(Boolean));
  if (!groups || groups.length === 0) {
    if (minGroups > 0) issues.push('没有给出任何分组');
    return issues;
  }
  if (groups.length < minGroups) issues.push(`分组太少（只有 ${groups.length} 组，至少需要 ${minGroups} 组）`);
  if (groups.length > maxGroups) issues.push(`分组太多（${groups.length} 组，最多 ${maxGroups} 组）`);
  for (const g of groups) {
    if (preserve.has(g.name)) {
      issues.push(`组名「${g.name}」与忽略名单里的分组重名，请换一个名字`);
      continue;
    }
    const explicit = String(rules || '').includes(g.name);
    if (!explicit) {
      const issue = namingIssue(g.name, style);
      if (issue) issues.push(issue);
    }
  }
  return issues;
}

/**
 * 现有分组带编号约定（如「05 | Action Adventure」）时，为新方案统一编号：
 * 从 startAt 起连续编号，规则里明确点名的组名保持原样。
 */
function numberDesignGroups(groups, namingNames, rules, startAt = 1) {
  const st = analyzeNamingStyle(namingNames);
  if (!st.series) return groups;
  let serial = startAt;
  return groups.map((g) => {
    if (String(rules || '').includes(g.name)) return g;
    const core = stripSeriesPrefix(g.name);
    if (!core) return g;
    const name = `${formatSeriesPrefix(st.series, serial)}${core}`.slice(0, 60);
    serial += 1;
    return { ...g, name };
  });
}

function nextSeriesSerial(groups) {
  let max = 0;
  for (const g of groups || []) {
    const sp = parseSeriesPrefix(g.name);
    if (sp) max = Math.max(max, sp.num);
  }
  return max + 1;
}

/** 解析分配结果；未知组名按“未归类”处理，并单列以便重问 */
export function parseAssignmentsPayload(text, { appids = [], groupNames = [] } = {}) {
  const data = parseJsonLoose(text);
  const arr = Array.isArray(data)
    ? data
    : data && (data.assignments || data.results || data.items || data.games || data.suggestions);
  if (!Array.isArray(arr)) throw new Error('大模型输出的 JSON 里没有 assignments 数组');
  const allowedIds = new Set((appids || []).map((n) => Number(n)));
  const allowedList = (groupNames || []).map(String);
  const allowedGroups = new Set(allowedList);
  const assignments = new Map();
  const invalidGroups = [];
  for (const raw of arr) {
    if (!raw || typeof raw !== 'object') continue;
    const id = Number(raw.appid ?? raw.appId ?? raw.id);
    if (!Number.isFinite(id) || !allowedIds.has(id) || assignments.has(id)) continue;
    let group = cleanText(raw.group ?? raw.collection ?? raw.category ?? '', 60);
    const reason = cleanText(raw.reason ?? raw.why ?? '', 120);
    if (group && !allowedGroups.has(group)) {
      // 模型漏写编号前缀或大小写不一致时，按核心词对应回方案里的组名
      const canon = resolveExistingGroupName(group, allowedList);
      if (canon) group = canon;
      else {
        invalidGroups.push({ appid: id, group });
        group = '';
      }
    }
    assignments.set(id, { appid: id, group, reason });
  }
  const missing = [...allowedIds].filter((id) => !assignments.has(id));
  return { assignments, missing, invalidGroups };
}

/* ---------------- 大模型两阶段生成 ---------------- */

function chunk(arr, size) {
  const out = [];
  for (let i = 0; i < arr.length; i += size) out.push(arr.slice(i, i + size));
  return out;
}

/**
 * 生成完整方案（纯数据层，方便注入假 callChat 测试）。
 * liveState: readManagedCollections 的结果（含 managed / baseSig）；不传则现读。
 * onProgress(frac 0..1, message)
 */
export async function generateRegroupPlanData({
  config,
  db,
  rules,
  liveState = null,
  callChatFn = callChat,
  onProgress = () => {},
  signal = null,
} = {}) {
  const checkAbort = () => {
    if (signal && signal.aborted) {
      const e = new Error('任务已取消');
      e.code = 'CANCELLED';
      throw e;
    }
  };
  checkAbort();
  const library = libraryForRegroup(db);
  if (!library.length) {
    throw new UserError('库存里没有可分组的游戏。请先扫描一次，并确认 Steam 连接正常。', 'EMPTY_LIBRARY');
  }
  const preserveNames = (config && config.ignoreCollections) || [];
  if (!liveState) {
    liveState = readManagedCollections({
      steamId64: config && config.steamId64,
      accountId: config && config.accountId,
      preserveNames,
    });
  }
  const managed = liveState.managed || [];
  const oldNames = [...new Set(managed.map((c) => c.name))];
  const dbGroupNames = (db.groups || [])
    .filter((g) => g && g.name && !preserveNames.includes(g.name))
    .map((g) => g.name);
  const namingNames = [...new Set([...dbGroupNames, ...oldNames])];
  const warnings = [];
  const llm = (config && config.llm) || {};
  const designOpts = { db, config, rules, library, namingNames };
  const basePrompt = buildRegroupDesignPrompt(designOpts);

  // 1) 设计分组
  onProgress(0.04, '正在让大模型设计分组方案…');
  let groups = null;
  let note = '';
  let lastErr = null;
  const minGroups = library.length >= 8 ? 2 : 1;
  for (let attempt = 0; attempt < 2 && !groups; attempt++) {
    checkAbort();
    let content;
    try {
      content = await callChatFn(llm, {
        system: REGROUP_DESIGN_SYSTEM_PROMPT,
        user: basePrompt + (note ? `\n\n【上一轮的问题，请修正】\n${note}` : ''),
        temperature: 0.3,
        signal,
      });
    } catch (e) {
      if (e && e.code === 'CANCELLED') throw e;
      lastErr = e;
      note = `上一次请求失败：${e.message}`;
      continue;
    }
    let parsed;
    try {
      parsed = parseDesignPayload(content);
    } catch (e) {
      lastErr = e;
      note = `上一次输出无法解析：${e.message}。请只输出符合格式的 JSON。`;
      continue;
    }
    const issues = validateDesign({
      groups: parsed.groups,
      namingNames,
      rules,
      preserveNames,
      minGroups,
      maxGroups: MAX_GROUPS,
    });
    if (!issues.length) {
      groups = numberDesignGroups(parsed.groups, namingNames, rules);
      break;
    }
    lastErr = new Error(issues.join('；'));
    if (attempt === 1 && parsed.groups.length > 0) {
      // 重问后仍不完美：结构性错误（组数 / 与忽略分组重名）不采用，命名风格问题保留方案并提示
      const fatal = issues.filter(
        (x) => x.includes('忽略名单') || x.includes('分组太多') || x.includes('分组太少'),
      );
      if (fatal.length) break;
      groups = numberDesignGroups(parsed.groups, namingNames, rules);
      warnings.push(...issues.map((x) => `方案命名提醒：${x}`));
      break;
    }
    note = issues.join('；');
  }
  if (!groups || !groups.length) {
    throw new UserError(
      `大模型没有返回可用的分组方案${lastErr ? `：${lastErr.message}` : ''}。可以调整规则后重试。`,
      'NO_RESULT',
    );
  }

  // 2) 分批归类
  const assignments = new Map(); // appid -> { group, reason }
  const batchSize = Math.max(8, Math.min(40, Number(config.regroup && config.regroup.batchSize) || 24));

  async function assignGames(games, { allowBlank = true, phaseFrom = 0, phaseTo = 1, label = '' } = {}) {
    const batches = chunk(games, batchSize);
    for (let i = 0; i < batches.length; i++) {
      checkAbort();
      const batch = batches[i];
      if (label) {
        const frac = phaseFrom + (phaseTo - phaseFrom) * (batches.length ? i / batches.length : 0);
        onProgress(frac, `${label}（第 ${i + 1}/${batches.length} 批，${batch.length} 款）…`);
      }
      let pending = batch;
      let lastBatchErr = null;
      let askNote = '';
      for (let attempt = 0; attempt < 2 && pending.length; attempt++) {
        checkAbort();
        const names = groups.map((g) => g.name);
        let content;
        try {
          content = await callChatFn(llm, {
            system: REGROUP_ASSIGN_SYSTEM_PROMPT,
            user: buildRegroupAssignPrompt({
              groups,
              rules,
              games: pending,
              db,
              allowBlank,
              note: askNote,
            }),
            temperature: 0.2,
            signal,
          });
        } catch (e) {
          if (e && e.code === 'CANCELLED') throw e;
          lastBatchErr = e;
          askNote = `上一次请求失败（${e.message}），请重试本批游戏。`;
          continue;
        }
        let parsed;
        try {
          parsed = parseAssignmentsPayload(content, {
            appids: pending.map((g) => g.appid),
            groupNames: names,
          });
        } catch (e) {
          lastBatchErr = e;
          askNote = `上一次输出无法解析（${e.message}）。请只输出 {"assignments":[...]}。`;
          continue;
        }
        for (const [id, a] of parsed.assignments) {
          assignments.set(id, { group: a.group, reason: a.reason });
        }
        const bad = new Set([
          ...parsed.missing,
          ...parsed.invalidGroups.map((x) => x.appid),
        ]);
        if (!allowBlank) {
          for (const [id, a] of parsed.assignments) if (!a.group) bad.add(id);
        }
        pending = pending.filter((g) => bad.has(g.appid));
        if (pending.length) {
          askNote =
            `上一轮这些游戏没有给出有效的方案内组名：${pending.map((g) => `appid=${g.appid}（${g.name}）`).join('、')}。` +
            `请补上，group 必须照抄方案里的组名${allowBlank ? '；确实都不合适才写 ""' : '，不得留空'}。`;
        }
        lastBatchErr = null;
      }
      if (lastBatchErr && pending.length) {
        warnings.push(`${pending.length} 款游戏在归类时请求失败（${lastBatchErr.message}），已按未归类处理`);
      }
      // 仍未返回的保持未归类，交给后续补充分组 / 强制归类处理
    }
  }

  onProgress(0.28, `分组方案已设计（${groups.length} 组），开始逐批归类…`);
  await assignGames(library, { allowBlank: true, phaseFrom: 0.28, phaseTo: 0.82, label: '正在归类游戏' });

  // 3) 未归类游戏：先尝试补充新组，再强制就近归类
  let leftovers = library.filter((g) => !(assignments.get(g.appid) && assignments.get(g.appid).group));
  const extraGroupNames = [];
  if (leftovers.length) {
    onProgress(0.84, `${leftovers.length} 款游戏暂未归类，尝试补充新分组…`);
    let extra = [];
    let extraNote = '';
    for (let attempt = 0; attempt < 2; attempt++) {
      checkAbort();
      let content;
      try {
        content = await callChatFn(llm, {
          system: REGROUP_EXTRA_GROUPS_SYSTEM_PROMPT,
          user: buildRegroupExtraGroupsPrompt({
            existingGroups: groups,
            leftovers,
            rules,
            db,
            namingNames,
            note: extraNote,
          }),
          temperature: 0.3,
          signal,
        });
        const parsed = parseDesignPayload(content);
        const currentNames = groups.map((g) => g.name);
        const preserveSet = new Set((preserveNames || []).map((n) => String(n).trim()));
        const candidates = parsed.groups
          .filter((g) => !resolveExistingGroupName(g.name, currentNames) && !preserveSet.has(g.name))
          .slice(0, 4);
        const issues = validateDesign({
          groups: candidates,
          namingNames,
          rules,
          preserveNames,
          minGroups: 0,
          maxGroups: 4,
        });
        if (issues.length && attempt === 0) {
          extraNote = `上一轮补充的分组有问题：${issues.join('；')}。请修正后重新输出。`;
          continue;
        }
        if (issues.length) warnings.push(...issues.map((x) => `补充分组提醒：${x}`));
        extra = numberDesignGroups(candidates, namingNames, rules, nextSeriesSerial(groups));
        break;
      } catch (e) {
        if (e && e.code === 'CANCELLED') throw e;
        extraNote = `上一次输出无法解析（${e.message}），请只输出符合格式的 JSON。`;
      }
    }
    if (extra.length) {
      groups = [...groups, ...extra];
      extraGroupNames.push(...extra.map((g) => g.name));
      await assignGames(leftovers, {
        allowBlank: true,
        phaseFrom: 0.86,
        phaseTo: 0.91,
        label: '正在把未归类游戏分到补充分组',
      });
      leftovers = leftovers.filter(
        (g) => !(assignments.get(g.appid) && assignments.get(g.appid).group),
      );
    }
    if (leftovers.length) {
      onProgress(0.92, `让模型为剩余 ${leftovers.length} 款游戏选择最接近的分组…`);
      await assignGames(leftovers, {
        allowBlank: false,
        phaseFrom: 0.92,
        phaseTo: 0.96,
        label: '正在为剩余游戏选择最接近的分组',
      });
      const still = leftovers.filter(
        (g) => !(assignments.get(g.appid) && assignments.get(g.appid).group),
      );
      for (const g of still) {
        assignments.set(g.appid, {
          group: groups[0].name,
          reason: '模型未能判断归属，暂归入方案第一组，请核对',
        });
      }
      if (still.length) {
        warnings.push(`${still.length} 款游戏无法判断归属，已暂归入「${groups[0].name}」，请核对`);
      }
    }
  }

  // 4) 汇总方案
  onProgress(0.97, '汇总分组方案…');
  const byGroup = new Map(groups.map((g) => [g.name, []]));
  const groupNamesSet = new Set(groups.map((g) => g.name));
  for (const game of library) {
    const a = assignments.get(game.appid) || { group: '', reason: '' };
    const gname = groupNamesSet.has(a.group) ? a.group : groups[0].name;
    byGroup.get(gname).push({
      appid: game.appid,
      name: game.name,
      playtime: game.playtime,
      family: !!game.family,
      reason: a.reason || '',
    });
  }
  const finalGroups = groups
    .map((g) => ({
      name: g.name,
      description: g.description || '',
      members: (byGroup.get(g.name) || []).sort(
        (a, b) => a.name.localeCompare(b.name, 'zh') || a.appid - b.appid,
      ),
    }))
    .filter((g) => g.members.length > 0)
    .sort((a, b) => a.name.localeCompare(b.name, 'zh'));
  for (const g of finalGroups) g.count = g.members.length;

  const totalAssigned = finalGroups.reduce((n, g) => n + g.count, 0);
  if (totalAssigned !== library.length) {
    throw new UserError(`方案汇总后游戏数不一致（${totalAssigned}/${library.length}），请重新生成。`, 'INTERNAL');
  }

  const oldSet = new Set(oldNames);
  const newSet = new Set(finalGroups.map((g) => g.name));
  const createdGroups = finalGroups.map((g) => g.name).filter((n) => !oldSet.has(n));
  const reusedGroups = finalGroups.map((g) => g.name).filter((n) => oldSet.has(n));
  const deletedGroups = oldNames.filter((n) => !newSet.has(n));
  const metaStats = collectMetaStats(db, library);
  if (metaStats.missing > 0) {
    warnings.push(`有 ${metaStats.missing} 款游戏缺少商店资料，本次主要按游戏名称判断，结果可能有偏差。`);
  }

  const plan = {
    id: crypto.randomUUID().slice(0, 8),
    createdAt: nowIso(),
    rules,
    engine: 'llm',
    model: llm.model || '',
    baseSig: liveState.baseSig || collectionsSignature(managed),
    librarySig: librarySignature(db),
    oldGroupNames: oldNames,
    groups: finalGroups,
    stats: {
      totalGames: library.length,
      groupCount: finalGroups.length,
      createdGroups,
      reusedGroups,
      deletedGroups,
      extraGroups: extraGroupNames,
      metaMissing: metaStats.missing,
      familyCount: library.filter((g) => g.family).length,
    },
    warnings,
  };
  onProgress(1, '分组方案已生成');
  return plan;
}

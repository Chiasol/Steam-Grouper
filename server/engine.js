import { DEFAULT_SYSTEM_PROMPT, DEFAULT_USER_TEMPLATE } from './prompts.js';
import {
  GENERIC_TAGS,
  analyzeNamingStyle,
  describeNamingConvention,
  pickNewGroupName,
  resolveExistingGroupName,
} from './naming.js';

export function buildGroupsText(groups) {
  if (!groups || groups.length === 0) {
    return '（暂无分组。请按游戏特点自行提出 3–6 个分组，所有建议都标 new_group=true）';
  }
  return groups
    .map((g) => {
      const ex = (g.examples || []).map((e) => e.name).join('、') || '暂无';
      return `- ${g.name}（共 ${g.total} 款；示例：${ex}）`;
    })
    .join('\n');
}

export function buildGamesText(games) {
  return games
    .map((c) => {
      const parts = [`appid=${c.appid}`, `名称=${c.name}`, `时长=${(c.playtime / 60).toFixed(1)}h`];
      if (c.mode === 'grouped') parts.push(`当前分组=${(c.currentGroups || []).join('/') || '未知'}`);
      if (c.genres && c.genres.length) parts.push(`类型=${c.genres.join('/')}`);
      if (c.tags && c.tags.length) parts.push(`标签=${c.tags.join('/')}`);
      if (c.desc) parts.push(`简介=${c.desc}`);
      return '- ' + parts.join(' | ');
    })
    .join('\n');
}

/** 底层 OpenAI 兼容 /chat/completions 调用，返回助手回复的纯文本 */
export async function callChat(llm, { system, user, temperature, timeoutMs, signal } = {}) {
  const base = String((llm && llm.baseUrl) || '').trim().replace(/\/+$/, '');
  if (!base) throw new Error('未填写大模型接口地址（Base URL）');
  if (!llm || !llm.model) throw new Error('未填写模型名称');

  const headers = { 'Content-Type': 'application/json' };
  if (llm.apiKey) headers.Authorization = `Bearer ${String(llm.apiKey).trim()}`;

  const messages = [];
  if (system) messages.push({ role: 'system', content: String(system) });
  messages.push({ role: 'user', content: String(user || '') });

  const temp = Number.isFinite(Number(temperature)) ? Number(temperature) : Number(llm.temperature);
  const body = {
    model: llm.model,
    temperature: Number.isFinite(temp) ? temp : 0.2,
    stream: false,
    messages,
  };

  const timeout = AbortSignal.timeout(Number(timeoutMs) || Number(llm.timeoutMs) || 120000);
  let combined = timeout;
  if (signal) {
    if (typeof AbortSignal.any === 'function') combined = AbortSignal.any([signal, timeout]);
    else combined = signal;
  }
  let res;
  try {
    res = await fetch(`${base}/chat/completions`, {
      method: 'POST',
      headers,
      body: JSON.stringify(body),
      signal: combined,
    });
  } catch (e) {
    if (signal && signal.aborted) {
      const err = new Error('任务已取消');
      err.code = 'CANCELLED';
      throw err;
    }
    throw e;
  }
  const text = await res.text();
  if (!res.ok) {
    throw new Error(`大模型接口返回 ${res.status}：${text.slice(0, 300)}`);
  }
  let json;
  try {
    json = JSON.parse(text);
  } catch {
    throw new Error('大模型接口返回的不是 JSON，请检查 Base URL 是否填对（应形如 https://…/v1）');
  }
  const content = json && json.choices && json.choices[0] && json.choices[0].message && json.choices[0].message.content;
  if (typeof content !== 'string' || !content.trim()) {
    throw new Error('大模型没有返回内容，请检查模型名称与账户余额');
  }
  return content;
}

/** 调用分类建议的大模型接口（使用用户可自定义的提示词） */
export async function callLLM(llm, { groups, games, note, signal }) {
  const system = (llm.systemPrompt || '').trim() || DEFAULT_SYSTEM_PROMPT;
  const template = (llm.userPromptTemplate || '').trim() || DEFAULT_USER_TEMPLATE;

  let userContent = template
    .replaceAll('{{groups}}', buildGroupsText(groups))
    .replaceAll('{{games}}', buildGamesText(games));
  // 每次调用都按当前现有分组名归纳命名规律，写进提示词（不论用户提示词模板怎么改都会带上）
  const namingBlock = describeNamingConvention((groups || []).map((g) => g && g.name));
  if (namingBlock) userContent += `\n\n${namingBlock}`;
  if (llm.extraRules && String(llm.extraRules).trim()) {
    userContent += `\n\n【用户额外要求】\n${String(llm.extraRules).trim()}`;
  }
  if (note && String(note).trim()) {
    userContent += `\n\n【补充要求】\n${String(note).trim()}`;
  }
  return callChat(llm, { system, user: userContent, signal });
}

/** 从带代码块或前后废话的回复里抠出 JSON 并解析 */
export function parseJsonLoose(text) {
  if (typeof text !== 'string' || !text.trim()) throw new Error('大模型返回为空');
  const t = text.trim().replace(/^```(?:json|JSON)?\s*/, '').replace(/```\s*$/, '').trim();

  const objStart = t.indexOf('{');
  const arrStart = t.indexOf('[');
  let candidate = t;
  if (objStart >= 0 && (arrStart < 0 || objStart < arrStart)) {
    const end = t.lastIndexOf('}');
    if (end > objStart) candidate = t.slice(objStart, end + 1);
  } else if (arrStart >= 0) {
    const end = t.lastIndexOf(']');
    if (end > arrStart) candidate = t.slice(arrStart, end + 1);
  }

  try {
    return JSON.parse(candidate);
  } catch {
    throw new Error('大模型输出无法解析为 JSON');
  }
}

/** 解析大模型输出为 Map<appid, suggestion>；容忍 ```json 代码块与前后废话 */
export function parseSuggestionPayload(text, { appids, groupNames }) {
  const data = parseJsonLoose(text);
  const list = Array.isArray(data)
    ? data
    : data && (data.suggestions || data.results || data.items || data.data || data.games);
  if (!Array.isArray(list)) throw new Error('大模型输出的 JSON 里没有 suggestions 数组');

  const allowed = new Set(appids.map(Number));
  const groupList = [...new Set((groupNames || []).map(String).filter(Boolean))];
  const existingNames = new Set(groupList);
  const confSet = new Set(['high', 'medium', 'low']);
  const out = new Map();
  for (const raw of list) {
    if (!raw || typeof raw !== 'object') continue;
    const appid = Number(raw.appid ?? raw.appId ?? raw.id);
    if (!allowed.has(appid) || out.has(appid)) continue;
    const rawGroup = String(raw.group ?? raw.collection ?? raw.category ?? '').trim().slice(0, 60);
    if (!rawGroup) continue;
    // 现有分组匹配忽略编号前缀 / 大小写（如模型写「Strategy & Sim」而现有是「09 | Strategy & Sim」），
    // 命中就归入现有分组；否则按实际是否在现有分组里判断是否新分组，不轻信 new_group 标记。
    const canonical = resolveExistingGroupName(rawGroup, groupList);
    const group = canonical || rawGroup.slice(0, 40);
    const isNewGroup = existingNames.size === 0 ? true : !canonical;
    let confidence = String(raw.confidence || '').toLowerCase();
    if (!confSet.has(confidence)) confidence = 'medium';
    const reason = String(raw.reason || raw.why || '')
      .replace(/\s+/g, ' ')
      .trim()
      .slice(0, 160);
    out.set(appid, { appid, group, isNewGroup, confidence, reason });
  }
  return out;
}

/**
 * 「懒得判断」的保留：以「没有更贴合 / 都不合适」之类理由把已分组游戏留在当前组。
 * 规范要求这种时候必须给出最接近的现有分组或新分组，所以这类结果要复核。
 */
export const LAZY_KEEP_RE = /(没有|无|没)(任何|什么|更|太|特别|完全)*?(贴合|贴切|合适|适合|匹配|契合|搭(?:配)?|相近|相似|对应)|(都|均|全)(不太?|不够|并不|不)?(贴合|贴切|合适|适合|匹配|契合|搭(?:配)?|相近|相似)|不(太|够)?(贴合|贴切|合适|适合|匹配|契合|搭(?:配)?)/;

export function isLazyKeep(suggestion, currentGroups) {
  if (!suggestion || !suggestion.group) return false;
  const cur = Array.isArray(currentGroups) ? currentGroups.map(String) : [];
  if (!cur.length || !cur.includes(String(suggestion.group))) return false;
  return LAZY_KEEP_RE.test(String(suggestion.reason || ''));
}

// ---------------- 无大模型时的规则引擎 ----------------

function gameTokens(meta) {
  const m = new Map();
  for (const g of (meta && meta.genres) || []) m.set('g:' + String(g).toLowerCase(), 2);
  ((meta && meta.tags) || []).slice(0, 10).forEach((t) => {
    const k = 't:' + String(t).toLowerCase();
    if (!m.has(k)) m.set(k, 1);
  });
  return m;
}

/** 候选游戏与一组样本游戏的余弦相似度（标签权重 1，类型权重 2） */
export function scoreAgainstGroup(candMeta, memberMetas) {
  const cv = gameTokens(candMeta);
  if (cv.size === 0) return { score: 0 };
  const gv = new Map();
  let n = 0;
  for (const m of memberMetas) {
    const t = gameTokens(m);
    if (t.size === 0) continue;
    n++;
    for (const [k, w] of t) gv.set(k, (gv.get(k) || 0) + w);
  }
  if (n === 0) return { score: 0 };
  for (const [k, v] of gv) gv.set(k, v / n);

  let dot = 0;
  let cn = 0;
  let gn = 0;
  for (const [k, w] of cv) {
    cn += w * w;
    const gw = gv.get(k) || 0;
    if (gw > 0) dot += w * gw;
  }
  for (const v of gv.values()) gn += v * v;
  const score = dot / ((Math.sqrt(cn) * Math.sqrt(gn)) || 1);
  return { score };
}

/**
 * candidates: [{appid, name, genres, tags, desc, ...}]
 * groups: [{ name, members: [appid...] }]
 * metas: Map<appid, meta>
 */
export function rulesSuggest({ candidates, groups, metas, minScore = 0.1 }) {
  const results = new Map();
  const existingNames = groups.map((g) => g.name);
  const namingStyle = analyzeNamingStyle(existingNames);

  for (const c of candidates) {
    const cm = metas.get(c.appid) || null;
    const cv = gameTokens(cm);
    if (cv.size === 0) {
      results.set(c.appid, {
        appid: c.appid,
        group: '',
        isNewGroup: false,
        confidence: 'low',
        reason: '缺少商店标签资料，无法用规则判断，请手动选择分组',
        engine: 'rules',
      });
      continue;
    }

    let best = null;
    for (const g of groups) {
      // 候选本身若已在该组里，不能拿自己当「相似样本」，否则任何游戏都会和当前组最像
      const memberMetas = (g.members || [])
        .filter((id) => Number(id) !== Number(c.appid))
        .map((id) => metas.get(id))
        .filter(Boolean);
      if (memberMetas.length < 2) continue; // 样本太少，相似度不可靠
      const { score } = scoreAgainstGroup(cm, memberMetas);
      if (!best || score > best.score) best = { group: g.name, score };
    }

    if (best && best.score >= minScore) {
      results.set(c.appid, {
        appid: c.appid,
        group: best.group,
        isNewGroup: false,
        confidence: best.score >= 0.3 ? 'medium' : 'low',
        reason: `标签/类型与「${best.group}」组重合度约 ${Math.round(best.score * 100)}%`,
        engine: 'rules',
      });
      continue;
    }

    const distinctTags = (cm.tags || []).filter((t) => !GENERIC_TAGS.has(String(t).toLowerCase()));
    // 新组名沿用现有分组的命名规律（英文分组名就起英文名，中文分组名就起中文名），并避开已有组名
    const name = pickNewGroupName({
      genres: cm.genres || [],
      tags: cm.tags || [],
      existingNames,
      style: namingStyle,
    });
    if (!name) {
      results.set(c.appid, {
        appid: c.appid,
        group: '',
        isNewGroup: false,
        confidence: 'low',
        reason: '现有分组都不接近，且资料不足，请手动选择分组',
        engine: 'rules',
      });
      continue;
    }
    const basis = distinctTags.slice(0, 3).join('、') || (cm.genres || []).join('、') || '商店标签';
    results.set(c.appid, {
      appid: c.appid,
      group: name,
      isNewGroup: true,
      confidence: 'low',
      reason: `没有足够相似的现有分组；依据标签/类型「${basis}」建议新分组`,
      engine: 'rules',
    });
  }
  return results;
}

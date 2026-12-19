import { callLLM, parseSuggestionPayload, rulesSuggest, isLazyKeep } from './engine.js';
import { analyzeNamingStyle, createGroupNameAllocator, namingIssue } from './naming.js';

export const CORRECTION_NOTE = `上一轮把下列游戏以「与现有分组都不贴合 / 没有更合适」之类的理由留在了它们的当前分组，这不符合要求。请重新判断这些游戏：
- 当前分组只是现状，不是默认答案；只有它确实贴合该游戏的核心玩法与题材时才保留。
- 若不贴合：从现有分组中选最接近的一个（group 填该组名，new_group=false，confidence 用 medium 或 low，理由说明贴近在哪）；或提出一个贴切的新分组（group 填新组名，new_group=true）。
- 不得再以「没有更贴合 / 都不合适」之类的理由把 group 写成当前分组。
- 新建分组时，组名必须沿用【现有分组命名规律】（同样的语言、大小写、词数与连接符习惯），不要另创风格。
只输出这些游戏的 JSON。`;

function chunk(arr, size) {
  const out = [];
  for (let i = 0; i < arr.length; i += size) out.push(arr.slice(i, i + size));
  return out;
}

/** 每组按时长取前 6 款作为样本（规则引擎与兜底判断用） */
function topMembers(groupViews, ownedMap) {
  return groupViews.map((g) => ({
    name: g.name,
    members: g.appids
      .map((id) => ownedMap.get(id) || { appid: Number(id), name: '', playtime: 0 })
      .sort((a, b) => b.playtime - a.playtime || String(a.name).localeCompare(String(b.name), 'zh'))
      .slice(0, 6)
      .map((x) => Number(x.appid)),
  }));
}

/**
 * 复核「因为都不贴合所以保留当前分组」的结果：
 * 1) 带上修正说明让模型只重答这几款；
 * 2) 模型仍不改口时，用标签/类型规则找最接近的现有分组，或按主要类型提议新分组；
 * 3) 连规则也无法判断时，保留原分组但降为低把握并提示手动确认。
 */
function throwIfAborted(signal) {
  if (signal && signal.aborted) {
    const e = new Error('任务已取消');
    e.code = 'CANCELLED';
    throw e;
  }
}

async function repairLazyKeeps({ config, db, batch, parsed, groupsForPrompt, groupViews, ownedMap, signal }) {
  const byId = new Map(batch.map((c) => [c.appid, c]));
  const violators = [];
  for (const [appid, r] of parsed) {
    const c = byId.get(appid);
    if (c && c.mode === 'grouped' && isLazyKeep(r, c.currentGroups)) violators.push(c);
  }
  if (!violators.length) return;

  let corrected = null;
  try {
    throwIfAborted(signal);
    const content = await callLLM(config.llm, { groups: groupsForPrompt, games: violators, note: CORRECTION_NOTE, signal });
    corrected = parseSuggestionPayload(content, {
      appids: violators.map((c) => c.appid),
      groupNames: groupViews.map((g) => g.name),
    });
  } catch (e) {
    if (e && e.code === 'CANCELLED') throw e;
  }

  const still = [];
  for (const c of violators) {
    const r = corrected && corrected.get(c.appid);
    if (r && !isLazyKeep(r, c.currentGroups)) parsed.set(c.appid, { ...r, engine: 'llm' });
    else still.push(c);
  }
  if (!still.length) return;

  const minScore = Number(config.rules && config.rules.minScore) || 0.1;
  const groupsArg = topMembers(groupViews, ownedMap);
  const metas = new Map();
  for (const c of still) {
    if (c.genres?.length || c.tags?.length) metas.set(c.appid, { genres: c.genres || [], tags: c.tags || [] });
  }
  for (const g of groupsArg) {
    for (const id of g.members) {
      if (metas.has(id)) continue;
      const m = db.metaCache && db.metaCache[String(id)];
      if (m && !m.failed) metas.set(id, m);
    }
  }
  const res = rulesSuggest({ candidates: still, groups: groupsArg, metas, minScore });
  for (const c of still) {
    const cur = (c.currentGroups || [])[0] || '';
    const old = parsed.get(c.appid) || { appid: c.appid, group: cur, isNewGroup: false, confidence: 'low', reason: '' };
    const rr = res.get(c.appid);
    if (rr && rr.group && !(c.currentGroups || []).includes(rr.group)) {
      parsed.set(c.appid, {
        appid: c.appid,
        group: rr.group,
        isNewGroup: !!rr.isNewGroup,
        confidence: 'low',
        reason: `当前分组「${cur}」未必贴合；${rr.reason}`.slice(0, 160),
        engine: 'llm',
      });
    } else {
      const tail = rr && rr.group ? rr.reason : '暂时没有足够资料判断更合适的分组，请手动确认或新建分组';
      parsed.set(c.appid, {
        ...old,
        confidence: 'low',
        reason: `当前分组「${cur}」未必贴合；${tail}`.slice(0, 160),
        engine: 'llm',
      });
    }
  }
}

/**
 * 校验「建议新分组」的组名是否沿用现有分组的命名规律（语言、大小写、词数、连接符）。
 * 不合规的单独带违规说明重问一次；重问仍不合规或失败时保留原名，避免丢失建议。
 */
export async function repairNewGroupNames({ config, batch, parsed, groupsForPrompt, groupViews, signal }) {
  const style = analyzeNamingStyle(groupViews.map((g) => g.name));
  const bad = [];
  for (const [appid, r] of parsed) {
    if (!r || !r.isNewGroup) continue;
    const issue = namingIssue(r.group, style);
    if (issue) bad.push({ appid, name: r.group, issue });
  }
  if (!bad.length) return;

  const badSet = new Set(bad.map((b) => b.appid));
  const games = batch.filter((c) => badSet.has(c.appid));
  const note =
    '上一轮这些游戏的「新分组」组名不符合【现有分组命名规律】，请只为这些游戏重新给出建议：\n' +
    bad.map((b) => `- appid=${b.appid}：你给的新组名「${b.name}」不合规——${b.issue}`).join('\n') +
    '\n新组名必须与现有分组同一语言、同一大小写与连接符习惯，只写简短主题词且不与现有分组重名；' +
    '如果现有分组里本来就有贴切的，也可以改为现有分组（new_group=false）。只输出这些游戏的 JSON。';

  let corrected = null;
  try {
    throwIfAborted(signal);
    const content = await callLLM(config.llm, { groups: groupsForPrompt, games, note, signal });
    corrected = parseSuggestionPayload(content, {
      appids: games.map((c) => c.appid),
      groupNames: groupViews.map((g) => g.name),
    });
  } catch (e) {
    if (e && e.code === 'CANCELLED') throw e;
  }
  if (!corrected) return;

  for (const b of bad) {
    const old = parsed.get(b.appid);
    const r = corrected.get(b.appid);
    if (!old || !r) continue;
    if (r.isNewGroup && namingIssue(r.group, style)) continue; // 改名后仍不合规则不采用
    parsed.set(b.appid, { ...r, engine: 'llm' });
  }
}

/** 给大模型的「现有分组」摘要：每组取时长最高的几款当示例；excludeIds 为本批待判游戏，不能拿它们自己当示例 */
export function buildGroupsForPrompt(groupViews, ownedMap, excludeIds) {
  const exclude = excludeIds ? new Set([...excludeIds].map(Number)) : null;
  return groupViews.map((g) => {
    const examples = g.appids
      .filter((id) => !exclude || !exclude.has(Number(id)))
      .map((id) => ownedMap.get(id))
      .filter(Boolean)
      .sort((a, b) => b.playtime - a.playtime || a.name.localeCompare(b.name, 'zh'))
      .slice(0, 6)
      .map((x) => ({ name: x.name }));
    return { name: g.name, total: g.appids.length, examples };
  });
}

/** 规则引擎需要每组代表性游戏的标签，也排进资料补全队列 */
export function metaOrderFor(candidates, config, groupViews, ownedMap) {
  const order = [];
  const seen = new Set();
  const push = (id) => {
    const n = Number(id);
    if (!Number.isFinite(n) || seen.has(n)) return;
    seen.add(n);
    order.push(n);
  };
  for (const c of candidates) push(c.appid);
  if (config.engine !== 'llm') {
    for (const g of groupViews) {
      const members = g.appids
        .map((id) => ownedMap.get(id))
        .filter(Boolean)
        .sort((a, b) => b.playtime - a.playtime || a.name.localeCompare(b.name, 'zh'))
        .slice(0, 6);
      for (const m of members) push(m.appid);
    }
  }
  return order;
}

/**
 * 对 candidates 生成建议（元数据应已由 ensureMetas 补全到 db.metaCache）。
 * 返回 { results: Map<appid, suggestion>, errors: string[] }
 */
export async function generateSuggestions({ config, db, candidates, groupViews, ownedMap, onProgress, signal }) {
  const results = new Map();
  const errors = [];
  if (!candidates || candidates.length === 0) return { results, errors };
  throwIfAborted(signal);

  const metaOf = (id) => {
    const m = db.metaCache && db.metaCache[String(id)];
    if (!m || m.failed) return null;
    return m;
  };
  const enriched = candidates.map((c) => {
    const m = metaOf(c.appid) || {};
    return {
      ...c,
      genres: Array.isArray(m.genres) ? m.genres : [],
      tags: Array.isArray(m.tags) ? m.tags : [],
      desc: m.desc || '',
    };
  });

  if (config.engine === 'llm') {
    const batchSize = Math.max(5, Math.min(40, Number(config.scan.batchSize) || 20));
    const batches = chunk(enriched, batchSize);
    // 整轮扫描共用一个分配器：新分组名按现有编号/大小写规律补齐，同一主题跨批次也得到同一个组名
    const alloc = createGroupNameAllocator(groupViews.map((g) => g.name));
    for (let i = 0; i < batches.length; i++) {
      throwIfAborted(signal);
      const batch = batches[i];
      // 每批单独构建分组摘要：把本批待判游戏从「代表示例」里排除，避免模型看到“它已经是示例”而默认保留
      const groupsForPrompt = buildGroupsForPrompt(
        groupViews,
        ownedMap,
        batch.map((c) => c.appid),
      );
      onProgress?.(i, batches.length, batch.length);
      let parsed = null;
      let lastErr = null;
      for (let attempt = 0; attempt < 2 && !parsed; attempt++) {
        throwIfAborted(signal);
        try {
          const content = await callLLM(config.llm, { groups: groupsForPrompt, games: batch, signal });
          parsed = parseSuggestionPayload(content, {
            appids: batch.map((c) => c.appid),
            groupNames: groupViews.map((g) => g.name),
          });
        } catch (e) {
          if (e && e.code === 'CANCELLED') throw e;
          if (signal && signal.aborted) throw Object.assign(new Error('任务已取消'), { code: 'CANCELLED' });
          lastErr = e;
        }
      }
      if (!parsed) {
        errors.push(`第 ${i + 1}/${batches.length} 批生成失败：${lastErr ? lastErr.message : '未知错误'}`);
        continue;
      }
      await repairLazyKeeps({ config, db, batch, parsed, groupsForPrompt, groupViews, ownedMap, signal });
      await repairNewGroupNames({ config, batch, parsed, groupsForPrompt, groupViews, signal });
      for (const c of batch) {
        const r = parsed.get(c.appid);
        if (!r) continue;
        const n = alloc.normalize(r.group);
        results.set(c.appid, { ...r, group: n.group, isNewGroup: n.isNewGroup, engine: 'llm' });
      }
    }
  } else {
    const minScore = Number(config.rules && config.rules.minScore) || 0.1;
    const groupsArg = topMembers(groupViews, ownedMap);
    const metas = new Map();
    const need = new Set();
    for (const c of enriched) need.add(c.appid);
    for (const g of groupsArg) for (const id of g.members) need.add(id);
    for (const id of need) {
      const m = metaOf(id);
      if (m) metas.set(id, m);
    }
    const res = rulesSuggest({ candidates: enriched, groups: groupsArg, metas, minScore });
    const alloc = createGroupNameAllocator(groupViews.map((g) => g.name));
    for (const [appid, r] of res) {
      if (!r.group) {
        results.set(appid, r);
        continue;
      }
      const n = alloc.normalize(r.group);
      results.set(appid, { ...r, group: n.group, isNewGroup: n.isNewGroup });
    }
  }
  return { results, errors };
}

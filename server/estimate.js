/**
 * 大模型调用量与 token 粗估（纯函数，不发起任何请求）。
 * 只是给用户一个量级预期：实际次数受重试、返回失败、库存变化影响，实际 token 以服务商账单为准。
 */

const clampInt = (v, min, max, dflt) => {
  const n = Number(v);
  if (!Number.isFinite(n)) return dflt;
  return Math.min(max, Math.max(min, Math.round(n)));
};

const roundTokens = (n) => Math.max(0, Math.round((Number(n) || 0) / 100) * 100);

function llmReady(config) {
  if (!config || config.engine !== 'llm') return false;
  const l = config.llm || {};
  return !!(l.baseUrl && l.model);
}

function baseChars(config) {
  const l = (config && config.llm) || {};
  return (
    String(l.systemPrompt || '').length +
    String(l.userPromptTemplate || '').length +
    String(l.extraRules || '').length
  );
}

export function estimateScan({ config, pendingNew = [], pendingGrouped = [], suggestions = {}, force = false } = {}) {
  if (!llmReady(config)) {
    return {
      engine: config && config.engine === 'rules' ? 'rules' : 'llm',
      calls: 0,
      tokens: 0,
      games: 0,
      batchSize: 0,
      note: '标签规则引擎不调用大模型，不会产生模型费用。',
    };
  }
  const batchSize = clampInt(config.scan && config.scan.batchSize, 5, 40, 20);
  const pending = [...pendingNew, ...pendingGrouped];
  // 已有可用建议的会在扫描时复用，不重新调用；强制重新生成则全部重算
  const need = force
    ? pending
    : pending.filter((c) => {
        const s = suggestions && suggestions[String(c.appid)];
        return !(s && s.group);
      });
  const games = need.length;
  const calls = Math.ceil(games / batchSize);
  const inputChars = calls * (baseChars(config) + 400) + games * 170;
  const tokens = Math.round((inputChars * 0.62 + games * 100) / 50) * 50;
  return {
    engine: 'llm',
    calls,
    tokens: tokens > 0 ? roundTokens(tokens) : 0,
    games,
    batchSize,
    note: force
      ? `全部重新生成：约 ${games} 款待处理游戏，分 ${Math.max(calls, 0)} 批请求；若扫到新游戏还会增加，重试另计。`
      : `下次扫描按当前待处理中 ${games} 款还没有建议的游戏估算；若扫到新游戏或资料变化会相应增加，重试另计。`,
  };
}

export function estimateRegroup({ config, gameCount = 0, rules = '' } = {}) {
  if (!llmReady(config)) {
    return {
      engine: config && config.engine === 'rules' ? 'rules' : 'llm',
      calls: 0,
      tokens: 0,
      games: 0,
      batchSize: 0,
      note: '按规则重新分组需要大模型引擎；当前不会产生模型调用。',
    };
  }
  const games = Math.max(0, Math.round(Number(gameCount) || 0));
  if (!games) {
    return { engine: 'llm', calls: 0, tokens: 0, games: 0, batchSize: 0, note: '库存里还没有可重新分组的游戏。' };
  }
  const batchSize = clampInt(config.regroup && config.regroup.batchSize, 8, 40, 24);
  const batches = Math.ceil(games / batchSize);
  // 设计整套方案 1 次 + 分批归类 batches 次 + 补充分组约 1 次 + 兜底归类约 1 次
  const calls = 1 + batches + 2;
  const rulesChars = String(rules == null ? (config.regroup && config.regroup.rules) || '' : rules).length;
  const inputChars = calls * (baseChars(config) + rulesChars + 500) + games * 190;
  const outputTokens = games * 85 + calls * 90;
  const tokens = roundTokens(inputChars * 0.62 + outputTokens);
  return {
    engine: 'llm',
    calls,
    tokens,
    games,
    batchSize,
    note: `约 ${games} 款游戏：设计 1 次 + 分批归类 ${batches} 次 + 补充分组 / 兜底各约 1 次；实际重试与输出长度另计。`,
  };
}

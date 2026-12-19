import test from 'node:test';
import assert from 'node:assert/strict';
import { estimateScan, estimateRegroup } from '../server/estimate.js';

function llmConfig(over = {}) {
  return {
    engine: 'llm',
    llm: {
      baseUrl: 'http://fake/v1',
      model: 'fake-model',
      systemPrompt: 'x'.repeat(120),
      userPromptTemplate: 'y'.repeat(120),
      extraRules: '',
    },
    scan: { batchSize: 20 },
    regroup: { batchSize: 24, rules: '' },
    ...over,
  };
}

const many = (n) => Array.from({ length: n }, (_, i) => ({ appid: i + 1 }));

test('estimateScan：规则引擎不产生模型调用；大模型只计还没有建议的待处理游戏', () => {
  const rules = { ...llmConfig(), engine: 'rules' };
  const r0 = estimateScan({ config: rules, pendingNew: many(50), force: true });
  assert.equal(r0.calls, 0);
  assert.equal(r0.tokens, 0);
  assert.equal(r0.engine, 'rules');

  const cfg = llmConfig();
  const pendingNew = many(25);
  const suggestions = {};
  for (let i = 1; i <= 5; i++) suggestions[i] = { group: 'Action' };
  const r = estimateScan({ config: cfg, pendingNew, pendingGrouped: [], suggestions });
  assert.equal(r.games, 20);
  assert.equal(r.calls, 1); // ceil(20 / 20)
  assert.equal(r.batchSize, 20);
  assert.ok(r.tokens > 0);

  // 没有待处理或全都有建议：0 次
  const none = estimateScan({ config: cfg, pendingNew: [], pendingGrouped: [], suggestions });
  assert.equal(none.calls, 0);
  assert.equal(none.tokens, 0);
  const allHave = estimateScan({ config: cfg, pendingNew: many(5), suggestions: Object.fromEntries(many(5).map((x) => [x.appid, { group: 'G' }])) });
  assert.equal(allHave.calls, 0);

  // 建议没有分组名（group 为空）视为仍需生成
  const blank = estimateScan({ config: cfg, pendingNew: [{ appid: 9 }], suggestions: { 9: { group: '' } } });
  assert.equal(blank.games, 1);
  assert.equal(blank.calls, 1);
});

test('estimateScan：force 全部重新生成时不计已有建议；新游戏与首次审视合并计数', () => {
  const cfg = llmConfig();
  const pendingNew = many(15);
  const pendingGrouped = many(10).map((x) => ({ appid: x.appid + 100 }));
  const suggestions = Object.fromEntries([...pendingNew, ...pendingGrouped].map((x) => [x.appid, { group: 'G' }]));
  const normal = estimateScan({ config: cfg, pendingNew, pendingGrouped, suggestions });
  assert.equal(normal.calls, 0);
  const forced = estimateScan({ config: cfg, pendingNew, pendingGrouped, suggestions, force: true });
  assert.equal(forced.games, 25);
  assert.equal(forced.calls, 2);
  assert.ok(forced.tokens > normal.tokens);
  assert.match(forced.note, /全部重新生成/);
});

test('estimateRegroup：规则引擎 / 空库存为 0；大模型按「设计 1 + 分批 + 2」估算', () => {
  const cfg = llmConfig({ regroup: { batchSize: 10, rules: '' } });
  const r = estimateRegroup({ config: cfg, gameCount: 55 });
  assert.equal(r.games, 55);
  assert.equal(r.calls, 1 + Math.ceil(55 / 10) + 2);
  assert.ok(r.tokens > 0);
  assert.match(r.note, /55 款/);

  const rules = estimateRegroup({ config: { ...cfg, engine: 'rules' }, gameCount: 55 });
  assert.equal(rules.calls, 0);
  assert.equal(rules.tokens, 0);
  const empty = estimateRegroup({ config: cfg, gameCount: 0 });
  assert.equal(empty.calls, 0);
  // 规则文本更长时 token 估算更大
  const short = estimateRegroup({ config: cfg, gameCount: 30, rules: '规则' });
  const long = estimateRegroup({ config: cfg, gameCount: 30, rules: '规则'.repeat(500) });
  assert.ok(long.tokens > short.tokens);
});

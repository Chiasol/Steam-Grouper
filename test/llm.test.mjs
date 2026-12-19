import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import { generateSuggestions, buildGroupsForPrompt, metaOrderFor } from '../server/suggest-runner.js';
import { defaultConfig } from '../server/store.js';

function startMockLLM(handler) {
  return new Promise((resolve) => {
    const server = http.createServer((req, res) => {
      let body = '';
      req.on('data', (c) => (body += c));
      req.on('end', () => {
        let parsed = {};
        try {
          parsed = JSON.parse(body);
        } catch {}
        const reply = handler({ url: req.url, headers: req.headers, body: parsed });
        res.writeHead(reply.status || 200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify(reply.json));
      });
    });
    server.listen(0, '127.0.0.1', () => resolve({ server, port: server.address().port }));
  });
}

const mkDb = (extra = {}) => ({
  metaCache: {
    100: { genres: ['动作'], tags: ['Roguelike'], desc: 'a', fetchedAt: Date.now() },
    101: { genres: ['动作'], tags: ['Roguelike'], desc: 'b', fetchedAt: Date.now() },
    200: { genres: ['模拟'], tags: ['Farming Sim'], desc: 'c', fetchedAt: Date.now() },
    300: { genres: ['动作'], tags: ['Roguelike'], desc: 'new game', fetchedAt: Date.now() },
    301: { genres: [], tags: [], desc: '', failed: true, fetchedAt: Date.now() },
  },
  ...extra,
});

test('LLM 引擎：一批请求、解析带代码块的输出、校验分组名', async () => {
  const seen = [];
  const { server, port } = await startMockLLM(({ url, headers, body }) => {
    seen.push({ url, auth: headers.authorization, model: body.model, user: body.messages[1].content });
    const ids = [...body.messages[1].content.matchAll(/appid=(\d+)/g)].map((m) => Number(m[1]));
    const suggestions = ids.map((appid) =>
      appid === 300
        ? { appid, group: '动作', new_group: false, confidence: 'high', reason: '同类标签' }
        : { appid, group: '全新组', new_group: false, confidence: 'low', reason: '现有组都不合适' },
    );
    return { json: { choices: [{ message: { content: '```json\n' + JSON.stringify({ suggestions }) + '\n```' } }] } };
  });
  try {
    const config = defaultConfig();
    config.engine = 'llm';
    config.llm.baseUrl = `http://127.0.0.1:${port}/v1`;
    config.llm.model = 'mock-model';
    config.llm.apiKey = 'sk-test';
    const config2 = { ...config, scan: { ...config.scan, batchSize: 5 } };
    const db = mkDb();
    const ownedMap = new Map([
      [100, { appid: 100, name: 'A', playtime: 100 }],
      [101, { appid: 101, name: 'B', playtime: 90 }],
      [200, { appid: 200, name: 'C', playtime: 80 }],
    ]);
    const groupViews = [
      { name: '动作', appids: [100, 101] },
      { name: '模拟', appids: [200] },
    ];
    const candidates = [
      { appid: 300, name: 'New Game', playtime: 30, mode: 'new', currentGroups: [] },
      { appid: 301, name: 'No Meta', playtime: 5, mode: 'new', currentGroups: [] },
    ];
    const { results, errors } = await generateSuggestions({ config: config2, db, candidates, groupViews, ownedMap });
    assert.equal(errors.length, 0);
    assert.equal(seen.length, 1);
    assert.equal(seen[0].url, '/v1/chat/completions');
    assert.equal(seen[0].auth, 'Bearer sk-test');
    assert.equal(seen[0].model, 'mock-model');
    assert.match(seen[0].user, /动作（共 2 款；示例：A、B）/);
    assert.match(seen[0].user, /名称=New Game/);
    assert.match(seen[0].user, /标签=Roguelike/);
    assert.equal(results.get(300).group, '动作');
    assert.equal(results.get(300).isNewGroup, false);
    assert.equal(results.get(300).engine, 'llm');
    assert.equal(results.get(301).isNewGroup, true); // 不在现有分组名里 -> 新组
  } finally {
    server.close();
  }
});

test('LLM 引擎：输出无法解析时重试一次；仍失败则记录错误且不产生结果', async () => {
  let calls = 0;
  const { server, port } = await startMockLLM(({ body }) => {
    calls++;
    if (calls === 1) return { json: { choices: [{ message: { content: '抱歉我不会 JSON' } }] } };
    const ids = [...body.messages[1].content.matchAll(/appid=(\d+)/g)].map((m) => Number(m[1]));
    return { json: { choices: [{ message: { content: JSON.stringify({ suggestions: ids.map((appid) => ({ appid, group: '动作', confidence: 'medium', reason: 'ok' })) }) } }] } };
  });
  try {
    const config = defaultConfig();
    config.engine = 'llm';
    config.llm.baseUrl = `http://127.0.0.1:${port}/v1`;
    config.llm.model = 'mock';
    const { results, errors } = await generateSuggestions({
      config,
      db: mkDb(),
      candidates: [{ appid: 300, name: 'New Game', playtime: 1, mode: 'new', currentGroups: [] }],
      groupViews: [{ name: '动作', appids: [100, 101] }],
      ownedMap: new Map(),
    });
    assert.equal(calls, 2); // 第一次坏输出，重试一次成功
    assert.equal(errors.length, 0);
    assert.equal(results.get(300).group, '动作');
    assert.equal(results.get(300).isNewGroup, false);
  } finally {
    server.close();
  }

  // 一直失败的情况
  const bad = await startMockLLM(() => ({ json: { choices: [{ message: { content: 'still not json' } }] } }));
  try {
    const config = defaultConfig();
    config.engine = 'llm';
    config.llm.baseUrl = `http://127.0.0.1:${bad.port}/v1`;
    config.llm.model = 'mock';
    const { results, errors } = await generateSuggestions({
      config,
      db: mkDb(),
      candidates: [{ appid: 301, name: 'No Meta', playtime: 1, mode: 'new', currentGroups: [] }],
      groupViews: [],
      ownedMap: new Map(),
    });
    assert.equal(results.size, 0);
    assert.equal(errors.length, 1);
    assert.match(errors[0], /生成失败/);
  } finally {
    bad.server.close();
  }
});

test('LLM 引擎：接口报错（401）时给出可读错误；无现有分组时全部算新分组', async () => {
  const { server, port } = await startMockLLM(() => ({ status: 401, json: { error: { message: 'invalid api key' } } }));
  try {
    const config = defaultConfig();
    config.engine = 'llm';
    config.llm.baseUrl = `http://127.0.0.1:${port}/v1`;
    config.llm.model = 'mock';
    const { results, errors } = await generateSuggestions({
      config,
      db: mkDb(),
      candidates: [{ appid: 300, name: 'New Game', playtime: 1, mode: 'new', currentGroups: [] }],
      groupViews: [],
      ownedMap: new Map(),
    });
    assert.equal(results.size, 0);
    assert.equal(errors.length, 1);
    assert.match(errors[0], /401/);
  } finally {
    server.close();
  }
});

test('buildGroupsForPrompt / metaOrderFor: 代表游戏按时长取前 6；规则引擎才需要组内样本', () => {
  const ownedMap = new Map([
    [1, { appid: 1, name: 'low', playtime: 1 }],
    [2, { appid: 2, name: 'high', playtime: 100 }],
    [3, { appid: 3, name: 'mid', playtime: 50 }],
    [4, { appid: 4, name: 'x', playtime: 10 }],
  ]);
  const groups = buildGroupsForPrompt([{ name: 'G', appids: [1, 2, 3] }], ownedMap);
  assert.deepEqual(groups[0].examples.map((e) => e.name), ['high', 'mid', 'low']);
  assert.equal(groups[0].total, 3);

  const llmCfg = { ...defaultConfig(), engine: 'llm' };
  const rulesCfg = { ...defaultConfig(), engine: 'rules' };
  const cands = [{ appid: 4 }];
  assert.deepEqual(metaOrderFor(cands, llmCfg, [{ name: 'G', appids: [1, 2, 3] }], ownedMap), [4]);
  // 规则引擎：候选在前，随后是按时长排序的组内样本
  assert.deepEqual(metaOrderFor(cands, rulesCfg, [{ name: 'G', appids: [1, 2, 3] }], ownedMap), [4, 2, 3, 1]);
  // 超过 6 个样本只取 6 个
  const many = Array.from({ length: 9 }, (_, i) => ({ appid: 10 + i, name: 'g' + i, playtime: i }));
  const map2 = new Map(many.map((g) => [g.appid, g]));
  const order = metaOrderFor([], rulesCfg, [{ name: 'G', appids: many.map((g) => g.appid) }], map2);
  assert.equal(order.length, 6);
  assert.deepEqual(order, [18, 17, 16, 15, 14, 13]);

  // 本批待判游戏不能出现在分组的「代表示例」里（否则模型会看到“它已经是示例”而默认保留）
  const promptGroups = buildGroupsForPrompt([{ name: 'G', appids: [1, 2, 3] }], ownedMap, [2]);
  assert.deepEqual(promptGroups[0].examples.map((e) => e.name), ['mid', 'low']);
  assert.equal(promptGroups[0].total, 3);
});

test('LLM 引擎：以「都不贴合」为由保留当前分组时，带修正说明重问并采用新结果', async () => {
  const calls = [];
  const { server, port } = await startMockLLM(({ body }) => {
    const user = body.messages[1].content;
    const ids = [...user.matchAll(/appid=(\d+)/g)].map((m) => Number(m[1]));
    calls.push({ user, ids });
    if (calls.length === 1) {
      const suggestions = ids.map((appid) => ({
        appid,
        group: '模拟',
        new_group: false,
        confidence: 'high',
        reason: '该游戏已在「模拟」组中，且玩法与现有分组无更贴合的归属。',
      }));
      return { json: { choices: [{ message: { content: JSON.stringify({ suggestions }) } }] } };
    }
    const suggestions = ids.map((appid) => ({
      appid,
      group: '动作',
      new_group: false,
      confidence: 'medium',
      reason: '同为 Roguelike 动作，先归到最接近的动作组',
    }));
    return { json: { choices: [{ message: { content: JSON.stringify({ suggestions }) } }] } };
  });
  try {
    const config = defaultConfig();
    config.engine = 'llm';
    config.llm.baseUrl = `http://127.0.0.1:${port}/v1`;
    config.llm.model = 'mock';
    const { results, errors } = await generateSuggestions({
      config,
      db: mkDb(),
      candidates: [{ appid: 300, name: 'New Game', playtime: 10, mode: 'grouped', currentGroups: ['模拟'] }],
      groupViews: [
        { name: '动作', appids: [100, 101] },
        { name: '模拟', appids: [200] },
      ],
      ownedMap: new Map(),
    });
    assert.equal(errors.length, 0);
    assert.equal(calls.length, 2);
    assert.deepEqual(calls[0].ids, [300]);
    assert.deepEqual(calls[1].ids, [300]); // 第二次只重问违规的那一款
    assert.match(calls[1].user, /【补充要求】/);
    assert.match(calls[1].user, /不得再以「没有更贴合/);
    assert.equal(results.get(300).group, '动作');
    assert.equal(results.get(300).isNewGroup, false);
    assert.equal(results.get(300).confidence, 'medium');
  } finally {
    server.close();
  }
});

test('LLM 引擎：重问后仍保留当前分组时，按标签规则找最接近的现有分组并降为低把握', async () => {
  let calls = 0;
  const { server, port } = await startMockLLM(({ body }) => {
    calls++;
    const ids = [...body.messages[1].content.matchAll(/appid=(\d+)/g)].map((m) => Number(m[1]));
    const suggestions = ids.map((appid) => ({
      appid,
      group: '模拟',
      new_group: false,
      confidence: 'high',
      reason: '没有更贴合的现有分组，暂时保留当前分组',
    }));
    return { json: { choices: [{ message: { content: JSON.stringify({ suggestions }) } }] } };
  });
  try {
    const config = defaultConfig();
    config.engine = 'llm';
    config.llm.baseUrl = `http://127.0.0.1:${port}/v1`;
    config.llm.model = 'mock';
    const { results, errors } = await generateSuggestions({
      config,
      db: mkDb(),
      candidates: [{ appid: 300, name: 'New Game', playtime: 10, mode: 'grouped', currentGroups: ['模拟'] }],
      groupViews: [
        { name: '动作', appids: [100, 101] },
        { name: '模拟', appids: [200] },
      ],
      ownedMap: new Map(),
    });
    assert.equal(errors.length, 0);
    assert.equal(calls, 2); // 原请求 + 一次修正重问
    const r = results.get(300);
    assert.equal(r.group, '动作');
    assert.equal(r.isNewGroup, false);
    assert.equal(r.confidence, 'low');
    assert.match(r.reason, /当前分组「模拟」未必贴合/);
  } finally {
    server.close();
  }
});

test('LLM 引擎：理由正常的保留当前分组不会触发重问', async () => {
  let calls = 0;
  const { server, port } = await startMockLLM(({ body }) => {
    calls++;
    const ids = [...body.messages[1].content.matchAll(/appid=(\d+)/g)].map((m) => Number(m[1]));
    const suggestions = ids.map((appid) => ({
      appid,
      group: '动作',
      new_group: false,
      confidence: 'high',
      reason: '与组内游戏同为核心 Roguelike 动作玩法',
    }));
    return { json: { choices: [{ message: { content: JSON.stringify({ suggestions }) } }] } };
  });
  try {
    const config = defaultConfig();
    config.engine = 'llm';
    config.llm.baseUrl = `http://127.0.0.1:${port}/v1`;
    config.llm.model = 'mock';
    const { results, errors } = await generateSuggestions({
      config,
      db: mkDb(),
      candidates: [{ appid: 300, name: 'New Game', playtime: 10, mode: 'grouped', currentGroups: ['动作'] }],
      groupViews: [{ name: '动作', appids: [100, 101] }],
      ownedMap: new Map(),
    });
    assert.equal(errors.length, 0);
    assert.equal(calls, 1);
    assert.equal(results.get(300).group, '动作');
    assert.equal(results.get(300).confidence, 'high');
  } finally {
    server.close();
  }
});

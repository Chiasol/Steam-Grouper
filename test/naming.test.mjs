import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import {
  analyzeNamingStyle,
  createGroupNameAllocator,
  describeNamingConvention,
  namingIssue,
  pickNewGroupName,
  resolveExistingGroupName,
} from '../server/naming.js';
import { parseSuggestionPayload, rulesSuggest } from '../server/engine.js';
import { generateSuggestions } from '../server/suggest-runner.js';
import { buildAnalyzeUserPrompt, parseAnalyzePayload } from '../server/overview.js';
import { defaultConfig } from '../server/store.js';

const REAL_EN = [
  '2-Player Adventure',
  "ASSASSIN'S CREED",
  'Survival & Crafting',
  'Puzzle Gems',
  'Action Adventure',
  'Musou / Hack & Slash',
  'Strategy & Sim',
  'Roguelite',
  'Tools',
  '~Humble Pile',
  'Simulation',
  'Cozy & Party',
  'Metroidvania',
];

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

const mkDb = () => ({
  metaCache: {
    100: { genres: ['动作'], tags: ['Roguelike'], desc: 'a', fetchedAt: Date.now() },
    101: { genres: ['动作'], tags: ['Roguelike'], desc: 'b', fetchedAt: Date.now() },
    200: { genres: ['休闲'], tags: ['Puzzle'], desc: 'c', fetchedAt: Date.now() },
    201: { genres: ['休闲'], tags: ['Puzzle'], desc: 'd', fetchedAt: Date.now() },
    300: { genres: ['恐怖'], tags: ['Horror', 'Survival Horror'], desc: 'new game', fetchedAt: Date.now() },
  },
});

test('analyzeNamingStyle: 归纳现有分组的语言、大小写、词数与特殊记号', () => {
  const st = analyzeNamingStyle(REAL_EN);
  assert.equal(st.total, 13);
  assert.equal(st.language, 'en');
  assert.equal(st.pureEn, 13);
  assert.equal(st.casing, 'title');
  assert.equal(st.caseCount.upper, 1); // ASSASSIN'S CREED 全大写系列名
  assert.equal(st.seriesUpper, 1);
  assert.equal(st.wordMin, 1);
  assert.equal(st.wordMax, 3);
  assert.equal(st.wordMedian, 2);
  assert.equal(st.tildePrefix, 1); // ~Humble Pile
  assert.equal(st.digitPrefix, 1); // 2-Player Adventure
  assert.ok(st.connectors['&'] >= 1);
  assert.ok(st.connectors['/'] >= 1);

  const zh = analyzeNamingStyle(['肉鸽动作', '种田放松', '解谜']);
  assert.equal(zh.language, 'zh');
  assert.equal(analyzeNamingStyle(['动作', 'Roguelite', 'Puzzle', '肉鸽']).language, 'mixed');
  assert.equal(analyzeNamingStyle([]).language, 'unknown');
});

test('describeNamingConvention: 英文分组归纳出英文命名约定（含大小写、连接符、~ 前缀）', () => {
  const text = describeNamingConvention(REAL_EN);
  assert.match(text, /【现有分组命名规律】/);
  assert.match(text, /全部为英文，没有任何中文/);
  assert.match(text, /必须同样用英文/);
  assert.match(text, /不得出现中文、中英混写/);
  assert.match(text, /Title Case/);
  assert.match(text, /ASSASSIN'S CREED/);
  assert.match(text, /用 "&" 连接两个主题/);
  assert.match(text, /用 " \/ " 连接两个主题/);
  assert.match(text, /"~" 前缀只用于待清理的杂项堆/);
  assert.match(text, /2-Player Adventure/);
  assert.match(text, /占位名/);
  // 示例不能自相矛盾：普通示例里不应出现 ~ 杂项堆或全大写系列名当命名内容范例
  assert.doesNotMatch(text, /如 ~Humble Pile、/);

  const zh = describeNamingConvention(['肉鸽动作', '种田放松']);
  assert.match(zh, /全部为中文/);
  assert.match(zh, /必须用中文/);
  assert.match(zh, /不得夹带英文/);
  assert.doesNotMatch(zh, /Title Case/);

  const mixed = describeNamingConvention(['动作', 'Roguelite', 'Puzzle', '肉鸽']);
  assert.match(mixed, /中英混用/);

  const empty = describeNamingConvention([]);
  assert.match(empty, /还没有现有分组/);
  assert.match(empty, /占位名/);
});

test('namingIssue: 按现有分组语言/大小写/占位名校验新组名', () => {
  // 英文风格
  assert.match(namingIssue('动作类', REAL_EN), /均为英文.*不应使用中文/);
  assert.match(namingIssue('Horror 恐怖', REAL_EN), /不应使用中文/);
  assert.match(namingIssue('roguelike', REAL_EN), /首字母大写/);
  assert.match(namingIssue('COZY PUZZLES', REAL_EN), /全大写只留给系列名/);
  assert.match(namingIssue('New Group', REAL_EN), /占位名/);
  assert.match(namingIssue('新分组1', REAL_EN), /不应使用中文/);
  assert.equal(namingIssue('Cozy Puzzles', REAL_EN), null);
  assert.equal(namingIssue('Roguelike', REAL_EN), null);
  assert.equal(namingIssue('Horror', REAL_EN), null);
  assert.equal(namingIssue('Cozy & Puzzle', REAL_EN), null);

  // 中文风格
  assert.match(namingIssue('Roguelite', ['肉鸽动作', '种田放松']), /均为中文.*不应使用英文/);
  assert.match(namingIssue('Roguelike 肉鸽', ['肉鸽动作', '种田放松']), /不应中英混写/);
  assert.match(namingIssue('新分组', ['肉鸽动作', '种田放松']), /占位名/);
  assert.equal(namingIssue('解谜', ['肉鸽动作', '种田放松']), null);

  // 没有现有分组：无从归纳，不做约束
  assert.equal(namingIssue('随便什么', []), null);
  assert.equal(namingIssue('Horror', []), null);
});

test('pickNewGroupName: 规则引擎按现有命名规律起新组名', () => {
  // 英文现有分组：用英文标签，不用「恐怖类」
  assert.equal(
    pickNewGroupName({ genres: ['动作'], tags: ['Roguelike', 'Action Roguelike'], existingNames: REAL_EN }),
    'Roguelike',
  );
  assert.equal(
    pickNewGroupName({ genres: ['恐怖'], tags: ['Horror', 'Survival Horror'], existingNames: REAL_EN }),
    'Horror',
  );
  // 没有英文标签时用类型的英文名
  assert.equal(pickNewGroupName({ genres: ['恐怖'], tags: [], existingNames: REAL_EN }), '');
  assert.equal(pickNewGroupName({ genres: ['模拟'], tags: [], existingNames: REAL_EN }), 'Simulation 2'); // Simulation 已存在
  // 候选与现有分组撞名：先试下一个候选，再按现有 "&" 习惯拼接
  assert.equal(
    pickNewGroupName({
      genres: [],
      tags: ['Roguelike', 'Horror'],
      existingNames: [...REAL_EN, 'Roguelike', 'Horror'],
    }),
    'Roguelike & Horror',
  );
  // 中文现有分组：沿用「XX类」
  assert.equal(
    pickNewGroupName({ genres: ['恐怖'], tags: ['Horror'], existingNames: ['肉鸽动作', '种田放松'] }),
    '恐怖类',
  );
  assert.equal(pickNewGroupName({ genres: [], tags: [], existingNames: REAL_EN }), '');
});

test('rulesSuggest: 现有分组为英文时，新分组建议也用英文主题词', () => {
  const metas = new Map([
    [100, { genres: ['动作'], tags: ['Roguelike', 'Hack and Slash'] }],
    [101, { genres: ['动作'], tags: ['Roguelike', 'Rogue-lite'] }],
    [200, { genres: ['休闲'], tags: ['Puzzle', 'Relaxing'] }],
    [201, { genres: ['休闲'], tags: ['Puzzle', 'Cozy'] }],
    [3, { genres: ['恐怖'], tags: ['Horror', 'Survival Horror'] }],
  ]);
  const groups = [
    { name: 'Roguelite', members: [100, 101] },
    { name: 'Puzzle Gems', members: [200, 201] },
  ];
  const res = rulesSuggest({
    candidates: [{ appid: 3, name: 'Spooky' }],
    groups,
    metas,
    minScore: 0.1,
  });
  const r = res.get(3);
  assert.equal(r.isNewGroup, true);
  assert.equal(r.group, 'Horror'); // 不是「恐怖类」
  assert.match(r.reason, /建议新分组/);
});

test('LLM 引擎：提示词带上【现有分组命名规律】，违规新组名带说明重问一次后采用新名', async () => {
  const calls = [];
  const { server, port } = await startMockLLM(({ body }) => {
    const user = body.messages[1].content;
    const ids = [...new Set([...user.matchAll(/appid=(\d+)/g)].map((m) => Number(m[1])))];
    calls.push({ user, ids });
    const group = calls.length === 1 ? '恐怖类' : 'Horror';
    const suggestions = ids.map((appid) => ({
      appid,
      group,
      new_group: true,
      confidence: 'medium',
      reason: '现有分组没有恐怖生存类，建议新建',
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
      candidates: [{ appid: 300, name: 'Spooky', playtime: 5, mode: 'new', currentGroups: [] }],
      groupViews: [
        { name: 'Roguelite', appids: [100, 101] },
        { name: 'Puzzle Gems', appids: [200, 201] },
      ],
      ownedMap: new Map([
        [100, { appid: 100, name: 'R1', playtime: 10 }],
        [101, { appid: 101, name: 'R2', playtime: 10 }],
        [200, { appid: 200, name: 'P1', playtime: 10 }],
        [201, { appid: 201, name: 'P2', playtime: 10 }],
      ]),
    });
    assert.equal(errors.length, 0);
    assert.equal(calls.length, 2);
    // 第一次请求就带上按真实分组名归纳的命名规律
    assert.match(calls[0].user, /【现有分组命名规律】/);
    assert.match(calls[0].user, /全部为英文，没有任何中文/);
    assert.match(calls[0].user, /Title Case/);
    // 第二次只重问违规的游戏，并说明违规原因
    assert.deepEqual(calls[1].ids, [300]);
    assert.match(calls[1].user, /【补充要求】/);
    assert.match(calls[1].user, /不符合【现有分组命名规律】/);
    assert.match(calls[1].user, /恐怖类/);
    assert.match(calls[1].user, /不应使用中文/);
    assert.equal(results.get(300).group, 'Horror');
    assert.equal(results.get(300).isNewGroup, true);
  } finally {
    server.close();
  }
});

test('LLM 引擎：新组名合规时不额外重问；重问后仍不合规则保留原名', async () => {
  let calls = 0;
  let rejectAll = false;
  const { server, port } = await startMockLLM(({ body }) => {
    calls++;
    const user = body.messages[1].content;
    const ids = [...new Set([...user.matchAll(/appid=(\d+)/g)].map((m) => Number(m[1])))];
    const group = rejectAll ? '恐怖类' : 'Survival Horror';
    const suggestions = ids.map((appid) => ({
      appid,
      group,
      new_group: true,
      confidence: 'medium',
      reason: '现有分组没有恐怖生存类，建议新建',
    }));
    return { json: { choices: [{ message: { content: JSON.stringify({ suggestions }) } }] } };
  });
  try {
    const config = defaultConfig();
    config.engine = 'llm';
    config.llm.baseUrl = `http://127.0.0.1:${port}/v1`;
    config.llm.model = 'mock';
    const args = {
      config,
      db: mkDb(),
      candidates: [{ appid: 300, name: 'Spooky', playtime: 5, mode: 'new', currentGroups: [] }],
      groupViews: [
        { name: 'Roguelite', appids: [100, 101] },
        { name: 'Puzzle Gems', appids: [200, 201] },
      ],
      ownedMap: new Map(),
    };

    // 合规的新组名：只请求一次
    const ok = await generateSuggestions(args);
    assert.equal(calls, 1);
    assert.equal(ok.results.get(300).group, 'Survival Horror');
    assert.equal(ok.results.get(300).isNewGroup, true);

    // 重问仍给出中文名：不采用违规结果，保留原名，结果不丢
    calls = 0;
    rejectAll = true;
    const keep = await generateSuggestions(args);
    assert.equal(calls, 2);
    assert.equal(keep.results.get(300).group, '恐怖类');
    assert.equal(keep.results.get(300).isNewGroup, true);
  } finally {
    server.close();
  }
});

test('buildAnalyzeUserPrompt: 按预期重新分类的提示词也带上【现有分组命名规律】', () => {
  const db = {
    games: {
      1: { name: 'Alpha', playtime: 120 },
      2: { name: 'Beta', playtime: 60 },
      3: { name: 'Gamma', playtime: 30 },
    },
    metaCache: {
      1: { genres: ['动作'], tags: ['Roguelike'], desc: '动作肉鸽' },
      2: { genres: ['休闲'], tags: ['Cozy'], desc: '休闲种田' },
      3: { genres: ['动作'], tags: ['Hack and Slash'], desc: '割草' },
    },
  };
  const user = buildAnalyzeUserPrompt({
    db,
    target: { name: 'Roguelite', appids: [1, 2] },
    targetDesc: '目前什么都放',
    otherGroups: [{ name: 'Puzzle Gems', appids: [3] }],
    newGames: [3],
    expectation: '只收动作类游戏',
  });
  assert.match(user, /【现有分组命名规律】/);
  assert.match(user, /全部为英文/);
  assert.match(user, /【玩家的预期】\n只收动作类游戏/);
});

const NUMBERED_EN = ['05 | Action Adventure', '08 | Co-op Party', '09 | Strategy & Sim', '12 | Puzzle Gems'];

test('编号前缀分组：识别编号规律，匹配现有分组忽略编号前缀，提示词写清编号规则', () => {
  const st = analyzeNamingStyle(NUMBERED_EN);
  assert.ok(st.series);
  assert.equal(st.series.kind, 'plain');
  assert.equal(st.series.sep, ' | ');
  assert.equal(st.series.padded, true);
  assert.equal(st.series.width, 2);
  assert.equal(st.series.max, 12);
  assert.equal(st.series.next, 13);
  assert.equal(st.language, 'en');
  assert.equal(st.casing, 'title');

  // 模型漏写 / 写错编号前缀时，按核心词归入现有分组
  assert.equal(resolveExistingGroupName('Strategy & Sim', NUMBERED_EN), '09 | Strategy & Sim');
  assert.equal(resolveExistingGroupName('strategy & sim', NUMBERED_EN), '09 | Strategy & Sim');
  assert.equal(resolveExistingGroupName('09 | Strategy & Sim', NUMBERED_EN), '09 | Strategy & Sim');
  assert.equal(resolveExistingGroupName('Co-op Party', NUMBERED_EN), '08 | Co-op Party');
  assert.equal(resolveExistingGroupName('Roguelite', NUMBERED_EN), '');

  const conv = describeNamingConvention(NUMBERED_EN);
  assert.match(conv, /编号前缀/);
  assert.match(conv, /09 \| Strategy & Sim/);
  assert.match(conv, /不要当作新分组/);
  assert.match(conv, /不要自己编造编号/);

  // 命名校验只看主题词：省略编号不算违规，主题词违规仍会提示
  assert.equal(namingIssue('Strategy & Sim', NUMBERED_EN), null);
  assert.equal(namingIssue('13 | Strategy & Sim', NUMBERED_EN), null);
  assert.match(namingIssue('策略模拟', NUMBERED_EN), /不应使用中文/);
  // 非编号分组不会误判出编号约定
  assert.equal(analyzeNamingStyle(REAL_EN).series, null);
});

test('createGroupNameAllocator: 新组名按现有编号与大小写规律补齐，同主题共用一个组名', () => {
  const alloc = createGroupNameAllocator(NUMBERED_EN);
  assert.deepEqual(alloc.normalize('Strategy & Sim'), { group: '09 | Strategy & Sim', isNewGroup: false });
  assert.deepEqual(alloc.normalize('cozy puzzles'), { group: '13 | Cozy Puzzles', isNewGroup: true });
  // 同一核心词（无论是否带编号）复用同一个分配结果，不重复占号
  assert.deepEqual(alloc.normalize('Cozy Puzzles'), { group: '13 | Cozy Puzzles', isNewGroup: true });
  assert.deepEqual(alloc.normalize('13 | Cozy Puzzles'), { group: '13 | Cozy Puzzles', isNewGroup: true });
  assert.deepEqual(alloc.normalize('Horror'), { group: '14 | Horror', isNewGroup: true });

  // 整套重置分组时从 01 起编号
  const reset = createGroupNameAllocator(NUMBERED_EN, { restartNumber: true });
  assert.deepEqual(reset.normalize('Roguelite'), { group: '01 | Roguelite', isNewGroup: true });
  assert.deepEqual(reset.normalize('Horror'), { group: '02 | Horror', isNewGroup: true });

  // 没有编号约定的中文学组名保持原样
  const zh = createGroupNameAllocator(['动作', '解谜']);
  assert.deepEqual(zh.normalize('策略'), { group: '策略', isNewGroup: true });
});

test('parseSuggestionPayload: 漏写编号前缀的现有分组不再被标成「建议新分组」', () => {
  const text = JSON.stringify({
    suggestions: [
      { appid: 1, group: 'Strategy & Sim', new_group: true, confidence: 'medium', reason: '题材接近' },
      { appid: 2, group: '09 | Strategy & Sim', new_group: false, confidence: 'medium', reason: '同类' },
      { appid: 3, group: 'Roguelite', new_group: true, confidence: 'medium', reason: '现有分组没有' },
    ],
  });
  const m = parseSuggestionPayload(text, { appids: [1, 2, 3], groupNames: NUMBERED_EN });
  assert.equal(m.get(1).group, '09 | Strategy & Sim');
  assert.equal(m.get(1).isNewGroup, false); // 即使模型标了 new_group=true，命中现有分组也以现有分组为准
  assert.equal(m.get(2).group, '09 | Strategy & Sim');
  assert.equal(m.get(2).isNewGroup, false);
  assert.equal(m.get(3).group, 'Roguelite');
  assert.equal(m.get(3).isNewGroup, true);
});

test('LLM 引擎：编号前缀现有分组下，漏写前缀的归入现有组，新组名自动补齐编号', async () => {
  const calls = [];
  const { server, port } = await startMockLLM(({ body }) => {
    const user = body.messages[1].content;
    const ids = [...new Set([...user.matchAll(/appid=(\d+)/g)].map((m) => Number(m[1])))];
    calls.push({ user, ids });
    const suggestions = ids.map((appid) =>
      appid === 300
        ? { appid, group: 'Strategy & Sim', new_group: true, confidence: 'medium', reason: '微策略经营，与策略模拟组贴近' }
        : appid === 301
          ? { appid, group: 'Roguelite', new_group: true, confidence: 'medium', reason: '现有分组没有肉鸽类' }
          : { appid, group: 'Deckbuilder', new_group: true, confidence: 'medium', reason: '卡牌构筑新主题' },
    );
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
      candidates: [
        { appid: 300, name: 'Kingdom Two Crowns', playtime: 0, mode: 'new', currentGroups: [] },
        { appid: 301, name: 'Rogue Game', playtime: 0, mode: 'new', currentGroups: [] },
        { appid: 302, name: 'Card Game', playtime: 0, mode: 'new', currentGroups: [] },
      ],
      groupViews: [
        { name: '05 | Action Adventure', appids: [100, 101] },
        { name: '09 | Strategy & Sim', appids: [200, 201] },
      ],
      ownedMap: new Map([
        [100, { appid: 100, name: 'A', playtime: 10 }],
        [101, { appid: 101, name: 'B', playtime: 10 }],
        [200, { appid: 200, name: 'C', playtime: 10 }],
        [201, { appid: 201, name: 'D', playtime: 10 }],
      ]),
    });
    assert.equal(errors.length, 0);
    assert.equal(calls.length, 1); // 新组名主题词本身合规，无需重问
    // 提示词带上了编号前缀约定
    assert.match(calls[0].user, /编号前缀/);
    assert.match(calls[0].user, /09 \| Strategy & Sim/);
    // 漏写编号前缀 → 归入现有分组
    assert.equal(results.get(300).group, '09 | Strategy & Sim');
    assert.equal(results.get(300).isNewGroup, false);
    // 真正的新分组自动补上后续编号（现有最大 09 → 10、11），且不重复占号
    assert.equal(results.get(301).group, '10 | Roguelite');
    assert.equal(results.get(301).isNewGroup, true);
    assert.equal(results.get(302).group, '11 | Deckbuilder');
    assert.equal(results.get(302).isNewGroup, true);
  } finally {
    server.close();
  }
});

test('规则引擎：编号前缀现有分组下，相似候选归入现有组，新组名带同格式编号', () => {
  const metas = new Map([
    [100, { genres: ['动作'], tags: ['Roguelike', 'Hack and Slash'] }],
    [101, { genres: ['动作'], tags: ['Roguelike', 'Rogue-lite'] }],
    [200, { genres: ['休闲'], tags: ['Puzzle', 'Relaxing'] }],
    [201, { genres: ['休闲'], tags: ['Puzzle', 'Cozy'] }],
    [3, { genres: ['恐怖'], tags: ['Horror', 'Survival Horror'] }],
    [4, { genres: ['休闲'], tags: ['Puzzle', 'Relaxing', 'Cozy'] }],
  ]);
  const groups = [
    { name: '05 | Roguelite', members: [100, 101] },
    { name: '12 | Puzzle Gems', members: [200, 201] },
  ];
  const res = rulesSuggest({
    candidates: [
      { appid: 3, name: 'Spooky' },
      { appid: 4, name: 'Puzzle New' },
    ],
    groups,
    metas,
    minScore: 0.1,
  });
  assert.equal(res.get(4).group, '12 | Puzzle Gems');
  assert.equal(res.get(4).isNewGroup, false);
  assert.equal(res.get(3).group, '13 | Horror');
  assert.equal(res.get(3).isNewGroup, true);
});

test('parseAnalyzePayload: 编号分组下省略编号归入现有组，新组名自动补编号，改名保留原编号', () => {
  const text = JSON.stringify({
    suggested_name: 'Strategy',
    name_reason: '收窄为策略',
    description: '策略与模拟经营',
    members: [
      { appid: 1, action: 'move', to_group: 'Co-op Party', reason: '更适合派对合作' },
      { appid: 2, action: 'move', to_group: 'Roguelite', reason: '新的肉鸽主题' },
    ],
    new_games: [],
  });
  const p = parseAnalyzePayload(text, {
    name: '09 | Strategy & Sim',
    memberIds: [1, 2],
    newIds: [],
    existingNames: NUMBERED_EN,
  });
  assert.equal(p.suggestedName, '09 | Strategy');
  const byId = new Map(p.members.map((m) => [m.appid, m]));
  assert.equal(byId.get(1).toGroup, '08 | Co-op Party');
  assert.equal(byId.get(1).isNewGroup, false);
  assert.equal(byId.get(2).toGroup, '13 | Roguelite');
  assert.equal(byId.get(2).isNewGroup, true);
});

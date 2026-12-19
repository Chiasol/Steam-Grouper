import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import {
  memberSig,
  analysisSig,
  buildOverview,
  parseAnalyzePayload,
  parseDescribePayload,
  statsDescription,
  buildAnalyzeUserPrompt,
  requestGroupDescriptions,
  describeGroupsJob,
} from '../server/overview.js';
import { isLazyKeep, parseJsonLoose } from '../server/engine.js';
import { runJob, getJob } from '../server/jobs.js';
import { migratePrompts, defaultConfig } from '../server/store.js';
import {
  DEFAULT_SYSTEM_PROMPT,
  DEFAULT_USER_TEMPLATE,
  LEGACY_SYSTEM_PROMPTS,
  LEGACY_USER_TEMPLATES,
} from '../server/prompts.js';

test('migratePrompts: 旧默认提示词与模板自动升级，自定义内容保持不动', () => {
  const oldCfg = defaultConfig();
  oldCfg.llm.systemPrompt = LEGACY_SYSTEM_PROMPTS[0];
  oldCfg.llm.userPromptTemplate = LEGACY_USER_TEMPLATES[0];
  migratePrompts(oldCfg);
  assert.equal(oldCfg.llm.systemPrompt, DEFAULT_SYSTEM_PROMPT);
  assert.equal(oldCfg.llm.userPromptTemplate, DEFAULT_USER_TEMPLATE);

  const custom = defaultConfig();
  custom.llm.systemPrompt = '我的自定义提示词';
  custom.llm.userPromptTemplate = '{{groups}}\n{{games}}';
  migratePrompts(custom);
  assert.equal(custom.llm.systemPrompt, '我的自定义提示词');
  assert.equal(custom.llm.userPromptTemplate, '{{groups}}\n{{games}}');

  // 当前默认就是新版里的两条规则
  assert.match(DEFAULT_SYSTEM_PROMPT, /当前分组只代表现状，不是默认答案/);
  assert.match(DEFAULT_SYSTEM_PROMPT, /禁止以「与现有分组都不贴合」/);
});

test('isLazyKeep: 识别「都不贴合所以保留当前分组」，正常保留不误报', () => {
  const humble = ['~Humble Pile'];
  assert.equal(
    isLazyKeep({ group: '~Humble Pile', reason: '该游戏已在「~Humble Pile」组中，且四人合作射击劫案玩法与现有分组无更贴合的归属。' }, humble),
    true,
  );
  assert.equal(isLazyKeep({ group: '~Humble Pile', reason: '与现有分组都不太合适，先留原组' }, humble), true);
  assert.equal(isLazyKeep({ group: '~Humble Pile', reason: '当前分组没有更贴切的选择' }, humble), true);
  // 正常的保留理由
  assert.equal(isLazyKeep({ group: 'ASSASSIN\'S CREED', reason: '当前已在「ASSASSIN\'S CREED」组，刺客信条2系列正作。' }, ['ASSASSIN\'S CREED']), false);
  // 建议换组不是「保留」
  assert.equal(isLazyKeep({ group: 'Action Adventure', reason: '与现有分组都不贴合' }, humble), false);
  // 没有当前分组（新游戏）不适用
  assert.equal(isLazyKeep({ group: '~Humble Pile', reason: '没有更贴合的现有分组' }, []), false);
});

test('parseJsonLoose: 容忍代码块与前后说明文字', () => {
  assert.deepEqual(parseJsonLoose('好的：\n```json\n{"a":1}\n```\n'), { a: 1 });
  assert.deepEqual(parseJsonLoose('[1,2]'), [1, 2]);
  assert.throws(() => parseJsonLoose(''), /为空/);
  assert.throws(() => parseJsonLoose('not json'), /无法解析/);
});

test('buildOverview: 只统计已拥有游戏、跳过被忽略/空分组、标记过期描述与过期分析', () => {
  const mSig = memberSig([1, 2]);
  const db = {
    games: {
      1: { name: 'Alpha', playtime: 100 },
      2: { name: 'Beta', playtime: 50 },
      3: { name: 'Gamma', playtime: 10 },
      4: { name: 'Delta', playtime: 5 },
    },
    groups: [
      { name: '动作', appids: [1, 2, 999] },
      { name: '收藏夹', appids: [3] },
      { name: '空组', appids: [999] },
      { name: '休闲', appids: [4] },
    ],
    groupProfiles: {
      动作: {
        description: '动作组描述',
        descSource: 'llm',
        descAt: '2026-12-19T00:00:00.000Z',
        descSig: mSig,
        expectation: '只收纯动作游戏',
        expectationAt: '2026-12-19T00:30:00.000Z',
        analysis: {
          suggestedName: '纯动作',
          nameReason: '更贴切',
          description: '按预期更新的描述',
          members: [
            { appid: 1, action: 'keep', reason: '保留' },
            { appid: 2, action: 'move', toGroup: '休闲', isNewGroup: false, reason: '更像休闲' },
          ],
          newGames: [
            { appid: 3, action: 'add', reason: '适合动作' },
            { appid: 4, action: 'skip', reason: '已有休闲' },
          ],
          at: '2026-12-19T01:00:00.000Z',
          engine: 'llm',
          sig: analysisSig(mSig, '只收纯动作游戏'),
        },
      },
      休闲: {
        description: '旧描述',
        descSource: 'llm',
        descAt: '2026-12-18T00:00:00.000Z',
        descSig: memberSig([4, 3]), // 成员已变
      },
    },
  };
  const ov = buildOverview(db, { ignoreCollections: ['收藏夹'] });
  assert.deepEqual(ov.groups.map((g) => g.name), ['动作', '休闲']);
  assert.equal(ov.totalOwned, 4);
  assert.equal(ov.groupedCount, 3);
  assert.equal(ov.ungroupedCount, 1);
  assert.deepEqual(ov.ungrouped.map((g) => g.name), ['Gamma']);

  const act = ov.groups[0];
  assert.equal(act.count, 2);
  assert.equal(act.notOwnedCount, 1);
  assert.equal(act.removedCount, 1);
  assert.deepEqual(act.removed, [{ appid: 999, name: '' }]); // 未缓存名称时只给 appid
  assert.equal(ov.removedTotal, 1); // 跨组去重后的残留条目总数
  assert.deepEqual(act.games.map((g) => g.name), ['Alpha', 'Beta']);
  assert.match(act.games[0].headerUrl, /\/steam\/apps\/1\/header\.jpg$/);
  assert.equal(act.descriptionStale, false);
  assert.equal(act.analysis.suggestedName, '纯动作');
  assert.equal(act.analysis.keepCount, 1);
  assert.equal(act.analysis.moveCount, 1);
  assert.equal(act.analysis.addCount, 1);
  assert.equal(act.analysis.skipCount, 1);
  assert.equal(act.analysis.stale, false);
  assert.deepEqual(act.analysis.moves[0], { appid: 2, name: 'Beta', toGroup: '休闲', isNewGroup: false, reason: '更像休闲' });
  assert.deepEqual(act.analysis.adds[0], { appid: 3, name: 'Gamma', reason: '适合动作' });

  const idle = ov.groups[1];
  assert.equal(idle.descriptionStale, true);
  assert.equal(idle.analysis, null);

  // 预期改了而分析还是旧的 -> stale
  db.groupProfiles['动作'].expectation = '改成新的预期';
  const ov2 = buildOverview(db, { ignoreCollections: ['收藏夹'] });
  assert.equal(ov2.groups[0].analysis.stale, true);
});

test('buildOverview: 已忽略的游戏不计入总览和未分组新游戏', () => {
  const db = {
    games: {
      1: { name: 'Alpha', playtime: 0 },
      2: { name: 'Beta', playtime: 0 },
    },
    groups: [{ name: '动作', appids: [1] }],
    groupProfiles: {},
    ignoredGames: { 2: { appid: 2, name: 'Beta', at: '2026-12-19T00:00:00.000Z' } },
  };
  const ov = buildOverview(db, { ignoreCollections: [] });
  assert.equal(ov.totalOwned, 1);
  assert.equal(ov.groupedCount, 1);
  assert.equal(ov.ungroupedCount, 0);
  assert.deepEqual(ov.ungrouped, []);
});

test('parseAnalyzePayload: 规范化成员去留、新游戏加入/不加入、缺失项与新建分组', () => {
  const text =
    '分析如下：\n```json\n' +
    JSON.stringify({
      suggested_name: ' 双人合作 ',
      name_reason: '按你的预期收窄为双人合作',
      description: '只收支持双人合作或同屏的游戏。',
      members: [
        { appid: 1, action: 'keep', reason: '可双人合作' },
        { appid: 2, action: 'move', to_group: '动作', reason: '单人游戏' },
        { appid: 3, action: 'move', to_group: '派对新组', reason: '派对向' },
        { appid: 4, action: 'move', to_group: '双人合作', reason: '自相矛盾' },
        { appid: 999, action: 'keep', reason: '不在列表里，忽略' },
      ],
      new_games: [
        { appid: 10, action: 'add', reason: '正好双人' },
        { appid: 11, action: 'skip', reason: '纯单人' },
      ],
    }) +
    '\n```';
  const p = parseAnalyzePayload(text, {
    name: '双人合作',
    memberIds: [1, 2, 3, 4, 5],
    newIds: [10, 11, 12],
    existingNames: ['双人合作', '动作', '休闲'],
  });
  assert.equal(p.suggestedName, '双人合作');
  assert.equal(p.nameReason, '按你的预期收窄为双人合作');
  assert.match(p.description, /只收支持双人合作/);
  const byId = new Map(p.members.map((m) => [m.appid, m]));
  assert.equal(byId.get(1).action, 'keep');
  assert.equal(byId.get(2).action, 'move');
  assert.equal(byId.get(2).toGroup, '动作');
  assert.equal(byId.get(2).isNewGroup, false);
  assert.equal(byId.get(3).action, 'move');
  assert.equal(byId.get(3).isNewGroup, true); // 不在现有分组名里
  assert.equal(byId.get(4).action, 'keep');
  assert.equal(byId.get(4).missing, true); // 目标=本组，不算有效移出
  assert.equal(byId.get(5).action, 'keep');
  assert.equal(byId.get(5).missing, true);

  const newById = new Map(p.newGames.map((m) => [m.appid, m]));
  assert.equal(newById.get(10).action, 'add');
  assert.equal(newById.get(11).action, 'skip');
  assert.equal(newById.get(12).action, 'skip');
  assert.equal(newById.get(12).missing, true);
});

test('parseDescribePayload: 只接受目标分组，带代码块也能解析', () => {
  const text = '```json\n' + JSON.stringify({ groups: [
    { name: '动作', description: '以 Roguelike 动作游戏为主。' },
    { name: '动作', description: '重复项忽略' },
    { name: '别的组', description: '不在目标里' },
    { name: '休闲', description: '  ' },
  ] }) + '\n```';
  const m = parseDescribePayload(text, ['动作', '休闲']);
  assert.equal(m.size, 1);
  assert.equal(m.get('动作'), '以 Roguelike 动作游戏为主。');
  assert.throws(() => parseDescribePayload('{"foo":1}', ['动作']), /groups/);
});

test('statsDescription: 无大模型时按常见类型/标签生成概括', () => {
  const db = {
    metaCache: {
      1: { genres: ['动作', '独立'], tags: ['Roguelike', 'Action Roguelike'] },
      2: { genres: ['动作'], tags: ['Roguelike', 'Hack and Slash'] },
      3: { genres: ['动作'], tags: [] },
    },
  };
  const d = statsDescription(db, [1, 2, 3]);
  assert.match(d, /共 3 款游戏（3 款有标签资料）/);
  assert.match(d, /主要类型：动作/);
  assert.match(d, /常见标签：Roguelike/);
  assert.match(statsDescription(db, [99]), /暂时没有足够/);
});

test('buildAnalyzeUserPrompt: 带上预期、组内游戏、其他分组、新游戏与资料', () => {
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
    target: { name: '混合组', appids: [1, 2] },
    targetDesc: '目前什么都放',
    otherGroups: [{ name: '动作', appids: [3] }],
    newGames: [3],
    expectation: '只收动作类游戏',
  });
  assert.match(user, /名称：混合组（共 2 款已拥有游戏）/);
  assert.match(user, /现有分类描述：目前什么都放/);
  assert.match(user, /appid=1 \| 名称=Alpha \| 时长=2\.0h \| 类型=动作 \| 标签=Roguelike/);
  assert.match(user, /【其他现有分组】[\s\S]*- 动作（1 款；示例：Gamma）/);
  assert.match(user, /【未分组的新游戏】[\s\S]*appid=3 \| 名称=Gamma/);
  assert.match(user, /【玩家的预期】\n只收动作类游戏/);
});

test('requestGroupDescriptions: 通过 OpenAI 兼容接口请求分类描述并解析', async () => {
  let seen = null;
  const server = http.createServer((req, res) => {
    let body = '';
    req.on('data', (c) => (body += c));
    req.on('end', () => {
      const parsed = JSON.parse(body);
      seen = { url: req.url, auth: req.headers.authorization, model: parsed.model, system: parsed.messages[0].content, user: parsed.messages[1].content };
      const content = JSON.stringify({ groups: [{ name: '动作', description: '以 Roguelike 动作游戏为主，不适合休闲种田。' }] });
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ choices: [{ message: { content } }] }));
    });
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  try {
    const port = server.address().port;
    const config = { engine: 'llm', llm: { baseUrl: `http://127.0.0.1:${port}/v1`, model: 'mock', apiKey: 'sk-x', temperature: 0.2 } };
    const db = {
      metaCache: {
        1: { genres: ['动作'], tags: ['Roguelike'], desc: '动作肉鸽' },
        2: { genres: ['动作'], tags: ['Hack and Slash'] },
      },
    };
    const map = await requestGroupDescriptions(config, db, [{ name: '动作', appids: [1, 2] }]);
    assert.equal(map.get('动作'), '以 Roguelike 动作游戏为主，不适合休闲种田。');
    assert.equal(seen.url, '/v1/chat/completions');
    assert.equal(seen.auth, 'Bearer sk-x');
    assert.match(seen.system, /分类描述/);
    assert.match(seen.user, /- 动作（2 款）：/);
    assert.match(seen.user, /类型：动作\/标签：Roguelike|标签：Roguelike/);
  } finally {
    server.close();
  }
});

test('describeGroupsJob: 可注入 db/config 与进度映射，只补缺失/过期描述且不落盘', async () => {
  const db = {
    games: { 1: { name: '动作一', playtime: 100 }, 2: { name: '休闲一', playtime: 50 } },
    groups: [
      { name: '动作', appids: [1] },
      { name: '休闲', appids: [2] },
      { name: '空组', appids: [99] },
    ],
    groupProfiles: {},
    metaCache: {
      1: { genres: ['动作'], tags: ['Roguelike'] },
      2: { genres: ['休闲'], tags: ['Cozy'] },
    },
    ignoredGames: {},
  };
  const config = { engine: 'rules', ignoreCollections: [] };
  const updates = [];
  const job = { update: (stage, pct, msg) => updates.push({ stage, pct, msg }), signal: { aborted: false } };
  const msg = await describeGroupsJob(job, { db, config, pct: (v) => 90 + Math.round((v / 100) * 9), persist: false });
  assert.match(msg, /已为 2 个分组生成分类描述（标签统计）/);
  assert.match(db.groupProfiles['动作'].description, /动作/);
  assert.match(db.groupProfiles['休闲'].description, /休闲/);
  assert.equal(db.groupProfiles['空组'], undefined, '没有已拥有成员的分组不生成描述');
  assert.equal(updates.at(-1).stage, 'desc');
  assert.equal(updates.at(-1).pct, 95, '内部进度 55 应映射到调用方区间（90 + 5）');

  // 描述已最新时不再重复生成
  const msg2 = await describeGroupsJob({ update() {}, signal: { aborted: false } }, { db, config, persist: false });
  assert.match(msg2, /都是最新/);
});

test('describeGroupsJob: 大模型描述按 8 组分批请求，资料抓取额度为 0 时不抓取并回报截断', async () => {
  const names = Array.from({ length: 9 }, (_, i) => `G${i + 1}`);
  let calls = 0;
  const server = http.createServer((req, res) => {
    let body = '';
    req.on('data', (c) => (body += c));
    req.on('end', () => {
      calls++;
      const content = JSON.stringify({ groups: names.map((n) => ({ name: n, description: `${n} 的分类描述` })) });
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ choices: [{ message: { content } }] }));
    });
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  try {
    const port = server.address().port;
    const db = { games: {}, groups: [], groupProfiles: {}, metaCache: {}, ignoredGames: {} };
    for (let i = 0; i < 9; i++) {
      const appid = i + 1;
      db.games[String(appid)] = { name: `Game ${appid}`, playtime: 10 };
      db.groups.push({ name: names[i], appids: [appid] });
      db.metaCache[String(appid)] = { genres: ['动作'], tags: ['Roguelike'], fetchedAt: Date.now() };
    }
    delete db.metaCache['1']; // 有一款资料缺失，但本轮额度为 0
    const config = {
      engine: 'llm',
      ignoreCollections: [],
      llm: { baseUrl: `http://127.0.0.1:${port}/v1`, model: 'mock', apiKey: 'sk-x', temperature: 0.2 },
    };
    let meta = null;
    const msg = await describeGroupsJob(
      { update() {}, signal: { aborted: false } },
      { db, config, persist: false, metaBudget: 0, onMeta: (m) => (meta = m) },
    );
    assert.equal(calls, 2, '9 个分组应按每批 8 个分两次请求');
    assert.match(msg, /已生成 9 个分组的分类描述/);
    assert.equal(Object.keys(db.groupProfiles).length, 9);
    assert.deepEqual(meta, { used: 0, truncated: true }, '额度为 0 且存在缺失资料时应回报截断、不发起抓取');
  } finally {
    server.close();
  }
});

test('runJob: 同一时间只跑一个任务，reject 抛 JOB_BUSY，reuse 返回当前任务', async () => {
  let release;
  const gate = new Promise((r) => (release = r));
  const a = runJob(
    't1',
    async () => {
      await gate;
      return 'A 完成';
    },
    { ifBusy: 'reject' },
  );
  assert.throws(
    () => runJob('t2', async () => 'B', { ifBusy: 'reject' }),
    (e) => e.code === 'JOB_BUSY',
  );
  const reuse = runJob('t3', async () => 'C', { ifBusy: 'reuse' });
  assert.equal(reuse.jobId, a.jobId);
  release();
  await new Promise((r) => setTimeout(r, 15));
  const done = getJob(a.jobId);
  assert.equal(done.done, true);
  assert.equal(done.error, null);
  assert.equal(done.message, 'A 完成');

  const b = runJob('t4', async () => 'B 完成', { ifBusy: 'reject' });
  await new Promise((r) => setTimeout(r, 15));
  assert.equal(getJob(b.jobId).message, 'B 完成');

  const bad = runJob('t5', async () => {
    const e = new Error('出错了');
    e.code = 'BOOM';
    throw e;
  });
  await new Promise((r) => setTimeout(r, 15));
  const failed = getJob(bad.jobId);
  assert.equal(failed.done, true);
  assert.equal(failed.error, '出错了');
  assert.equal(failed.code, 'BOOM');
});

test('buildOverview: 家庭共享游戏保留 family 标记，计入分组与未分组列表', () => {
  const db = {
    games: {
      1: { name: 'OwnGame', playtime: 10 },
      2: { name: 'FamilyGame', playtime: 5, family: true },
      3: { name: 'FamilyNew', playtime: 0, family: true },
    },
    groups: [{ name: '动作', appids: [1, 2] }],
    groupProfiles: {},
    ignoredGames: {},
  };
  const ov = buildOverview(db, { ignoreCollections: [] });
  assert.equal(ov.totalOwned, 3);
  assert.equal(ov.groupedCount, 2);
  assert.deepEqual(ov.groups[0].games.map((g) => [g.name, g.family]), [['OwnGame', false], ['FamilyGame', true]]);
  assert.deepEqual(ov.ungrouped.map((g) => [g.name, g.family]), [['FamilyNew', true]]);
});

test('buildOverview: 已移除/失效残留条目按名称缓存展示，重复 appid 去重、无名称排最后', () => {
  const db = {
    games: { 1: { name: 'OwnGame', playtime: 10 }, 2: { name: 'OwnGame2', playtime: 5 } },
    groups: [
      { name: '动作', appids: [1, 500, 300, 300, 900] },
      { name: '休闲', appids: [2, 300, 600] },
    ],
    removedNames: {
      500: { appid: 500, name: 'Zeta Removed' },
      300: { appid: 300, name: 'Alpha Removed' },
    },
    groupProfiles: {},
    ignoredGames: {},
  };
  const ov = buildOverview(db, { ignoreCollections: [] });
  const act = ov.groups[0];
  assert.equal(act.count, 1);
  assert.equal(act.removedCount, 3); // 500、300、900，重复的 300 只算一次
  assert.deepEqual(act.removed, [
    { appid: 300, name: 'Alpha Removed' },
    { appid: 500, name: 'Zeta Removed' },
    { appid: 900, name: '' },
  ]);
  assert.deepEqual(ov.groups[1].removed, [
    { appid: 300, name: 'Alpha Removed' },
    { appid: 600, name: '' },
  ]);
  assert.equal(ov.removedTotal, 4); // 跨组去重：300、500、600、900
});

test('buildOverview: 分组卡片按名称排序，不依赖 db.groups 的原始顺序', () => {
  const real = [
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
  const db = {
    games: { 1: { name: 'A', playtime: 1 }, 2: { name: 'B', playtime: 2 } },
    groups: [...real.slice(5), ...real.slice(0, 5)].map((name, i) => ({ name, appids: [1] })),
    groupProfiles: {},
    ignoredGames: {},
  };
  const ov = buildOverview(db, { ignoreCollections: [] });
  assert.deepEqual(
    ov.groups.map((g) => g.name),
    [
      '~Humble Pile',
      '2-Player Adventure',
      'Action Adventure',
      "ASSASSIN'S CREED",
      'Cozy & Party',
      'Metroidvania',
      'Musou / Hack & Slash',
      'Puzzle Gems',
      'Roguelite',
      'Simulation',
      'Strategy & Sim',
      'Survival & Crafting',
      'Tools',
    ],
  );

  // 中文分组按拼音：动作(d) < 解谜(j) < 休闲(x)
  const dbZh = {
    games: { 1: { name: 'A', playtime: 1 } },
    groups: [
      { name: '休闲', appids: [1] },
      { name: '解谜', appids: [1] },
      { name: '动作', appids: [1] },
    ],
    groupProfiles: {},
    ignoredGames: {},
  };
  const ovZh = buildOverview(dbZh, { ignoreCollections: [] });
  assert.deepEqual(ovZh.groups.map((g) => g.name), ['动作', '解谜', '休闲']);
});

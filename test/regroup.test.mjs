import test from 'node:test';
import assert from 'node:assert/strict';
import {
  REGROUP_DESIGN_SYSTEM_PROMPT,
  REGROUP_ASSIGN_SYSTEM_PROMPT,
  REGROUP_EXTRA_GROUPS_SYSTEM_PROMPT,
  parseDesignPayload,
  validateDesign,
  parseAssignmentsPayload,
  buildRegroupDesignPrompt,
  generateRegroupPlanData,
  librarySignature,
  libraryForRegroup,
} from '../server/regroup.js';

function makeDb() {
  return {
    games: {
      1: { name: 'Alpha Action', playtime: 600 },
      2: { name: 'Beta Action', playtime: 500 },
      3: { name: 'Gamma Puzzle', playtime: 400 },
      4: { name: 'Delta Puzzle', playtime: 300 },
      5: { name: 'Epsilon Puzzle', playtime: 200 },
      6: { name: 'Zeta Horror', playtime: 100 },
      7: { name: 'Ignored One', playtime: 50 },
    },
    ignoredGames: { 7: { appid: 7, name: 'Ignored One' } },
    groups: [
      { name: 'Action', appids: [1] },
      { name: 'Old', appids: [2] },
    ],
    metaCache: {
      1: { genres: ['动作'], tags: ['Action Roguelike', 'Hack and Slash'] },
      2: { genres: ['动作'], tags: ['Action Roguelike', 'Co-op'] },
      3: { genres: ['休闲'], tags: ['Puzzle', 'Relaxing'] },
      4: { genres: ['休闲'], tags: ['Puzzle', 'Logic'] },
      5: { genres: ['休闲'], tags: ['Puzzle', 'Brain Teaser'] },
      6: { genres: ['动作'], tags: ['Horror', 'Survival Horror'] },
    },
  };
}

function makeConfig() {
  return {
    steamId64: '76561198012345678',
    engine: 'llm',
    ignoreCollections: ['收藏夹', '已隐藏'],
    llm: { baseUrl: 'http://fake/v1', model: 'fake-model', extraRules: '' },
    regroup: { rules: '', batchSize: 24, metaBudget: 80 },
  };
}

const LIVE = {
  managed: [
    { id: 'uc-a', name: 'Action', appids: [1] },
    { id: 'uc-old', name: 'Old', appids: [2] },
  ],
  baseSig: 'base-sig-1',
};

test('parseDesignPayload: 容忍代码块，去引号/重名/空名，缺 groups 抛错', () => {
  const r = parseDesignPayload(
    '好的：\n```json\n{"groups":[' +
      '{"name":"「Action」","description":" 动作 "},' +
      '{"name":"Action","description":"重复忽略"},' +
      '{"name":"  ","description":"空名"},' +
      '{"name":"Puzzle","desc":"解谜"}]}\n```',
  );
  assert.deepEqual(r.groups, [
    { name: 'Action', description: '动作' },
    { name: 'Puzzle', description: '解谜' },
  ]);
  assert.throws(() => parseDesignPayload('{"foo":1}'), /groups/);
  assert.throws(() => parseDesignPayload('not json'), /解析/);
});

test('validateDesign: 命名规律校验、规则明确点名可豁免、保留分组冲突与组数限制', () => {
  const naming = ['Action', 'Puzzle Gems']; // 英文 Title Case 风格
  const base = { namingNames: naming, preserveNames: ['收藏夹'], minGroups: 2, maxGroups: 30 };
  assert.deepEqual(
    validateDesign({ ...base, groups: [{ name: 'Horror' }, { name: 'Strategy' }], rules: '' }),
    [],
  );
  const bad = validateDesign({
    ...base,
    groups: [{ name: '动作' }, { name: 'Puzzle Gems' }],
    rules: '',
  });
  assert.equal(bad.length, 1);
  assert.match(bad[0], /均为英文/);
  // 规则明确写了「动作」这个组名 → 不受现有命名规律约束
  assert.deepEqual(
    validateDesign({
      ...base,
      groups: [{ name: '动作' }, { name: 'Puzzle Gems' }],
      rules: '按中文主题分组，固定分为：动作、解谜',
    }),
    [],
  );
  assert.match(
    validateDesign({ ...base, groups: [{ name: 'Action' }], rules: '', minGroups: 2 }).join(),
    /分组太少/,
  );
  assert.match(
    validateDesign({ ...base, groups: [{ name: 'Action' }, { name: '收藏夹' }], rules: '' }).join(),
    /忽略名单/,
  );
  assert.deepEqual(
    validateDesign({ ...base, groups: [], rules: '', minGroups: 0 }).length,
    0,
  );
});

test('parseAssignmentsPayload: 必须组名之一，未知组名按未归类单列，缺漏可发现', () => {
  const r = parseAssignmentsPayload(
    '```json\n{"assignments":[' +
      '{"appid":1,"group":"Action","reason":" 动作 "},' +
      '{"appid":2,"group":"Unknown","reason":"模型自造组名"},' +
      '{"appid":3,"group":"","reason":"没有合适的组"},' +
      '{"appid":999,"group":"Action"}' +
      ']}\n```',
    { appids: [1, 2, 3, 4], groupNames: ['Action', 'Puzzle'] },
  );
  assert.equal(r.assignments.get(1).group, 'Action');
  assert.equal(r.assignments.get(1).reason, '动作');
  assert.equal(r.assignments.get(2).group, '');
  assert.deepEqual(r.invalidGroups, [{ appid: 2, group: 'Unknown' }]);
  assert.equal(r.assignments.get(3).group, '');
  assert.deepEqual(r.missing, [4]);
  assert.equal(r.assignments.has(999), false);
  assert.throws(() => parseAssignmentsPayload('{"x":1}', { appids: [1], groupNames: [] }), /assignments/);
});

test('buildRegroupDesignPrompt: 包含规则、命名规律、库存统计、游戏名单与额外偏好', () => {
  const db = makeDb();
  const config = makeConfig();
  config.llm.extraRules = '不要设杂项组';
  const library = libraryForRegroup(db);
  assert.equal(library.length, 6); // 忽略的 7 不参与
  const text = buildRegroupDesignPrompt({
    db,
    config,
    rules: '按核心玩法分 6–10 组',
    library,
    namingNames: ['Action', 'Old'],
  });
  assert.match(text, /【用户的分组规则】\n按核心玩法分 6–10 组/);
  assert.match(text, /【现有分组命名规律】/);
  assert.match(text, /共 6 款游戏/);
  assert.match(text, /类型统计：动作 3、休闲 3/);
  assert.match(text, /Roguelike|Puzzle/);
  assert.match(text, /Zeta Horror/);
  assert.match(text, /【补充偏好】\n不要设杂项组/);
  assert.ok(text.indexOf('【全部游戏名称】') > 0);
  assert.ok(librarySignature(db).length === 12);
});

test('generateRegroupPlanData: 设计→分批归类→未归类补充分组→完整方案与统计', async () => {
  const db = makeDb();
  const config = makeConfig();
  const calls = [];
  const fakeChat = async (_llm, { system, user }) => {
    calls.push({ system, user });
    if (system === REGROUP_DESIGN_SYSTEM_PROMPT) {
      return '```json\n{"groups":[{"name":"Action","description":"动作类"},{"name":"Puzzle","description":"解谜类"}]}\n```';
    }
    if (system === REGROUP_EXTRA_GROUPS_SYSTEM_PROMPT) {
      return JSON.stringify({ groups: [{ name: 'Horror', description: '恐怖生存' }] });
    }
    if (system === REGROUP_ASSIGN_SYSTEM_PROMPT) {
      const ids = [...new Set([...user.matchAll(/appid=(\d+)/g)].map((m) => Number(m[1])))];
      const hasHorror = user.includes('- Horror');
      const groupOf = (id) => {
        if (id === 1 || id === 2) return 'Action';
        if (id === 3 || id === 4 || id === 5) return 'Puzzle';
        return hasHorror ? 'Horror' : '';
      };
      return JSON.stringify({
        assignments: ids.map((id) => ({
          appid: id,
          group: groupOf(id),
          reason: id === 6 ? '恐怖生存' : '同类玩法',
        })),
      });
    }
    throw new Error('unexpected system prompt');
  };

  const plan = await generateRegroupPlanData({
    config,
    db,
    rules: '按主要玩法分组；每款游戏只进一个组。',
    liveState: LIVE,
    callChatFn: fakeChat,
  });

  assert.equal(plan.engine, 'llm');
  assert.equal(plan.baseSig, 'base-sig-1');
  assert.equal(plan.librarySig, librarySignature(db));
  assert.deepEqual(plan.groups.map((g) => g.name), ['Action', 'Horror', 'Puzzle']);
  assert.deepEqual(plan.groups.map((g) => g.count), [2, 1, 3]);
  assert.deepEqual(plan.groups.flatMap((g) => g.members.map((m) => m.appid)).sort((a, b) => a - b), [1, 2, 3, 4, 5, 6]);
  assert.equal(plan.stats.totalGames, 6);
  assert.equal(plan.stats.groupCount, 3);
  assert.deepEqual(plan.stats.reusedGroups, ['Action']);
  assert.deepEqual(plan.stats.createdGroups.sort(), ['Horror', 'Puzzle']);
  assert.deepEqual(plan.stats.deletedGroups, ['Old']);
  assert.deepEqual(plan.stats.extraGroups, ['Horror']);
  assert.equal(plan.warnings.length, 0);
  assert.equal(plan.groups[1].description, '恐怖生存');
  assert.ok(plan.groups[0].members.every((m) => m.reason));
  assert.equal(plan.groups.flatMap((g) => g.members).some((m) => m.appid === 7), false);

  // 3 次模型调用：设计 1 次 + 初次归类 1 次 + 未归类游戏补充分组 1 次 + 用补充分组重新归类 1 次 = 4 次
  assert.equal(calls.filter((c) => c.system === REGROUP_DESIGN_SYSTEM_PROMPT).length, 1);
  assert.equal(calls.filter((c) => c.system === REGROUP_EXTRA_GROUPS_SYSTEM_PROMPT).length, 1);
  assert.equal(calls.filter((c) => c.system === REGROUP_ASSIGN_SYSTEM_PROMPT).length, 2);
  // 设计 prompt 带上了规则与命名规律；最后一次归类要求带上了 Horror 组
  assert.match(calls[0].user, /按主要玩法分组/);
  assert.match(calls[0].user, /【现有分组命名规律】/);
  assert.match(calls.at(-1).user, /- Horror：恐怖生存/);
  assert.match(calls[1].user, /Action：动作类/);
});

test('generateRegroupPlanData: 组名违反命名规律时带问题重问一次', async () => {
  const db = makeDb();
  const config = makeConfig();
  const designUsers = [];
  let designN = 0;
  const fakeChat = async (_llm, { system, user }) => {
    if (system === REGROUP_DESIGN_SYSTEM_PROMPT) {
      designUsers.push(user);
      designN++;
      return designN === 1
        ? JSON.stringify({ groups: [{ name: '动作' }, { name: '解谜' }] })
        : JSON.stringify({ groups: [{ name: 'Action', description: '动作' }, { name: 'Puzzle', description: '解谜' }] });
    }
    if (system === REGROUP_ASSIGN_SYSTEM_PROMPT) {
      const ids = [...new Set([...user.matchAll(/appid=(\d+)/g)].map((m) => Number(m[1])))];
      return JSON.stringify({
        assignments: ids.map((id) => ({ appid: id, group: id <= 2 ? 'Action' : id === 6 ? 'Action' : 'Puzzle' })),
      });
    }
    throw new Error('unexpected');
  };
  const plan = await generateRegroupPlanData({
    config,
    db,
    rules: '按玩法分组',
    liveState: LIVE,
    callChatFn: fakeChat,
  });
  assert.equal(designN, 2);
  assert.match(designUsers[0], /请按系统要求设计分组方案/);
  assert.match(designUsers[1], /【上一轮的问题，请修正】/);
  assert.match(designUsers[1], /均为英文/);
  assert.deepEqual(plan.groups.map((g) => g.name), ['Action', 'Puzzle']);
  assert.equal(plan.warnings.length, 0);
});

test('generateRegroupPlanData: 补充分组返回空、强制归类仍留空时兜底到第一组并提示', async () => {
  const db = makeDb();
  const config = makeConfig();
  let forceAttempts = 0;
  const fakeChat = async (_llm, { system, user }) => {
    if (system === REGROUP_DESIGN_SYSTEM_PROMPT) {
      return JSON.stringify({ groups: [{ name: 'Action' }, { name: 'Puzzle' }] });
    }
    if (system === REGROUP_EXTRA_GROUPS_SYSTEM_PROMPT) return JSON.stringify({ groups: [] });
    if (system === REGROUP_ASSIGN_SYSTEM_PROMPT) {
      const ids = [...new Set([...user.matchAll(/appid=(\d+)/g)].map((m) => Number(m[1])))];
      if (user.includes('不允许留空')) {
        forceAttempts++;
        return JSON.stringify({ assignments: ids.map((id) => ({ appid: id, group: '', reason: '判断不了' })) });
      }
      return JSON.stringify({
        assignments: ids.map((id) => ({ appid: id, group: id <= 2 ? 'Action' : id === 6 ? '' : 'Puzzle' })),
      });
    }
    throw new Error('unexpected');
  };
  const plan = await generateRegroupPlanData({
    config,
    db,
    rules: '按玩法分组',
    liveState: LIVE,
    callChatFn: fakeChat,
  });
  assert.ok(forceAttempts >= 1);
  const action = plan.groups.find((g) => g.name === 'Action');
  assert.ok(action.members.some((m) => m.appid === 6));
  assert.ok(plan.warnings.some((w) => /无法判断归属/.test(w)));
  assert.equal(plan.stats.groupCount, 2);
});

test('parseAssignmentsPayload: 方案组名带编号前缀时，模型漏写前缀仍能对应到方案组', () => {
  const r = parseAssignmentsPayload(
    JSON.stringify({
      assignments: [
        { appid: 1, group: 'Action', reason: 'x' },
        { appid: 2, group: '02 | Puzzle', reason: 'y' },
        { appid: 3, group: 'Unknown', reason: 'z' },
      ],
    }),
    { appids: [1, 2, 3], groupNames: ['01 | Action', '02 | Puzzle'] },
  );
  assert.equal(r.assignments.get(1).group, '01 | Action');
  assert.equal(r.assignments.get(2).group, '02 | Puzzle');
  assert.equal(r.assignments.get(3).group, '');
  assert.deepEqual(r.invalidGroups, [{ appid: 3, group: 'Unknown' }]);
});

test('generateRegroupPlanData: 现有分组带编号前缀时整套方案统一编号，模型漏写前缀也能归类', async () => {
  const db = makeDb();
  db.groups = [
    { name: '05 | Action Adventure', appids: [1] },
    { name: '09 | Strategy & Sim', appids: [2] },
  ];
  const config = makeConfig();
  const assignCalls = [];
  const fakeChat = async (_llm, { system, user }) => {
    if (system === REGROUP_DESIGN_SYSTEM_PROMPT) {
      return JSON.stringify({
        groups: [
          { name: 'Action', description: '动作类' },
          { name: 'Puzzle', description: '解谜类' },
        ],
      });
    }
    if (system === REGROUP_ASSIGN_SYSTEM_PROMPT) {
      assignCalls.push(user);
      const ids = [...new Set([...user.matchAll(/appid=(\d+)/g)].map((m) => Number(m[1])))];
      return JSON.stringify({
        assignments: ids.map((id) => ({
          appid: id,
          group: id <= 2 || id === 6 ? 'Action' : 'Puzzle', // 故意不写编号前缀
          reason: '同类玩法',
        })),
      });
    }
    if (system === REGROUP_EXTRA_GROUPS_SYSTEM_PROMPT) return JSON.stringify({ groups: [] });
    throw new Error('unexpected system prompt');
  };
  const plan = await generateRegroupPlanData({
    config,
    db,
    rules: '按主要玩法分组',
    liveState: {
      managed: [
        { id: 'uc-1', name: '05 | Action Adventure', appids: [1] },
        { id: 'uc-2', name: '09 | Strategy & Sim', appids: [2] },
      ],
      baseSig: 'sig-num',
    },
    callChatFn: fakeChat,
  });
  assert.deepEqual(plan.groups.map((g) => g.name), ['01 | Action', '02 | Puzzle']);
  assert.match(assignCalls[0], /- 01 \| Action：动作类/);
  const byName = new Map(plan.groups.map((g) => [g.name, g]));
  assert.deepEqual(byName.get('01 | Action').members.map((m) => m.appid).sort((a, b) => a - b), [1, 2, 6]);
  assert.deepEqual(byName.get('02 | Puzzle').members.map((m) => m.appid).sort((a, b) => a - b), [3, 4, 5]);
});

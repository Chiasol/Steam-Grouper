import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const ROOT = fs.mkdtempSync(path.join(os.tmpdir(), 'sg-apply-'));
const DATA = path.join(ROOT, 'data');
const STEAM = path.join(ROOT, 'Steam');
const ACCOUNT = '52079950';
const STEAM_ID = '76561198012345678';
const CLOUD = path.join(STEAM, 'userdata', ACCOUNT, 'config', 'cloudstorage');
fs.mkdirSync(DATA, { recursive: true });
fs.mkdirSync(CLOUD, { recursive: true });
process.env.SG_DATA_DIR = DATA;
process.env.SG_STEAM_PATH = STEAM;
process.env.SG_ALLOW_STEAM_RUNNING = '1';

function collPair(id, name, added, version = 1) {
  const key = `user-collections.${id}`;
  return [
    key,
    {
      key,
      timestamp: 100,
      value: JSON.stringify({ id, name, added, removed: [] }),
      version: String(version),
      conflictResolutionMethod: 'custom',
      strMethodId: 'union-collections',
    },
  ];
}

fs.writeFileSync(
  path.join(CLOUD, 'cloud-storage-namespace-1.json'),
  JSON.stringify([
    collPair('favorite', '收藏夹', [999], 1),
    collPair('uc-g1', 'G1', [1, 2], 2),
    collPair('uc-g2', 'G2', [3], 3),
  ]),
);
fs.writeFileSync(path.join(CLOUD, 'cloud-storage-namespace-1.modified.json'), '[]');
fs.writeFileSync(path.join(CLOUD, 'cloud-storages-namespaces.json'), '[]'); // 故意错名，不应被读
fs.writeFileSync(path.join(CLOUD, 'cloud-storage-namespaces.json'), JSON.stringify([[1, '10']]));

const now = '2026-12-19T00:00:00.000Z';
fs.writeFileSync(
  path.join(DATA, 'config.json'),
  JSON.stringify({
    steamId64: STEAM_ID,
    steamApiKey: 'test-key',
    engine: 'llm',
    llm: { baseUrl: 'http://127.0.0.1:1/v1', model: 'fake-model', apiKey: '', extraRules: '' },
    ignoreCollections: ['收藏夹', '已隐藏'],
    scan: { groupedPerRun: 20, batchSize: 20, metaPerRun: 36 },
    regroup: { rules: '', batchSize: 24, metaBudget: 80 },
  }),
);

const sugg = (appid, name, mode, group, isNewGroup = false) => ({
  appid,
  name,
  mode,
  group,
  isNewGroup,
  confidence: 'high',
  reason: '测试建议',
  engine: 'llm',
  createdAt: now,
});
fs.writeFileSync(
  path.join(DATA, 'db.json'),
  JSON.stringify({
    version: 1,
    games: {
      1: { name: 'Alpha', playtime: 600 },
      2: { name: 'Beta', playtime: 500 },
      3: { name: 'Gamma', playtime: 400 },
      4: { name: 'Delta', playtime: 300 },
      5: { name: 'Epsilon', playtime: 200 },
    },
    groups: [
      { name: 'G1', appids: [1, 2] },
      { name: 'G2', appids: [3] },
    ],
    lastScanAt: now,
    suggestions: {
      1: sugg(1, 'Alpha', 'grouped', 'G2'),
      2: sugg(2, 'Beta', 'grouped', 'G1'),
      4: sugg(4, 'Delta', 'new', 'G2'),
      5: sugg(5, 'Epsilon', 'new', 'Fresh', true),
    },
    suggestedOnce: {},
    ignoredGames: {},
    metaCache: {
      1: { genres: ['动作'], tags: ['Action'] },
      2: { genres: ['动作'], tags: ['Action'] },
      3: { genres: ['休闲'], tags: ['Puzzle'] },
      4: { genres: ['休闲'], tags: ['Puzzle'] },
      5: { genres: ['休闲'], tags: ['Puzzle'] },
    },
    groupProfiles: {},
    runs: [],
    warnings: [],
  }),
);

const applyMod = await import('../server/apply.js');
const regroupMod = await import('../server/regroup.js');
const writeMod = await import('../server/steam-write.js');
const storeMod = await import('../server/store.js');
const fmtMod = await import('../server/collection-format.js');
const { BACKUP_FILES } = await import('../server/backups.js');

after(() => {
  try {
    fs.rmSync(ROOT, { recursive: true, force: true });
  } catch {}
});

function steamCollections() {
  const pairs = fmtMod.parseNamespacePairs(
    fs.readFileSync(path.join(CLOUD, BACKUP_FILES.main), 'utf8'),
  );
  return fmtMod
    .extractEditableCollections(pairs)
    .map((c) => `${c.name}:${c.appids.join(',')}`)
    .sort();
}

function backupCount() {
  return writeMod.listSteamBackups().length;
}

test('buildSuggestionOps: 新游戏加入、换组移出原组、保留只归档、缺少建议单列', () => {
  const pendingNew = [{ appid: 4, name: 'Delta' }, { appid: 5, name: 'Epsilon' }];
  const pendingGrouped = [
    { appid: 1, name: 'Alpha', currentGroups: ['G1'] },
    { appid: 2, name: 'Beta', currentGroups: ['G1'] },
    { appid: 3, name: 'Gamma', currentGroups: ['G2'] },
  ];
  const suggestions = {
    1: { mode: 'grouped', group: 'G2' },
    2: { mode: 'grouped', group: 'G1' },
    4: { mode: 'new', group: 'G2' },
    5: { mode: 'new', group: 'Fresh', isNewGroup: true },
  };
  const r = applyMod.buildSuggestionOps({ pendingNew, pendingGrouped, suggestions, scope: 'grouped' });
  assert.deepEqual(r.ops, [
    { appid: 1, name: 'Alpha', type: 'move', toGroup: 'G2', fromGroups: ['G1'] },
  ]);
  assert.deepEqual(r.keeps, [{ appid: 2, name: 'Beta', group: 'G1' }]);
  assert.deepEqual(r.missingSuggestion, [{ appid: 3, name: 'Gamma' }]);

  const r2 = applyMod.buildSuggestionOps({ pendingNew, pendingGrouped, suggestions, appids: [4] });
  assert.deepEqual(r2.ops, [
    { appid: 4, name: 'Delta', type: 'add', toGroup: 'G2', fromGroups: [] },
  ]);
  assert.throws(() => applyMod.buildSuggestionOps({ pendingNew, pendingGrouped, suggestions }), /没有指定/);
});

test('applySuggestions: 单条新游戏入组 → 新建分组 → 保留归档 → 换组移出原组', async () => {
  // 1) 单条：Delta 新游戏加入现有 G2
  const r1 = await applyMod.applySuggestions({ appids: [4] });
  assert.equal(r1.ok, true);
  assert.match(r1.message, /1 款未分组游戏入组/);
  assert.equal(r1.summary.added, 1);
  assert.deepEqual(steamCollections(), ['G1:1,2', 'G2:3,4']);
  assert.equal(r1.state.stats.newCount, 1);
  assert.equal(backupCount(), 1);
  assert.ok(r1.summary.backupId);
  assert.deepEqual(r1.state.applies[0].added, 1);

  // 2) 整页新游戏：Epsilon → 自动新建 Fresh
  const r2 = await applyMod.applySuggestions({ scope: 'new' });
  assert.match(r2.message, /新建分组：Fresh/);
  assert.equal(r2.summary.added, 1);
  assert.deepEqual(r2.summary.createdGroups, ['Fresh']);
  assert.deepEqual(steamCollections(), ['Fresh:5', 'G1:1,2', 'G2:3,4']);
  assert.equal(r2.state.stats.newCount, 0);
  assert.deepEqual(r2.state.pendingNew, []);
  assert.equal(backupCount(), 2);

  // 3)「保留当前分组」建议：不写 Steam、不产生备份，只归档
  const before3 = steamCollections();
  const r3 = await applyMod.applySuggestions({ appids: [2] });
  assert.match(r3.message, /保留当前分组/);
  assert.equal(r3.summary.kept, 1);
  assert.equal(r3.summary.backupId, '');
  assert.deepEqual(steamCollections(), before3);
  assert.equal(backupCount(), 2);
  assert.ok(r3.state.pendingGrouped.every((g) => g.appid !== 2));
  assert.ok(r3.state.pendingGrouped.some((g) => g.appid === 1));

  // 4) 换组：Alpha 从 G1 移到 G2
  const r4 = await applyMod.applySuggestions({ appids: [1] });
  assert.match(r4.message, /1 款换组/);
  assert.deepEqual(steamCollections(), ['Fresh:5', 'G1:2', 'G2:1,3,4']);
  assert.equal(backupCount(), 3);
  assert.deepEqual(r4.state.pendingGrouped.map((g) => g.appid), [3]); // 只剩没有建议的 Gamma
  // 本地 db.suggestedOnce 与分组同步
  const db = storeMod.loadDb();
  assert.equal(db.groups.find((g) => g.name === 'G2').appids.join(','), '1,3,4');
  assert.ok(db.suggestedOnce['1'] && db.suggestedOnce['2'] && db.suggestedOnce['4'] && db.suggestedOnce['5']);

  // 错误情况
  await assert.rejects(() => applyMod.applySuggestions({ appids: [999] }), (e) => e.code === 'NOT_PENDING');
  await assert.rejects(() => applyMod.applySuggestions({ appids: [3] }), (e) => e.code === 'NO_SUGGESTION');
  await assert.rejects(() => applyMod.applySuggestions({}), (e) => e.code === 'BAD_REQUEST');
});

test('saveRegroupRules / discard: 规则保存与校验、放弃方案', () => {
  const state = regroupMod.saveRegroupRules('  按玩法分组，控制在 8 组内  ');
  assert.equal(state.config.regroup.rules, '按玩法分组，控制在 8 组内');
  assert.equal(storeMod.loadConfig().regroup.rules, '按玩法分组，控制在 8 组内');
  assert.throws(() => regroupMod.saveRegroupRules('   '), (e) => e.code === 'NEED_RULES');

  const db = storeMod.loadDb();
  db.regroupPlan = { id: 'p1', groups: [] };
  storeMod.saveDb(db);
  const r = regroupMod.discardRegroupPlan();
  assert.equal(r.ok, true);
  assert.equal(storeMod.loadDb().regroupPlan, null);
});

test('applyRegroupPlan: 按规则重置现有分组并归档全部游戏，旧分组写成墓碑；baseSig 过期拒绝', async () => {
  const config = storeMod.loadConfig();
  const db0 = storeMod.loadDb();
  const live = writeMod.readManagedCollections({ steamId64: STEAM_ID, preserveNames: config.ignoreCollections });
  const fakeChat = async (_llm, { system, user }) => {
    if (system === regroupMod.REGROUP_DESIGN_SYSTEM_PROMPT) {
      return JSON.stringify({
        groups: [
          { name: 'Action', description: '动作玩法' },
          { name: 'Puzzle', description: '解谜玩法' },
        ],
      });
    }
    if (system === regroupMod.REGROUP_ASSIGN_SYSTEM_PROMPT) {
      const ids = [...new Set([...user.matchAll(/appid=(\d+)/g)].map((m) => Number(m[1])))];
      return JSON.stringify({
        assignments: ids.map((id) => ({ appid: id, group: id <= 2 ? 'Action' : 'Puzzle', reason: '同类' })),
      });
    }
    throw new Error('unexpected');
  };
  const plan = await regroupMod.generateRegroupPlanData({
    config,
    db: db0,
    rules: config.regroup.rules,
    liveState: live,
    callChatFn: fakeChat,
  });
  assert.deepEqual(plan.groups.map((g) => g.name), ['Action', 'Puzzle']);
  assert.deepEqual(plan.stats.deletedGroups.sort(), ['Fresh', 'G1', 'G2']);

  // 先测试过期 baseSig 被拒绝，且不改动文件
  const before = steamCollections();
  db0.regroupPlan = { ...plan, baseSig: 'stale-signature' };
  storeMod.saveDb(db0);
  await assert.rejects(
    () => regroupMod.applyRegroupPlan({ planId: plan.id }),
    (e) => e.code === 'STALE_PLAN',
  );
  assert.deepEqual(steamCollections(), before);

  // 正常写入
  db0.regroupPlan = plan;
  storeMod.saveDb(db0);
  const backupsBefore = backupCount();
  const res = await regroupMod.applyRegroupPlan({ planId: plan.id });
  assert.equal(res.ok, true);
  assert.equal(res.changed, true);
  assert.deepEqual(steamCollections(), ['Action:1,2', 'Puzzle:3,4,5']);
  assert.equal(backupCount(), backupsBefore + 1);
  assert.match(res.message, /2 个分组、5 款游戏/);

  const st = res.state;
  assert.equal(st.regroupPlan, null);
  assert.equal(st.stats.newCount, 0);
  assert.equal(st.stats.groupedPending, 0);
  assert.equal(st.stats.archived, 5);
  assert.deepEqual(st.overview.groups.map((g) => `${g.name}:${g.count}`), ['Action:2', 'Puzzle:3']);
  assert.equal(st.overview.groups[0].description, '动作玩法');
  assert.equal(st.overview.groups[0].descriptionStale, false);
  assert.equal(st.overview.ungroupedCount, 0);
  const db = storeMod.loadDb();
  assert.equal(db.suggestions && Object.keys(db.suggestions).length, 0);
  assert.equal(db.applies[0].kind, 'regroup');
  assert.equal(db.groups.length, 2);

  // 从最早的一份备份恢复（应回到初始 G1/G2）
  const backups = writeMod.listSteamBackups();
  const oldestId = backups[backups.length - 1].id;
  const restored = await regroupMod.restoreBackupToSteam({ backupId: oldestId });
  assert.equal(restored.ok, true);
  assert.deepEqual(steamCollections(), ['G1:1,2', 'G2:3']);
  const dbRestored = storeMod.loadDb();
  assert.equal(dbRestored.regroupPlan, null);
  assert.deepEqual(dbRestored.groups.map((g) => `${g.name}:${g.appids.join(',')}`), ['G1:1,2', 'G2:3']);
  assert.equal(dbRestored.applies[0].kind, 'restore');
  assert.match(restored.message, /恢复/);
});

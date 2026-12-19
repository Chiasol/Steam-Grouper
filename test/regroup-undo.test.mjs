import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const ROOT = fs.mkdtempSync(path.join(os.tmpdir(), 'sg-regroup-undo-'));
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
const ORIGINAL_PROFILES = {
  G1: { description: '原来的 G1 描述', descSource: 'llm', descAt: now, descSig: 'sig-g1', expectation: '只收动作为主', expectationAt: now },
  G2: { description: '原来的 G2 描述', descSource: 'llm', descAt: now, descSig: 'sig-g2', expectation: '', expectationAt: '' },
};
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
      4: sugg(4, 'Delta', 'new', 'G2'),
    },
    suggestedOnce: {},
    ignoredGames: {},
    metaCache: {},
    groupProfiles: ORIGINAL_PROFILES,
    runs: [],
    warnings: [],
  }),
);

const regroupMod = await import('../server/regroup.js');
const undoMod = await import('../server/undo.js');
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
  const pairs = fmtMod.parseNamespacePairs(fs.readFileSync(path.join(CLOUD, BACKUP_FILES.main), 'utf8'));
  return fmtMod
    .extractEditableCollections(pairs)
    .map((c) => `${c.name}:${c.appids.join(',')}`)
    .sort();
}

function savePlan(groups) {
  const db = storeMod.loadDb();
  const live = writeMod.readManagedCollections({ steamId64: STEAM_ID, preserveNames: ['收藏夹', '已隐藏'] });
  const plan = {
    id: 'plan-' + Math.random().toString(36).slice(2, 8),
    createdAt: now,
    rules: '测试规则：按玩法分两组',
    librarySig: regroupMod.librarySignature(db),
    baseSig: live.baseSig,
    groups,
    stats: {
      totalGames: groups.reduce((n, g) => n + g.members.length, 0),
      groupCount: groups.length,
      createdGroups: groups.map((g) => g.name),
      reusedGroups: [],
      deletedGroups: ['G1', 'G2'],
    },
  };
  db.regroupPlan = plan;
  storeMod.saveDb(db);
  return plan;
}

const PLAN_GROUPS = [
  { name: 'Action', description: '动作', members: [{ appid: 1, name: 'Alpha' }, { appid: 4, name: 'Delta' }] },
  { name: 'Puzzle', description: '解谜', members: [{ appid: 2, name: 'Beta' }, { appid: 3, name: 'Gamma' }] },
];

test('buildRegroupChanges：按重置前后对比出逐款 move / add / remove；未变的跳过', () => {
  const games = { 1: { name: 'Alpha' }, 2: { name: 'Beta' }, 3: { name: 'Gamma' }, 4: { name: 'Delta' } };
  const changes = regroupMod.buildRegroupChanges({
    before: [
      { name: 'G1', appids: [1, 2] },
      { name: 'G2', appids: [3] },
    ],
    desired: [
      { name: 'Action', appids: [1, 4] },
      { name: 'Puzzle', appids: [2, 3] },
    ],
    games,
  });
  assert.deepEqual(changes, [
    { appid: 1, name: 'Alpha', type: 'move', toGroup: 'Action', fromGroups: ['G1'] },
    { appid: 4, name: 'Delta', type: 'add', toGroup: 'Action', fromGroups: [] },
    { appid: 2, name: 'Beta', type: 'move', toGroup: 'Puzzle', fromGroups: ['G1'] },
    { appid: 3, name: 'Gamma', type: 'move', toGroup: 'Puzzle', fromGroups: ['G2'] },
  ]);
  // 完全一致：没有任何改动
  assert.deepEqual(
    regroupMod.buildRegroupChanges({ before: [{ name: 'G1', appids: [1] }], desired: [{ name: 'G1', appids: [1] }], games }),
    [],
  );
  // 只在旧分组的游戏被移出方案：type=remove，保留原分组列表供撤销放回
  const removed = regroupMod.buildRegroupChanges({
    before: [{ name: 'G1', appids: [1, 2] }],
    desired: [{ name: 'Solo', appids: [1] }],
    games,
  });
  assert.deepEqual(removed, [
    { appid: 1, name: 'Alpha', type: 'move', toGroup: 'Solo', fromGroups: ['G1'] },
    { appid: 2, name: 'Beta', type: 'remove', toGroup: '', fromGroups: ['G1'] },
  ]);
});

test('按规则重置写入：记录逐款改动与本地快照，「只撤销这次重置」还原分组与本地记录', async () => {
  const plan = savePlan(PLAN_GROUPS);
  const res = await regroupMod.applyRegroupPlan({ planId: plan.id });
  assert.equal(res.ok, true);
  assert.deepEqual(steamCollections(), ['Action:1,4', 'Puzzle:2,3']);

  const db = storeMod.loadDb();
  const entry = db.applies.find((a) => a.kind === 'regroup');
  assert.ok(entry);
  assert.ok(entry.backupId);
  assert.equal(entry.changes.length, 4);
  assert.deepEqual(
    entry.changes.map((c) => `${c.appid}:${c.type}`).sort(),
    ['1:move', '2:move', '3:move', '4:add'],
  );
  // 重置后本地记录同步：旧建议清空、所有游戏归档、描述换成方案里的
  assert.deepEqual(db.suggestions, {});
  assert.deepEqual(db.suggestedOnce, Object.fromEntries(['1', '2', '3', '4'].map((id) => [id, entry.at])));
  assert.equal(db.groupProfiles.Action.descSource, 'regroup');
  assert.equal(db.groupProfiles.G1, undefined);
  // 快照保留重置前的建议、首次审视与描述
  assert.equal(entry.localUndo.suggestions['1'].group, 'G2');
  assert.equal(entry.localUndo.suggestions['4'].group, 'G2');
  assert.deepEqual(entry.localUndo.suggestedOnce, {});
  assert.deepEqual(entry.localUndo.groupProfiles, ORIGINAL_PROFILES);

  // 前端状态：可单次撤销；备份指向这次重置；不透出 changes / localUndo
  const st = (await import('../server/state.js')).buildState();
  const va = st.applies.find((a) => a.id === entry.id);
  assert.equal(va.kind, 'regroup');
  assert.equal(va.canUndo, true);
  assert.equal('changes' in va, false);
  assert.equal('localUndo' in va, false);
  const bk = st.backups.find((b) => b.id === entry.backupId);
  assert.equal(bk.undoApplyId, entry.id);
  assert.equal(bk.undoApplyKind, 'regroup');
  assert.ok(st.estimate.scan && st.estimate.regroup);

  // 撤销这次重置：分组回到 G1/G2，方案新建的 Action/Puzzle 空组被删除
  const r = await undoMod.undoApply({ applyId: entry.id });
  assert.equal(r.ok, true);
  assert.deepEqual(steamCollections(), ['G1:1,2', 'G2:3']);
  assert.match(r.message, /已撤销这次按规则重置/);
  assert.equal(r.state.applies.find((a) => a.id === entry.id).canUndo, false);
  assert.equal(r.state.applies.find((a) => a.id === entry.id).undone.undoId, r.summary.undoId);

  // 本地记录还原：旧建议回到待办、首次审视与描述恢复
  const restored = storeMod.loadDb();
  assert.equal(restored.suggestions['1'].group, 'G2');
  assert.equal(restored.suggestions['4'].group, 'G2');
  assert.deepEqual(restored.suggestedOnce, {});
  assert.deepEqual(restored.groupProfiles, ORIGINAL_PROFILES);
  assert.ok(r.state.pendingNew.some((g) => g.appid === 4 && g.suggestion && g.suggestion.group === 'G2'));
  assert.ok(r.state.pendingGrouped.some((g) => g.appid === 1));

  // 同一次不能撤销两次
  await assert.rejects(() => undoMod.undoApply({ applyId: entry.id }), (e) => e.code === 'ALREADY_UNDONE');
});

test('按规则重置之后又做过恢复：不能再只撤销那次重置，只能整体回退', async () => {
  const plan = savePlan([
    { name: 'Action', description: '动作', members: [{ appid: 1, name: 'Alpha' }, { appid: 4, name: 'Delta' }] },
    { name: 'Puzzle', description: '解谜', members: [{ appid: 2, name: 'Beta' }, { appid: 3, name: 'Gamma' }] },
  ]);
  const res = await regroupMod.applyRegroupPlan({ planId: plan.id });
  assert.equal(res.ok, true);
  const entry = storeMod.loadDb().applies.find((a) => a.kind === 'regroup');
  const backupId = entry.backupId;
  assert.ok(backupId);

  // 之后做一次恢复备份（同一份重置前状态），产生更新的 restore 记录
  const restored = await regroupMod.restoreBackupToSteam({ backupId });
  assert.equal(restored.ok, true);
  await assert.rejects(
    () => undoMod.undoApply({ applyId: entry.id }),
    (e) => e.code === 'NOT_UNDOABLE',
  );
});

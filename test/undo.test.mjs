import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const ROOT = fs.mkdtempSync(path.join(os.tmpdir(), 'sg-undo-'));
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
    metaCache: {},
    groupProfiles: {},
    runs: [],
    warnings: [],
  }),
);

const applyMod = await import('../server/apply.js');
const undoMod = await import('../server/undo.js');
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
  const pairs = fmtMod.parseNamespacePairs(fs.readFileSync(path.join(CLOUD, BACKUP_FILES.main), 'utf8'));
  return fmtMod
    .extractEditableCollections(pairs)
    .map((c) => `${c.name}:${c.appids.join(',')}`)
    .sort();
}

test('只撤销一次采用：保留之后的采用，新建分组撤销后删除，对应建议回到待办', async () => {
  // X：Delta 新游戏加入 G2（备份 b1 = 初始状态）
  const rx = await applyMod.applySuggestions({ appids: [4] });
  assert.deepEqual(steamCollections(), ['G1:1,2', 'G2:3,4']);
  // Y：Alpha 从 G1 换到 G2（备份 b2 = X 之后的状态）
  const ry = await applyMod.applySuggestions({ appids: [1] });
  assert.deepEqual(steamCollections(), ['G1:2', 'G2:1,3,4']);

  const b1 = rx.summary.backupId;
  const b2 = ry.summary.backupId;
  assert.ok(b1 && b2 && b1 !== b2);

  const dbBefore = storeMod.loadDb();
  const eX = dbBefore.applies.find((a) => a.backupId === b1);
  const eY = dbBefore.applies.find((a) => a.backupId === b2);
  assert.ok(eX && eY);
  // 新记录保存了逐条改动与本地快照
  assert.deepEqual(eX.changes, [{ appid: 4, name: 'Delta', type: 'add', toGroup: 'G2', fromGroups: [] }]);
  assert.equal(Array.isArray(eX.localUndo), true);
  assert.equal(eX.localUndo[0].suggestion.group, 'G2');

  // 展示层：备份能定位到「只撤销这次」，且不把 changes/localUndo 下发到前端
  const st = storeMod.loadDb();
  const view = (await import('../server/state.js')).buildState();
  assert.equal(view.backups.find((b) => b.id === b1).undoApplyId, eX.id);
  assert.equal(view.backups.find((b) => b.id === b2).undoApplyId, eY.id);
  const vx = view.applies.find((a) => a.id === eX.id);
  assert.equal(vx.canUndo, true);
  assert.equal('changes' in vx, false);
  assert.equal('localUndo' in vx, false);
  assert.ok(st);

  // 把 X 模拟成旧版本记录（没有 changes/localUndo）：靠相邻备份 b1→b2 推断那次改动
  const legacyX = { ...eX };
  delete legacyX.changes;
  delete legacyX.localUndo;
  dbBefore.applies = dbBefore.applies.map((a) => (a.id === eX.id ? legacyX : a));
  storeMod.saveDb(dbBefore);

  // 撤销 X：Delta 移出 G2；Y 的换组（Alpha 在 G2）保持不动
  const r1 = await undoMod.undoApply({ applyId: eX.id });
  assert.equal(r1.ok, true);
  assert.deepEqual(r1.summary.reverted, [4]);
  assert.deepEqual(r1.summary.skipped, []);
  assert.deepEqual(steamCollections(), ['G1:2', 'G2:1,3']);
  assert.match(r1.message, /已撤销这次采用/);
  assert.match(r1.message, /旧记录/);
  assert.match(r1.message, /备份/);
  // 本地：旧记录没有原建议文本，只撤掉归档标记（游戏回到待办、可重新生成）；Y 的游戏保持已归档
  const db1 = storeMod.loadDb();
  assert.equal(db1.suggestions['4'], undefined);
  assert.equal(db1.suggestedOnce['4'], undefined);
  assert.ok(db1.suggestedOnce['1']);
  assert.equal(db1.suggestions['1'], undefined);
  const xEntry = db1.applies.find((a) => a.id === eX.id);
  assert.ok(xEntry.undone && xEntry.undone.at);
  assert.deepEqual(xEntry.undone.reverted, [4]);
  assert.equal(r1.state.applies[0].kind, 'undo');
  assert.equal(r1.state.applies.find((a) => a.id === eX.id).canUndo, false);
  // 撤销时新建的备份不关联「只撤销这次」
  assert.equal(r1.state.backups[0].id, r1.summary.backupId);
  assert.equal(r1.state.backups[0].undoApplyId, '');
  assert.equal(r1.state.backups.find((b) => b.id === b2).undoApplyId, eY.id);
  // Delta 回到「新游戏」待办
  assert.ok(r1.state.pendingNew.some((g) => g.appid === 4));
  assert.ok(!r1.state.pendingNew.some((g) => g.appid === 1));

  // 同一条不能撤销两次
  await assert.rejects(() => undoMod.undoApply({ applyId: eX.id }), (e) => e.code === 'ALREADY_UNDONE');

  // 再撤销 Y（新格式记录，且之前已有一次撤销记录也不影响）
  const r2 = await undoMod.undoApply({ applyId: eY.id });
  assert.equal(r2.ok, true);
  assert.deepEqual(r2.summary.reverted, [1]);
  assert.deepEqual(steamCollections(), ['G1:1,2', 'G2:3']);
  const db2 = storeMod.loadDb();
  assert.equal(db2.suggestions['1'].group, 'G2');
  assert.equal(db2.suggestedOnce['1'], undefined);
  assert.equal(db2.suggestions['1'].mode, 'grouped');
});

test('撤销新建分组的采用：空分组一并删除，本地建议回到待办；可按 backupId 定位', async () => {
  const r = await applyMod.applySuggestions({ appids: [5] });
  assert.deepEqual(steamCollections(), ['Fresh:5', 'G1:1,2', 'G2:3']);
  const backupId = r.summary.backupId;
  assert.ok(backupId);

  const undoRes = await undoMod.undoApply({ backupId });
  assert.equal(undoRes.ok, true);
  assert.deepEqual(undoRes.summary.reverted, [5]);
  assert.deepEqual(undoRes.summary.removedGroups, ['Fresh']);
  assert.deepEqual(steamCollections(), ['G1:1,2', 'G2:3']);
  assert.match(undoRes.message, /空掉的临时分组已删除：Fresh/);
  const db = storeMod.loadDb();
  assert.equal(db.suggestions['5'].group, 'Fresh');
  assert.equal(db.suggestedOnce['5'], undefined);
  assert.ok(undoRes.state.pendingNew.some((g) => g.appid === 5));
});

test('撤销只归档的「保留当前分组」：不改 Steam，只把建议放回待办', async () => {
  const steamBefore = steamCollections();
  const r = await applyMod.applySuggestions({ appids: [2] });
  assert.match(r.message, /保留当前分组/);
  assert.equal(r.summary.backupId, '');
  const applyId = storeMod.loadDb().applies[0].id;
  assert.equal(storeMod.loadDb().applies[0].kept, 1);

  const undoRes = await undoMod.undoApply({ applyId });
  assert.equal(undoRes.ok, true);
  assert.deepEqual(undoRes.summary.reverted, []);
  assert.deepEqual(steamCollections(), steamBefore);
  assert.match(undoRes.message, /保留当前分组/);
  const db = storeMod.loadDb();
  assert.equal(db.suggestions['2'].group, 'G1');
  assert.equal(db.suggestedOnce['2'], undefined);
  assert.ok(undoRes.state.pendingGrouped.some((g) => g.appid === 2));
});

test('同一款游戏之后又被改过组：撤销更早的采用时跳过它，不动后续结果', async () => {
  // E：Alpha（在 G1）换到 G2
  await applyMod.applySuggestions({ appids: [1] });
  assert.deepEqual(steamCollections(), ['G1:2', 'G2:1,3']);
  const dbE = storeMod.loadDb();
  const eId = dbE.applies[0].id;

  // 人为再给 Alpha 一条换回 G1 的建议并采用（F）
  delete dbE.suggestedOnce['1'];
  dbE.suggestions['1'] = {
    appid: 1,
    name: 'Alpha',
    mode: 'grouped',
    group: 'G1',
    isNewGroup: false,
    confidence: 'high',
    reason: '再换回去',
    engine: 'llm',
    createdAt: now,
  };
  storeMod.saveDb(dbE);
  const rf = await applyMod.applySuggestions({ appids: [1] });
  assert.match(rf.message, /1 款换组/);
  assert.deepEqual(steamCollections(), ['G1:1,2', 'G2:3']);
  const fId = storeMod.loadDb().applies[0].id;

  // 撤销 E：Alpha 被之后的 F 改过 → 跳过，Steam 保持 F 之后的状态
  const r = await undoMod.undoApply({ applyId: eId });
  assert.deepEqual(r.summary.reverted, []);
  assert.deepEqual(r.summary.skipped, [1]);
  assert.match(r.message, /跳过/);
  assert.deepEqual(steamCollections(), ['G1:1,2', 'G2:3']);
  const db = storeMod.loadDb();
  // F 的归档状态不被破坏，E 的旧建议也不强行恢复
  assert.ok(db.suggestedOnce['1']);
  assert.equal(db.suggestions['1'], undefined);
  assert.ok(r.state.applies.find((a) => a.id === fId).canUndo);

  // 后一次 F 本身仍可独立撤销
  const rF = await undoMod.undoApply({ applyId: fId });
  assert.deepEqual(rF.summary.reverted, [1]);
  assert.deepEqual(steamCollections(), ['G1:2', 'G2:1,3']);
});

test('错误处理：非「采用建议」的记录、找不到记录、之后做过整组重置', async () => {
  // 先留一条还没撤销的「采用建议」记录（Alpha 换到建议的 G1）
  const keepRes = await applyMod.applySuggestions({ appids: [1] });
  assert.equal(keepRes.ok, true);
  const pendingApplyId = storeMod.loadDb().applies[0].id;

  // 恢复备份的记录不是「采用建议」，只能整体回退
  const backups = writeMod.listSteamBackups();
  const oldest = backups[backups.length - 1].id;
  const restored = await regroupMod.restoreBackupToSteam({ backupId: oldest });
  assert.equal(restored.ok, true);
  const restoreEntry = storeMod.loadDb().applies.find((a) => a.kind === 'restore');
  assert.ok(restoreEntry);
  await assert.rejects(
    () => undoMod.undoApply({ applyId: restoreEntry.id }),
    (e) => e.code === 'NOT_UNDOABLE',
  );

  // 之后做过恢复备份：之前那次「采用建议」不能再单独撤销
  await assert.rejects(
    () => undoMod.undoApply({ applyId: pendingApplyId }),
    (e) => e.code === 'NOT_UNDOABLE',
  );

  // 找不到记录
  await assert.rejects(() => undoMod.undoApply({ applyId: 'nope-999' }), (e) => e.code === 'NOT_FOUND');
  await assert.rejects(() => undoMod.undoApply({}), (e) => e.code === 'NOT_FOUND');
});

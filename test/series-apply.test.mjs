import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const ROOT = fs.mkdtempSync(path.join(os.tmpdir(), 'sg-series-'));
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

function pair(id, name, added, version = 1) {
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
    pair('favorite', '收藏夹', [999], 1),
    pair('uc-a', '05 | Action Adventure', [1, 2], 2),
    pair('uc-b', '08 | Co-op Party', [4], 3),
    pair('uc-c', '09 | Strategy & Sim', [3], 4),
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
  confidence: 'medium',
  reason: '旧版存下的建议（组名没有带编号前缀）',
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
      5: { name: 'Kingdom Two Crowns', playtime: 0 },
      6: { name: 'Roguelike New', playtime: 0 },
    },
    groups: [
      { name: '05 | Action Adventure', appids: [1, 2] },
      { name: '08 | Co-op Party', appids: [4] },
      { name: '09 | Strategy & Sim', appids: [3] },
    ],
    lastScanAt: now,
    suggestions: {
      2: sugg(2, 'Beta', 'grouped', 'Co-op Party', true), // 旧建议：漏写编号前缀且错标为新分组
      5: sugg(5, 'Kingdom Two Crowns', 'new', 'Strategy & Sim', true),
      6: sugg(6, 'Roguelike New', 'new', 'Roguelite', true),
    },
    suggestedOnce: { 1: now, 3: now },
    ignoredGames: {},
    metaCache: {},
    groupProfiles: {},
    runs: [],
    warnings: [],
  }),
);

const stateMod = await import('../server/state.js');
const applyMod = await import('../server/apply.js');
const fmtMod = await import('../server/collection-format.js');
const { BACKUP_FILES } = await import('../server/backups.js');

after(() => {
  try {
    fs.rmSync(ROOT, { recursive: true, force: true });
  } catch {}
});

function liveGroups() {
  const pairs = fmtMod.parseNamespacePairs(fs.readFileSync(path.join(CLOUD, BACKUP_FILES.main), 'utf8'));
  const out = {};
  for (const c of fmtMod.extractEditableCollections(pairs)) {
    out[c.name] = [...c.appids].sort((a, b) => a - b).join(',');
  }
  return out;
}

test('buildState: 旧建议里省略编号前缀的组名展示时归入现有分组，新组名按编号规则补齐', () => {
  const st = stateMod.buildState();
  const byNew = new Map(st.pendingNew.map((x) => [x.appid, x.suggestion]));
  assert.equal(byNew.get(5).group, '09 | Strategy & Sim');
  assert.equal(byNew.get(5).isNewGroup, false);
  assert.equal(byNew.get(6).group, '10 | Roguelite');
  assert.equal(byNew.get(6).isNewGroup, true);

  const grouped = st.pendingGrouped.find((x) => x.appid === 2);
  assert.equal(grouped.suggestion.group, '08 | Co-op Party');
  assert.equal(grouped.suggestion.isNewGroup, false);
});

test('applySuggestions: 采用旧建议时归入带编号的现有分组，新分组自动补编号，不产生重复分组', async () => {
  const r5 = await applyMod.applySuggestions({ appids: [5] });
  assert.equal(r5.ok, true);
  assert.deepEqual(r5.summary.createdGroups, []);
  let groups = liveGroups();
  assert.equal(groups['09 | Strategy & Sim'], '3,5');
  assert.equal(groups['Strategy & Sim'], undefined); // 不会新建无编号的同名分组
  assert.equal(Object.keys(groups).length, 3); // 只有 3 个可编辑自定义分组，没有多出重复组

  const r6 = await applyMod.applySuggestions({ appids: [6] });
  assert.equal(r6.ok, true);
  assert.deepEqual(r6.summary.createdGroups, ['10 | Roguelite']);
  groups = liveGroups();
  assert.equal(groups['10 | Roguelite'], '6');

  const r2 = await applyMod.applySuggestions({ appids: [2] });
  assert.equal(r2.ok, true);
  assert.equal(r2.summary.moved, 1);
  groups = liveGroups();
  assert.equal(groups['05 | Action Adventure'], '1');
  assert.equal(groups['08 | Co-op Party'], '2,4');
});

import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {
  writeSteamCollections,
  readManagedCollections,
  restoreSteamBackup,
  listSteamBackups,
  cloudStoragePaths,
} from '../server/steam-write.js';
import { BACKUP_FILES } from '../server/backups.js';
import { parseNamespacePairs, extractEditableCollections } from '../server/collection-format.js';

const STEAM_ID = '76561198012345678';
const ACCOUNT = '52079950';

function collEntry(id, name, added, removed = [], version = 1) {
  const key = `user-collections.${id}`;
  return [
    key,
    {
      key,
      timestamp: 100,
      value: JSON.stringify({ id, name, added, removed }),
      version: String(version),
      conflictResolutionMethod: 'custom',
      strMethodId: 'union-collections',
    },
  ];
}

function setupFakeSteam({ withAux = true } = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'sg-write-'));
  const steam = path.join(root, 'Steam');
  const dir = path.join(steam, 'userdata', ACCOUNT, 'config', 'cloudstorage');
  fs.mkdirSync(dir, { recursive: true });
  const main = [
    ['some-other-key', { key: 'some-other-key', value: 'x', version: '2' }],
    collEntry('favorite', '收藏夹', [999], [], 3),
    collEntry('uc-g1', 'G1', [1, 2], [], 4),
    collEntry('uc-g2', 'G2', [3], [], 5),
    ['user-collections.uc-dyn', { key: 'user-collections.uc-dyn', timestamp: 1, version: '6', value: JSON.stringify({ id: 'uc-dyn', name: 'Dynamic', filterSpec: { type: 'genre' } }) }],
  ];
  fs.writeFileSync(path.join(dir, BACKUP_FILES.main), JSON.stringify(main));
  if (withAux) {
    fs.writeFileSync(path.join(dir, BACKUP_FILES.modified), JSON.stringify(['pending-key']));
    fs.writeFileSync(path.join(dir, BACKUP_FILES.namespaces), JSON.stringify([[1, '50'], [3, '9']]));
  }
  const backupRoot = path.join(root, 'backups');
  return { root, steam, dir, backupRoot, mainText: fs.readFileSync(path.join(dir, BACKUP_FILES.main), 'utf8') };
}

function namesIn(file) {
  return extractEditableCollections(parseNamespacePairs(fs.readFileSync(file, 'utf8')))
    .map((c) => `${c.name}:${c.appids.join(',')}`)
    .sort();
}

test('writeSteamCollections: 写入新分组/更新/删除/保留项，生成备份与侧车文件', async () => {
  const env = setupFakeSteam();
  try {
    const res = await writeSteamCollections({
      steamId64: STEAM_ID,
      steamPath: env.steam,
      backupRoot: env.backupRoot,
      desired: [
        { name: 'G1', appids: [1, 2, 7] },
        { name: 'New Group', appids: [4] },
        { name: 'Empty One', appids: [] },
      ],
      preserveNames: ['收藏夹'],
      reason: '单元测试写入',
      requireClosed: false,
      nowSeconds: 1700000000,
    });

    assert.equal(res.ok, true);
    assert.equal(res.changed, true);
    assert.deepEqual(res.stats.updated, ['G1']);
    assert.deepEqual(res.stats.created.sort(), ['Empty One', 'New Group'].sort());
    assert.deepEqual(res.stats.deleted, ['G2']);
    assert.ok(res.backup && fs.existsSync(path.join(res.backup.dir, BACKUP_FILES.main)));
    assert.equal(
      fs.readFileSync(path.join(res.backup.dir, BACKUP_FILES.main), 'utf8'),
      env.mainText,
    );

    const mainFile = path.join(env.dir, BACKUP_FILES.main);
    assert.deepEqual(namesIn(mainFile), ['Empty One:', 'G1:1,2,7', 'New Group:4']);

    // 非收藏数据与动态收藏集原样保留
    const pairs = parseNamespacePairs(fs.readFileSync(mainFile, 'utf8'));
    assert.ok(pairs.some((p) => p[0] === 'some-other-key'));
    assert.ok(pairs.some((p) => p[0] === 'user-collections.uc-dyn'));
    // 收藏夹不在可编辑集合里，但原条目不动
    const fav = pairs.find((p) => p[0] === 'user-collections.favorite')[1];
    assert.deepEqual(JSON.parse(fav.value).added, [999]);
    assert.equal(fav.version, '3');
    // 被删除的 G2 写成墓碑
    const tomb = pairs.find((p) => p[0] === 'user-collections.uc-g2')[1];
    assert.equal(tomb.is_deleted, true);
    assert.equal(tomb.value, undefined);
    assert.ok(Number(tomb.version) > 50);

    // 侧车：modified 合并旧待上传项 + 本次改动 key；namespaces 的 namespace 1 更新到最高版本
    const modified = JSON.parse(fs.readFileSync(path.join(env.dir, BACKUP_FILES.modified), 'utf8'));
    assert.ok(modified.includes('pending-key'));
    for (const key of res.changedKeys) assert.ok(modified.includes(key));
    const namespaces = JSON.parse(fs.readFileSync(path.join(env.dir, BACKUP_FILES.namespaces), 'utf8'));
    assert.equal(namespaces.find((r) => String(r[0]) === '1')[1], String(Math.max(...pairs.map((p) => Number(p[1].version)))));
    // 其他 namespace 水位不变
    assert.deepEqual(namespaces.find((r) => String(r[0]) === '3'), [3, '9']);

    // 再次写入同样目标：无变化、不产生新备份
    const res2 = await writeSteamCollections({
      steamId64: STEAM_ID,
      steamPath: env.steam,
      backupRoot: env.backupRoot,
      desired: [
        { name: 'G1', appids: [1, 2, 7] },
        { name: 'New Group', appids: [4] },
        { name: 'Empty One', appids: [] },
      ],
      preserveNames: ['收藏夹'],
      requireClosed: false,
    });
    assert.equal(res2.changed, false);
    assert.equal(res2.backup, null);
    assert.equal(listSteamBackups(env.backupRoot).length, 1);

    // 备份恢复：应回到最初的 G1/G2，并再生成一份恢复前备份
    const restored = await restoreSteamBackup({
      backupId: res.backup.id,
      steamId64: STEAM_ID,
      steamPath: env.steam,
      backupRoot: env.backupRoot,
      preserveNames: ['收藏夹'],
      requireClosed: false,
    });
    assert.equal(restored.restoredFrom, res.backup.id);
    assert.equal(restored.changed, true);
    assert.deepEqual(namesIn(mainFile), ['G1:1,2', 'G2:3']);
    const favAfter = parseNamespacePairs(fs.readFileSync(mainFile, 'utf8')).find(
      (p) => p[0] === 'user-collections.favorite',
    )[1];
    assert.deepEqual(JSON.parse(favAfter.value).added, [999]);
    const backups = listSteamBackups(env.backupRoot);
    assert.equal(backups.length, 2);
    assert.equal(backups[0].id, restored.backup.id); // 新备份 id 按时间排在前面
    assert.match(backups[0].reason, /恢复备份/);
  } finally {
    fs.rmSync(env.root, { recursive: true, force: true });
  }
});

test('writeSteamCollections: 仅主文件存在时补齐 modified / namespaces；读取受管分组排除保留项与空组区分', async () => {
  const env = setupFakeSteam({ withAux: false });
  try {
    const live = readManagedCollections({
      steamId64: STEAM_ID,
      steamPath: env.steam,
      preserveNames: ['收藏夹'],
    });
    assert.deepEqual(live.managed.map((c) => `${c.name}:${c.appids.join(',')}`), ['G1:1,2', 'G2:3']);
    assert.equal(live.baseSig.length, 16);

    const res = await writeSteamCollections({
      steamId64: STEAM_ID,
      steamPath: env.steam,
      backupRoot: env.backupRoot,
      desired: [
        { id: 'uc-g1', name: 'G1', appids: [1, 2] },
        { id: 'uc-g2', name: 'G2', appids: [3, 8] },
      ],
      preserveNames: ['收藏夹'],
      requireClosed: false,
    });
    assert.equal(res.changed, true);
    const modified = JSON.parse(fs.readFileSync(path.join(env.dir, BACKUP_FILES.modified), 'utf8'));
    assert.deepEqual(modified, ['user-collections.uc-g2']);
    const namespaces = JSON.parse(fs.readFileSync(path.join(env.dir, BACKUP_FILES.namespaces), 'utf8'));
    assert.equal(namespaces[0][0], 1);
    assert.equal(namespaces[0][1], '7'); // 文件最高版本 6 → 新版本 7
  } finally {
    fs.rmSync(env.root, { recursive: true, force: true });
  }
});

test('writeSteamCollections: 本地文件损坏 / 找不到文件时拒绝写入，不产生备份', async () => {
  const env = setupFakeSteam();
  try {
    fs.writeFileSync(path.join(env.dir, BACKUP_FILES.main), '{broken');
    await assert.rejects(
      () =>
        writeSteamCollections({
          steamId64: STEAM_ID,
          steamPath: env.steam,
          backupRoot: env.backupRoot,
          desired: [{ name: 'G1', appids: [1] }],
          requireClosed: false,
        }),
      (e) => e.code === 'BAD_STORAGE_FILE',
    );
    assert.equal(fs.readFileSync(path.join(env.dir, BACKUP_FILES.main), 'utf8'), '{broken');
    assert.equal(fs.existsSync(env.backupRoot), false);

    const paths = cloudStoragePaths({ steamId64: STEAM_ID, steamPath: env.steam });
    assert.equal(paths.accountId, ACCOUNT);
    assert.throws(
      () => cloudStoragePaths({ steamId64: STEAM_ID, steamPath: env.root }),
      (e) => e.code === 'NO_CLOUDSTORAGE',
    );
    assert.throws(() => cloudStoragePaths({ accountId: '../evil', steamPath: env.steam }), (e) => e.code === 'BAD_ACCOUNT');
  } finally {
    fs.rmSync(env.root, { recursive: true, force: true });
  }
});

test('restoreSteamBackup: 不存在的备份给出 BAD_BACKUP', async () => {
  const env = setupFakeSteam();
  try {
    await assert.rejects(
      () =>
        restoreSteamBackup({
          backupId: '../etc/passwd',
          steamId64: STEAM_ID,
          steamPath: env.steam,
          backupRoot: env.backupRoot,
          requireClosed: false,
        }),
      (e) => e.code === 'BAD_BACKUP',
    );
  } finally {
    fs.rmSync(env.root, { recursive: true, force: true });
  }
});

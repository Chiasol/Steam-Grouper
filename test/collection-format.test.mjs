import test from 'node:test';
import assert from 'node:assert/strict';
import {
  planNamespaceWrite,
  extractEditableCollections,
  collectionsSignature,
  parseNamespacePairs,
  namespaceVersionFromRecord,
  withNamespaceVersion,
  verifyNamespaceWrite,
  COLLECTION_PREFIX,
} from '../server/collection-format.js';

function entry(payload, version = 1, extra = {}) {
  const id = payload.id;
  return {
    key: `${COLLECTION_PREFIX}${id}`,
    timestamp: 100,
    value: JSON.stringify(payload),
    version: String(version),
    conflictResolutionMethod: 'custom',
    strMethodId: 'union-collections',
    ...extra,
  };
}

function pair(payload, version = 1, extra = {}) {
  return [`${COLLECTION_PREFIX}${payload.id}`, entry(payload, version, extra)];
}

function parseValue(pairs, key) {
  const hit = pairs.find((p) => Array.isArray(p) && p[0] === key);
  return hit && hit[1] && hit[1].value ? JSON.parse(hit[1].value) : null;
}

test('planNamespaceWrite: 更新/新建/墓碑删除/保留项不动，版本与待上传队列正确', () => {
  const pairs = [
    ['some-other-key', { key: 'some-other-key', value: 'not-a-collection', version: '3' }],
    pair({ id: 'favorite', name: '收藏夹', added: [1], removed: [] }, 4),
    pair({ id: 'hidden', name: '已隐藏', added: [2], removed: [] }, 5),
    pair({ id: 'uc-a', name: 'Old A', added: [1, 2], removed: [2], color: 'blue' }, 6),
    pair({ id: 'uc-b', name: 'Old B', added: [3], removed: [] }, 7),
    pair({ id: 'uc-c', name: 'Keep Me', added: [4], removed: [] }, 8),
    pair({ id: 'uc-keep', name: 'Untouched', added: [9, 8], removed: [] }, 9),
    ['user-collections.uc-dyn', { key: 'user-collections.uc-dyn', value: JSON.stringify({ id: 'uc-dyn', name: '动态', filterSpec: {} }), version: '10' }],
    ['user-collections.uc-dead', { key: 'user-collections.uc-dead', is_deleted: true, timestamp: 1, version: '11' }],
  ];
  const res = planNamespaceWrite({
    pairs,
    desired: [
      { name: 'Old A', appids: [1, 1] }, // 同一批有效成员（removed 里原本有 2），应视为未变
      { name: 'New Group', appids: [5, 5, 3] },
      { name: 'Untouched', appids: [9, 8] },
    ],
    preserveNames: ['收藏夹', '已隐藏', 'Keep Me'],
    modified: ['pending-key', 'user-collections.uc-x'],
    namespaceVersion: 12, // 比文件里的最高版本高
    now: 2000,
    genId: () => 'uc-new1',
  });

  assert.equal(res.changed, true);
  assert.deepEqual(res.created, ['New Group']);
  assert.deepEqual(res.updated, []);
  assert.deepEqual(res.deleted, ['Old B']);
  assert.deepEqual(res.unchanged.sort(), ['Old A', 'Untouched'].sort());

  // Old A 有效成员没变：原条目原样保留，不消耗版本
  const oldA = res.pairs.find((p) => p[0] === 'user-collections.uc-a');
  assert.equal(oldA[1], pairs[3][1]);

  // Old B 变成墓碑：无 value、is_deleted、版本 13
  const tomb = res.pairs.find((p) => p[0] === 'user-collections.uc-b')[1];
  assert.deepEqual(tomb, {
    key: 'user-collections.uc-b',
    timestamp: 2000,
    is_deleted: true,
    version: '13',
  });

  // 新建分组：版本 14，added 排序去重，removed 空
  const createdKey = 'user-collections.uc-new1';
  const newEntry = res.pairs.find((p) => p[0] === createdKey)[1];
  assert.equal(newEntry.version, '14');
  assert.equal(newEntry.timestamp, 2000);
  assert.equal(newEntry.key, createdKey);
  assert.deepEqual(JSON.parse(newEntry.value), {
    id: 'uc-new1',
    name: 'New Group',
    added: [3, 5],
    removed: [],
  });
  assert.equal(res.namespaceVersion, '14');
  assert.deepEqual(res.modified, [
    'pending-key',
    'user-collections.uc-x',
    'user-collections.uc-b',
    createdKey,
  ]);

  // 保留项、动态收藏集、旧墓碑、非收藏数据全部原样
  assert.deepEqual(res.pairs.find((p) => p[0] === 'user-collections.favorite')[1], pairs[1][1]);
  assert.deepEqual(res.pairs.find((p) => p[0] === 'user-collections.uc-c')[1], pairs[5][1]);
  assert.deepEqual(res.pairs.find((p) => p[0] === 'user-collections.uc-dyn')[1], pairs[7][1]);
  assert.deepEqual(res.pairs.find((p) => p[0] === 'user-collections.uc-dead')[1], pairs[8][1]);
  assert.deepEqual(res.pairs[0], pairs[0]);

  // 输出集合包含保留项与目标项（favorite/hidden 不属于可编辑静态收藏集，不列入但原样保留）
  const names = res.collections.map((c) => c.name).sort();
  assert.deepEqual(names, ['Keep Me', 'New Group', 'Old A', 'Untouched'].sort());
  assert.deepEqual(res.pairs.find((p) => p[0] === 'user-collections.favorite')[1], pairs[1][1]);
  assert.deepEqual(res.pairs.find((p) => p[0] === 'user-collections.hidden')[1], pairs[2][1]);
  assert.deepEqual(res.collections.find((c) => c.name === 'Old A').appids, [1]);
});

test('planNamespaceWrite: 更新已存在分组会清理 removed 并保留未知字段；按 id 可改名', () => {
  const pairs = [
    pair({ id: 'uc-a', name: 'Old', added: [1, 2], removed: [2], extraField: { keep: true } }, 5),
    pair({ id: 'uc-b', name: 'Rename Me', added: [3], removed: [] }, 6),
  ];
  const res = planNamespaceWrite({
    pairs,
    desired: [
      { name: 'Old', appids: [1, 2, 4] },
      { id: 'uc-b', name: 'New Name', appids: [3] },
    ],
    now: 3000,
  });
  assert.equal(res.changed, true);
  assert.deepEqual(res.updated.sort(), ['New Name', 'Old']);
  const a = res.pairs.find((p) => p[0] === 'user-collections.uc-a')[1];
  assert.equal(a.version, '7');
  assert.deepEqual(JSON.parse(a.value), {
    id: 'uc-a',
    name: 'Old',
    added: [1, 2, 4],
    removed: [],
    extraField: { keep: true },
  });
  // 按 id 匹配改名后 key 不变，payload.id 不变
  const b = res.pairs.find((p) => p[0] === 'user-collections.uc-b')[1];
  const bVal = JSON.parse(b.value);
  assert.equal(b.key, 'user-collections.uc-b');
  assert.equal(bVal.id, 'uc-b');
  assert.equal(bVal.name, 'New Name');
  assert.equal(b.version, '8');
  assert.equal(res.namespaceVersion, '8');
});

test('planNamespaceWrite: 无变化时不改任何条目、不写队列/版本', () => {
  const pairs = [pair({ id: 'uc-a', name: 'A', added: [1], removed: [] }, 5)];
  const res = planNamespaceWrite({
    pairs,
    desired: [{ name: 'A', appids: [1] }],
    modified: ['pending'],
    namespaceVersion: 9,
    now: 4000,
  });
  assert.equal(res.changed, false);
  assert.deepEqual(res.unchanged, ['A']);
  assert.deepEqual(res.modified, ['pending']);
  assert.equal(res.namespaceVersion, null);
  assert.equal(res.pairs[0][1], pairs[0][1]);
});

test('planNamespaceWrite: 目标重名、空名、与保留项重名都会拒绝', () => {
  const pairs = [pair({ id: 'favorite', name: '收藏夹', added: [1], removed: [] })];
  assert.throws(
    () => planNamespaceWrite({ pairs, desired: [{ name: 'A', appids: [1] }, { name: 'A', appids: [2] }] }),
    (e) => e.code === 'DUPLICATE_GROUP',
  );
  assert.throws(
    () => planNamespaceWrite({ pairs, desired: [{ name: '  ', appids: [1] }] }),
    (e) => e.code === 'BAD_GROUP_NAME',
  );
  assert.throws(
    () => planNamespaceWrite({ pairs, desired: [{ name: '收藏夹', appids: [1] }], preserveNames: ['收藏夹'] }),
    (e) => e.code === 'NAME_CONFLICT',
  );
  assert.throws(() => planNamespaceWrite({ pairs: 'bad', desired: [] }), /不是数组/);
});

test('extractEditableCollections: 跳过 favorite/hidden/旧标签/动态/墓碑，含空组', () => {
  const pairs = [
    pair({ id: 'favorite', name: '收藏夹', added: [1], removed: [] }),
    pair({ id: 'hidden', name: '已隐藏', added: [2], removed: [] }),
    ['user-collections.from-tag-x', { value: JSON.stringify({ id: 'x', name: '旧标签', added: [3], removed: [] }) }],
    ['user-collections.uc-dyn', { value: JSON.stringify({ id: 'uc-dyn', name: '动态', filterSpec: { a: 1 } }) }],
    ['user-collections.uc-dead', { key: 'user-collections.uc-dead', is_deleted: true }],
    pair({ id: 'uc-empty', name: '空组', added: [], removed: [] }),
    ['not-a-collection', { value: 'x' }],
    'junk',
  ];
  const list = extractEditableCollections(pairs);
  assert.deepEqual(
    list.map((c) => ({ id: c.id, name: c.name, appids: c.appids })),
    [{ id: 'uc-empty', name: '空组', appids: [] }],
  );
});

test('collectionsSignature: 顺序无关，成员/名称/id 变化会改变签名', () => {
  const a = collectionsSignature([
    { id: 'uc-b', name: 'B', appids: [3, 1] },
    { id: 'uc-a', name: 'A', appids: [2] },
  ]);
  const b = collectionsSignature([
    { id: 'uc-a', name: 'A', appids: [2] },
    { id: 'uc-b', name: 'B', appids: [1, 3, 1] },
  ]);
  const c = collectionsSignature([
    { id: 'uc-a', name: 'A', appids: [2] },
    { id: 'uc-b', name: 'B', appids: [1] },
  ]);
  const d = collectionsSignature([
    { id: 'uc-b', name: 'B2', appids: [1, 3] },
    { id: 'uc-a', name: 'A', appids: [2] },
  ]);
  assert.equal(a, b);
  assert.notEqual(a, c);
  assert.notEqual(a, d);
});

test('parseNamespacePairs / namespace 版本读写 / verifyNamespaceWrite', () => {
  assert.throws(() => parseNamespacePairs(''), (e) => e.code === 'BAD_STORAGE_FILE');
  assert.throws(() => parseNamespacePairs('{bad'), (e) => e.code === 'BAD_STORAGE_FILE');
  assert.throws(() => parseNamespacePairs('{"a":1}'), (e) => e.code === 'BAD_STORAGE_FILE');
  assert.deepEqual(parseNamespacePairs(' [] '), []);

  assert.equal(namespaceVersionFromRecord([[1, '10'], ['2', '99'], [1, '12']]), 12);
  assert.equal(namespaceVersionFromRecord([['3', '9']]), 0);
  const ns = withNamespaceVersion([[2, '5']], '17');
  assert.deepEqual(ns, [[2, '5'], [1, '17']]);
  const ns2 = withNamespaceVersion([[1, '10'], [2, '5']], '18');
  assert.deepEqual(ns2, [[1, '18'], [2, '5']]);

  const pairs = [pair({ id: 'uc-a', name: 'A', added: [1], removed: [] }, 1)];
  assert.equal(verifyNamespaceWrite(pairs, { desired: [{ name: 'A', appids: [1] }] }).ok, true);
  const bad = verifyNamespaceWrite(pairs, { desired: [{ name: 'A', appids: [1, 2] }] });
  assert.equal(bad.ok, false);
  const alive = verifyNamespaceWrite(pairs, { deleted: new Map([['uc-a', 'A']]) });
  assert.equal(alive.ok, false);
});

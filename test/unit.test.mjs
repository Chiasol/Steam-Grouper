import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {
  decodeLsValue,
  parseStorageEntries,
  extractCollections,
  steamId64ToAccountId,
  readCloudStorageCollections,
} from '../server/steam.js';
import { parseSuggestionPayload, rulesSuggest, scoreAgainstGroup } from '../server/engine.js';
import { computePending, collectionSignature, transientHint } from '../server/planner.js';
import { mergeConfig, defaultConfig, validateConfigForSave } from '../server/store.js';
import { DEFAULT_SYSTEM_PROMPT, DEFAULT_USER_TEMPLATE } from '../server/prompts.js';

function lsValue(obj) {
  return Buffer.concat([Buffer.from([0]), Buffer.from(JSON.stringify(obj), 'utf16le')]);
}

function nsKey(uid, n = 1) {
  return `_https://steamloopback.host\u0000\u0001U${uid}-cloud-storage-namespace-${n}`;
}

test('decodeLsValue: tag 0 = UTF-16LE, tag 1 = UTF-8', () => {
  assert.equal(decodeLsValue(Buffer.from('', 'utf8')), '');
  const v0 = Buffer.concat([Buffer.from([0]), Buffer.from('分组A', 'utf16le')]);
  assert.equal(decodeLsValue(v0), '分组A');
  const v1 = Buffer.concat([Buffer.from([1]), Buffer.from('分组B', 'utf8')]);
  assert.equal(decodeLsValue(v1), '分组B');
});

test('parseStorageEntries: 读取有效分组，跳过删除项/收藏夹/隐藏/动态/旧标签', () => {
  const arr = [
    ['user-collections.favorite', { key: 'user-collections.favorite', value: JSON.stringify({ id: 'favorite', name: '收藏夹', added: [1, 2], removed: [] }) }],
    ['user-collections.hidden', { key: 'user-collections.hidden', value: JSON.stringify({ id: 'hidden', name: '已隐藏', added: [3], removed: [] }) }],
    ['user-collections.uc-abc', { key: 'user-collections.uc-abc', value: JSON.stringify({ id: 'uc-abc', name: ' 动作 ', added: [10, 11, 12, 10], removed: [12] }) }],
    ['user-collections.uc-gone', { key: 'user-collections.uc-gone', is_deleted: true, timestamp: 1 }],
    ['user-collections.uc-dyn', { key: 'user-collections.uc-dyn', value: JSON.stringify({ id: 'uc-dyn', name: '动态', filter: { type: 'genre' } }) }],
    ['user-collections.from-tag-old', { key: 'user-collections.from-tag-old', value: JSON.stringify({ id: 'old', name: '旧标签', added: [20] }) }],
    ['user-collections.uc-empty', { key: 'user-collections.uc-empty', value: JSON.stringify({ id: 'uc-empty', name: '空组', added: [], removed: [] }) }],
  ];
  const users = parseStorageEntries([{ key: nsKey('111'), value: lsValue(arr) }]);
  assert.equal(users.length, 1);
  assert.equal(users[0].uid, '111');
  assert.deepEqual(users[0].collections, [{ id: 'uc-abc', name: '动作', appids: [10, 11] }]);
});

test('parseStorageEntries: 多个账户按分组数量排序，删除项从旧状态里清掉', () => {
  const ns1 = [
    ['user-collections.uc-a', { key: 'user-collections.uc-a', value: JSON.stringify({ id: 'uc-a', name: 'A组', added: [1] }) }],
  ];
  const ns2 = [
    ['user-collections.uc-x', { key: 'user-collections.uc-x', value: JSON.stringify({ id: 'uc-x', name: 'X组', added: [5] }) }],
    ['user-collections.uc-y', { key: 'user-collections.uc-y', value: JSON.stringify({ id: 'uc-y', name: 'Y组', added: [6, 7] }) }],
  ];
  // 同一 namespace 里先建后删
  const ns2WithDelete = [
    ...ns2,
    ['user-collections.uc-z', { key: 'user-collections.uc-z', value: JSON.stringify({ id: 'uc-z', name: 'Z组', added: [8] }) }],
    ['user-collections.uc-z', { key: 'user-collections.uc-z', is_deleted: true }],
  ];
  const users = parseStorageEntries([
    { key: nsKey('222'), value: lsValue(ns2WithDelete) },
    { key: nsKey('111'), value: lsValue(ns1) },
  ]);
  assert.equal(users[0].uid, '222');
  assert.equal(users[0].collections.length, 2);
  assert.equal(users[1].uid, '111');
});

test('parseSuggestionPayload: 去掉代码块、过滤未知 appid、推断新分组', () => {
  const text =
    '好的，结果如下：\n```json\n{"suggestions":[' +
    '{"appid":10,"group":"动作","new_group":false,"confidence":"High","reason":" 同类 动作 "},' +
    '{"appid":11,"group":"新类型","confidence":"weird","reason":"理由"},' +
    '{"appid":999,"group":"动作","reason":"不属于本批"},' +
    '{"appid":12,"group":"动作"},{"appid":12,"group":"别的"}' +
    ']}\n```';
  const m = parseSuggestionPayload(text, { appids: [10, 11, 12], groupNames: ['动作'] });
  assert.equal(m.size, 3);
  assert.equal(m.get(10).group, '动作');
  assert.equal(m.get(10).confidence, 'high');
  assert.equal(m.get(10).reason, '同类 动作');
  assert.equal(m.get(10).isNewGroup, false);
  assert.equal(m.get(11).isNewGroup, true);
  assert.equal(m.get(11).confidence, 'medium');
  assert.equal(m.get(12).group, '动作'); // 重复 appid 取第一条
});

test('parseSuggestionPayload: 无现有分组时所有建议都算新分组；非法输出抛错', () => {
  const m = parseSuggestionPayload(
    '[{"appid":1,"group":"肉鸽","new_group":false,"confidence":"low","reason":"x"}]',
    { appids: [1], groupNames: [] },
  );
  assert.equal(m.get(1).isNewGroup, true);
  assert.throws(() => parseSuggestionPayload('不是 JSON', { appids: [1], groupNames: [] }));
  assert.throws(() => parseSuggestionPayload('{"foo":1}', { appids: [1], groupNames: [] }));
});

const owned = [
  { appid: 1, name: 'Alpha', playtime: 10 },
  { appid: 2, name: 'Beta', playtime: 20 },
  { appid: 3, name: 'Gamma', playtime: 30 },
  { appid: 4, name: 'Delta', playtime: 40 },
  { appid: 5, name: 'Epsilon', playtime: 50 },
];

test('computePending: 新游戏优先、首次审视上限与顺延、已归档不再出现', () => {
  const groups = [
    { name: 'G1', appids: [1, 2, 3] },
    { name: '收藏夹', appids: [4] }, // 被忽略
    { name: 'G2', appids: [5] },
  ];
  const plan = computePending({
    owned,
    groups,
    suggestedOnce: { 1: '2026-01-01' },
    ignoredNames: ['收藏夹'],
    groupedPerRun: 1,
  });
  // 4 没有有效分组 -> 新游戏；5 在 G2 未建议 -> 首次审视
  assert.deepEqual(plan.newGames.map((g) => g.appid), [4]);
  assert.equal(plan.newGames[0].mode, 'new');
  assert.deepEqual(plan.groupedThisRun.map((g) => g.appid), [2]); // 按名称排序优先 Beta
  assert.equal(plan.groupedThisRun[0].mode, 'grouped');
  assert.deepEqual(plan.groupedThisRun[0].currentGroups, ['G1']);
  // 1 已建议 -> 归档；3（G1）、5（G2）未建议但被上限挡住 -> 顺延
  assert.deepEqual(plan.deferred.map((g) => g.appid), [5, 3]); // Epsilon < Gamma
  assert.equal(plan.archivedCount, 1);
  assert.equal(plan.ungroupedCount, 1);
  assert.deepEqual(plan.groupViews.map((g) => g.name), ['G1', 'G2']);
});

test('computePending: 被忽略的游戏不进入新游戏/首次审视，也不计入未分组与归档', () => {
  const groups = [
    { name: 'G1', appids: [1, 2] },
    { name: 'G2', appids: [5] },
  ];
  const plan = computePending({
    owned,
    groups,
    suggestedOnce: { 1: '2026-01-01' },
    ignoredNames: [],
    ignoredGames: {
      3: { appid: 3, name: 'Gamma' }, // 未分组游戏被忽略
      4: { appid: 4, name: 'Delta' }, // 未分组游戏被忽略
      2: { appid: 2, name: 'Beta' }, // 已分组游戏被忽略：不再进入首次审视
    },
    groupedPerRun: 10,
  });
  assert.deepEqual(plan.newGames.map((g) => g.appid), []);
  assert.deepEqual(plan.groupedThisRun.map((g) => g.appid), [5]);
  assert.deepEqual(plan.deferred.map((g) => g.appid), []);
  assert.deepEqual(plan.groupViews.map((g) => g.name), ['G1', 'G2']); // 分组本身仍保留
  assert.deepEqual(plan.groupViews[0].appids, [1, 2]);
  assert.equal(plan.ignoredCount, 3);
  assert.equal(plan.ungroupedCount, 0);
  assert.equal(plan.archivedCount, 1);
});

test('transientHint: 只对名称像测试版/试玩版的游戏给出提示', () => {
  assert.ok(transientHint('Monster Hunter Wilds: Ascendance Beta test'));
  assert.ok(transientHint('某游戏 公开测试'));
  assert.ok(transientHint('Game Demo'));
  assert.equal(transientHint('Besiege'), '');
  assert.equal(transientHint('ACE COMBAT™7: SKIES UNKNOWN'), '');
  assert.equal(transientHint('inZOI: Creative Studio'), '');
});

test('computePending: 已建议过的新游戏被分组后不会再进入首次审视', () => {
  const plan = computePending({
    owned: [{ appid: 1, name: 'A', playtime: 1 }],
    groups: [{ name: 'G', appids: [1] }],
    suggestedOnce: { 1: '2026-01-01' },
    ignoredNames: [],
  });
  assert.equal(plan.newGames.length, 0);
  assert.equal(plan.groupedThisRun.length, 0);
  assert.equal(plan.archivedCount, 1);
});

test('collectionSignature: 只受分组名与引擎签名影响，顺序无关', () => {
  const a = collectionSignature(['A', 'B'], 'eng1');
  const b = collectionSignature(['B', 'A'], 'eng1');
  const c = collectionSignature(['A', 'B'], 'eng2');
  const d = collectionSignature(['A', 'C'], 'eng1');
  assert.equal(a, b);
  assert.notEqual(a, c);
  assert.notEqual(a, d);
});

test('rulesSuggest: 相似度选组 / 无相似组时建议新分组 / 无资料时不给组', () => {
  const metas = new Map([
    [100, { genres: ['动作', '独立'], tags: ['Roguelike', 'Action Roguelike', 'Hack and Slash'] }],
    [101, { genres: ['动作', '独立'], tags: ['Roguelike', 'Rogue-lite', 'Dungeon Crawler'] }],
    [200, { genres: ['休闲', '模拟'], tags: ['Farming Sim', 'Relaxing', 'Life Sim'] }],
    [201, { genres: ['休闲', '模拟'], tags: ['Farming Sim', 'Cozy', 'Life Sim'] }],
    [1, { genres: ['动作'], tags: ['Roguelike', 'Action Roguelike'] }],
    [2, { genres: ['动作'], tags: ['Roguelike', 'Hack and Slash'] }],
    [3, { genres: ['恐怖'], tags: ['Horror', 'Survival Horror'] }],
  ]);
  const groups = [
    { name: '肉鸽动作', members: [100, 101] },
    { name: '种田放松', members: [200, 201] },
  ];
  const candidates = [
    { appid: 1, name: 'R1' },
    { appid: 2, name: 'R2' },
    { appid: 3, name: 'H1' },
    { appid: 4, name: 'NoMeta' },
  ];
  const res = rulesSuggest({ candidates, groups, metas, minScore: 0.1 });
  assert.equal(res.get(1).group, '肉鸽动作');
  assert.equal(res.get(1).isNewGroup, false);
  assert.ok(['medium', 'low'].includes(res.get(1).confidence));
  assert.equal(res.get(2).group, '肉鸽动作');
  assert.equal(res.get(3).isNewGroup, true);
  assert.equal(res.get(3).group, '恐怖类');
  assert.equal(res.get(4).group, '');
  assert.match(res.get(4).reason, /缺少/);
});

test('scoreAgainstGroup: 同组分数高于跨组，且与样本数量无关地归一', () => {
  const cand = { genres: ['动作'], tags: ['Roguelike', 'Hack and Slash'] };
  const same = [{ genres: ['动作'], tags: ['Roguelike', 'Hack and Slash'] }];
  const other = [{ genres: ['模拟'], tags: ['Farming Sim', 'Cozy'] }];
  const s1 = scoreAgainstGroup(cand, same).score;
  const s2 = scoreAgainstGroup(cand, other).score;
  assert.ok(s1 > 0.9);
  assert.equal(s2, 0);
});

test('mergeConfig / validateConfigForSave: 合并、夹紧数值、提示词校验', () => {
  const cfg = defaultConfig();
  const merged = mergeConfig(cfg, {
    steamId64: ' 76561198000000000 ',
    engine: 'rules',
    scan: { groupedPerRun: 9999, batchSize: 1, metaPerRun: -5 },
    rules: { minScore: 5 },
    ignoreCollections: [' 收藏夹 ', '收藏夹', '', '已隐藏'],
    llm: { temperature: 9, timeoutMs: 1 },
  });
  assert.equal(merged.steamId64, '76561198000000000');
  assert.equal(merged.engine, 'rules');
  assert.equal(merged.scan.groupedPerRun, 500);
  assert.equal(merged.scan.batchSize, 5);
  assert.equal(merged.scan.metaPerRun, 0);
  assert.equal(merged.rules.minScore, 1);
  assert.deepEqual(merged.ignoreCollections, ['收藏夹', '已隐藏']);
  assert.equal(merged.llm.temperature, 1.5);
  assert.equal(merged.llm.timeoutMs, 10000);

  // 默认配置里提示词占位符完整
  assert.ok(cfg.llm.systemPrompt.includes('suggestions'));
  assert.ok(cfg.llm.userPromptTemplate.includes('{{groups}}') && cfg.llm.userPromptTemplate.includes('{{games}}'));
  assert.equal(cfg.llm.systemPrompt, DEFAULT_SYSTEM_PROMPT);
  assert.equal(cfg.llm.userPromptTemplate, DEFAULT_USER_TEMPLATE);

  assert.equal(validateConfigForSave({ steamId64: '123' }).length, 1);
  assert.equal(validateConfigForSave({ engine: 'bad' }).length, 1);
  assert.equal(validateConfigForSave({ llm: { userPromptTemplate: '没有占位符' } }).length, 1);
  assert.equal(validateConfigForSave({ llm: { userPromptTemplate: '{{games}} {{groups}}' } }).length, 0);
  assert.equal(validateConfigForSave({ steamId64: '76561198000000000', engine: 'llm' }).length, 0);
});

test('steamId64ToAccountId: SteamID64 换算为 32 位账户 ID', () => {
  assert.equal(steamId64ToAccountId('76561198411460354'), '451194626');
  assert.equal(steamId64ToAccountId('76561197960265729'), '1');
  assert.equal(steamId64ToAccountId('76561197960265728'), '');
  assert.equal(steamId64ToAccountId('123'), '');
  assert.equal(steamId64ToAccountId(''), '');
});

test('readCloudStorageCollections: 读取新版 userdata/<id>/config/cloudstorage 里的分组', () => {
  const steam = fs.mkdtempSync(path.join(os.tmpdir(), 'sg-cloud-'));
  try {
    const acct = '451194626';
    const dir = path.join(steam, 'userdata', acct, 'config', 'cloudstorage');
    fs.mkdirSync(dir, { recursive: true });
    const coll = (id, name, added, removed = []) => ({
      key: `user-collections.${id}`,
      value: JSON.stringify({ id, name, added, removed }),
    });
    const ns1 = [
      ['user-collections.favorite', { key: 'user-collections.favorite', value: JSON.stringify({ id: 'favorite', name: '收藏夹', added: [1], removed: [] }) }],
      ['user-collections.hidden', { key: 'user-collections.hidden', value: JSON.stringify({ id: 'hidden', name: '已隐藏', added: [2], removed: [] }) }],
      ['user-collections.uc-a', coll('uc-a', 'Metroidvania', [10, 11, 12], [12])],
      ['user-collections.uc-b', coll('uc-b', 'Puzzle Gems', [10, 13])],
      ['user-collections.uc-gone', coll('uc-gone', '旧组', [1])],
      ['user-collections.uc-gone', { key: 'user-collections.uc-gone', is_deleted: true }],
      ['user-collections.uc-dyn', { key: 'user-collections.uc-dyn', value: JSON.stringify({ id: 'uc-dyn', name: '动态', filter: { type: 'genre' } }) }],
      ['user-collections.from-tag-old', coll('from-tag-old', '旧标签', [20])],
    ];
    const ns3 = [['812140', { key: '812140', value: JSON.stringify({ sa: '刺客信条' }) }]];
    fs.writeFileSync(path.join(dir, 'cloud-storage-namespace-1.json'), JSON.stringify(ns1));
    fs.writeFileSync(path.join(dir, 'cloud-storage-namespace-1.modified.json'), '[]');
    fs.writeFileSync(path.join(dir, 'cloud-storage-namespace-3.json'), JSON.stringify(ns3));

    const r = readCloudStorageCollections(steam, acct);
    assert.ok(r);
    assert.equal(r.dir, dir);
    assert.deepEqual(r.collections, [
      { id: 'uc-a', name: 'Metroidvania', appids: [10, 11] },
      { id: 'uc-b', name: 'Puzzle Gems', appids: [10, 13] },
    ]);

    // 账户不存在时返回 null
    assert.equal(readCloudStorageCollections(steam, '999'), null);
  } finally {
    fs.rmSync(steam, { recursive: true, force: true });
  }
});

test('extractCollections: 跳过非 user-collections 键', () => {
  const map = new Map([
    ['showcases.1', { key: 'showcases.1', value: '{"x":1}' }],
    ['user-collections.uc-x', { key: 'user-collections.uc-x', value: JSON.stringify({ id: 'uc-x', name: '留着', added: [5, 6] }) }],
  ]);
  assert.deepEqual(extractCollections(map), [{ id: 'uc-x', name: '留着', appids: [5, 6] }]);
});

test('rulesSuggest: 已在该组的候选不会拿自己当样本，避免永远和当前组最像', () => {
  const metas = new Map([
    [200, { genres: ['动作'], tags: ['Roguelike'] }], // 已在「模拟」组里，但自己是动作标签
    [201, { genres: ['模拟'], tags: ['Farming Sim', 'Cozy'] }],
    [202, { genres: ['模拟'], tags: ['Farming Sim', 'Relaxing'] }],
    [300, { genres: ['模拟'], tags: ['Farming Sim'] }],
  ]);
  // 候选 200 已在「模拟」组里；去掉自己后剩下两份模拟样本，与动作标签零重合 -> 不会建议留在「模拟」
  const res = rulesSuggest({
    candidates: [{ appid: 200, name: 'Action Game' }],
    groups: [{ name: '模拟', members: [200, 201, 202] }],
    metas,
    minScore: 0.1,
  });
  assert.equal(res.get(200).isNewGroup, true);
  assert.notEqual(res.get(200).group, '模拟');

  // 组外的同类游戏仍能正常匹配到「模拟」组
  const res2 = rulesSuggest({
    candidates: [{ appid: 300, name: 'Sim Game' }],
    groups: [{ name: '模拟', members: [200, 201, 202] }],
    metas,
    minScore: 0.1,
  });
  assert.equal(res2.get(300).group, '模拟');
  assert.equal(res2.get(300).isNewGroup, false);
});

test('mergeConfig: 家庭库令牌作为字符串保存，未提供时保持原值', () => {
  const a = mergeConfig(defaultConfig(), { familyToken: '  eyJ.a.b  ' });
  assert.equal(a.familyToken, 'eyJ.a.b');
  const b = mergeConfig(a, { engine: 'rules' });
  assert.equal(b.familyToken, 'eyJ.a.b');
  assert.equal(defaultConfig().familyToken, '');
});

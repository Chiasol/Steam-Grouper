import test from 'node:test';
import assert from 'node:assert/strict';
import { buildSuggestionOps } from '../server/apply.js';

const suggestions = {
  1: { appid: 1, mode: 'new', group: 'Action' },
  2: { appid: 2, mode: 'grouped', group: 'Old' },
  3: { appid: 3, mode: 'grouped', group: 'Fresh' },
  9: { appid: 9, mode: 'new', group: '' }, // 没有给出分组 → 不算可用建议
};
const pendingNew = [
  { appid: 1, name: 'Alpha' },
  { appid: 9, name: 'NoGroup' },
];
const pendingGrouped = [
  { appid: 2, name: 'Beta', currentGroups: ['Old'] },
  { appid: 3, name: 'Gamma', currentGroups: ['Old'] },
];

test('buildSuggestionOps：overrides 手动改过的分组优先于已存建议', () => {
  const r = buildSuggestionOps({
    pendingNew,
    pendingGrouped,
    suggestions,
    appids: [1, 3],
    overrides: { 1: '  My   Group ', 3: 'Old' },
  });
  // 1：新游戏被改到新分组 My Group；3：首次审视原本建议新组 Fresh，被改回当前分组 Old → 只归档
  assert.deepEqual(r.ops, [{ appid: 1, name: 'Alpha', type: 'add', toGroup: 'My Group', fromGroups: [] }]);
  assert.deepEqual(r.keeps, [{ appid: 3, name: 'Gamma', group: 'Old' }]);
  assert.deepEqual(r.missingSuggestion, []);
});

test('buildSuggestionOps：首次审视的保留 / 换组 / 新分组分别落入 keeps 与 ops', () => {
  // 整页 grouped 范围：2 保留当前分组 Old → keep；3 从 Old 换到新组 Fresh → move
  const g = buildSuggestionOps({ pendingNew, pendingGrouped, suggestions, scope: 'grouped' });
  assert.deepEqual(g.keeps, [{ appid: 2, name: 'Beta', group: 'Old' }]);
  assert.deepEqual(g.ops, [{ appid: 3, name: 'Gamma', type: 'move', toGroup: 'Fresh', fromGroups: ['Old'] }]);
  // scope=new：只处理新游戏，没有分组名的 9 记入 missingSuggestion
  const n = buildSuggestionOps({ pendingNew, pendingGrouped, suggestions, scope: 'new' });
  assert.deepEqual(n.ops, [{ appid: 1, name: 'Alpha', type: 'add', toGroup: 'Action', fromGroups: [] }]);
  assert.deepEqual(n.missingSuggestion, [{ appid: 9, name: 'NoGroup' }]);
});

test('buildSuggestionOps：grouped-keeps 只归档保留项；overrides 把换组项改成保留时也能归档', () => {
  const only = buildSuggestionOps({ pendingNew, pendingGrouped, suggestions, scope: 'grouped-keeps' });
  assert.deepEqual(only.ops, []);
  assert.deepEqual(only.keeps, [{ appid: 2, name: 'Beta', group: 'Old' }]);

  const withOv = buildSuggestionOps({
    pendingNew,
    pendingGrouped,
    suggestions,
    scope: 'grouped-keeps',
    overrides: { 3: 'Old' },
  });
  assert.deepEqual(withOv.ops, []);
  assert.deepEqual(
    withOv.keeps.map((k) => k.appid),
    [2, 3],
  );

  // 没有指定范围也没有 appids → 报错
  assert.throws(() => buildSuggestionOps({ pendingNew, pendingGrouped, suggestions }), (e) => e.code === 'BAD_REQUEST');
});

import test from 'node:test';
import assert from 'node:assert/strict';
import {
  REMOVED_NAME_FALLBACK,
  fallbackRemovedName,
  resolveRemovedNames,
  ensureRemovedNames,
} from '../server/appnames.js';

function fakeFetch(handler) {
  const calls = [];
  const fn = async (url, opt) => {
    calls.push(String(url));
    return handler(String(url), opt);
  };
  fn.calls = calls;
  return fn;
}

test('resolveRemovedNames: 商店名称解析成功、下架 appid 用兜底名、查不到的不写入', async () => {
  const fetchImpl = fakeFetch(async (url) => {
    const id = new URL(url).searchParams.get('appids');
    if (id === '282800') return { ok: true, status: 200, json: async () => ({ 282800: { success: true, data: { name: '100% Orange Juice' } } }) };
    if (id === '34330') return { ok: true, status: 200, json: async () => ({ 34330: { success: true, data: { name: 'Total War: SHOGUN 2' } } }) };
    if (id === '760080') throw new Error('兜底 appid 不应发请求');
    return { ok: true, status: 200, json: async () => ({ [id]: { success: false } }) }; // 已下架
  });
  const out = await resolveRemovedNames([282800, 34330, 760080, 999999, 282800], { fetchImpl, concurrency: 2 });
  assert.equal(out.get(282800), '100% Orange Juice');
  assert.equal(out.get(34330), 'Total War: SHOGUN 2');
  assert.equal(out.get(760080), REMOVED_NAME_FALLBACK[760080]);
  assert.equal(out.has(999999), false);
  assert.equal(fetchImpl.calls.length, 3); // 999999 一次、两个成功各一次；兜底与重复 appid 不发请求
  assert.equal(fallbackRemovedName(956100), "Lovers ' Smiles");
  assert.equal(fallbackRemovedName(1), '');
});

test('resolveRemovedNames: 网络失败静默跳过并回调，不抛错', async () => {
  const errors = [];
  const fetchImpl = fakeFetch(async () => {
    throw new Error('timeout');
  });
  const out = await resolveRemovedNames([123], { fetchImpl, onError: (id, e) => errors.push([id, e.message]) });
  assert.equal(out.size, 0);
  assert.equal(fetchImpl.calls.length, 2); // 每个 appid 重试一次
  assert.deepEqual(errors, [[123, 'timeout']]);
});

test('ensureRemovedNames: 只请求未缓存的 appid，写入缓存并清理已不在残留列表的旧键', async () => {
  const db = {
    removedNames: {
      10: { appid: 10, name: 'Cached Game', at: '2026-12-18T00:00:00.000Z' },
      77: { appid: 77, name: 'Old Removed', at: '2026-12-18T00:00:00.000Z' },
    },
  };
  const fetchImpl = fakeFetch(async (url) => {
    const id = new URL(url).searchParams.get('appids');
    return { ok: true, status: 200, json: async () => ({ [id]: { success: true, data: { name: 'New Name ' + id } } }) };
  });
  const n = await ensureRemovedNames(db, [10, 20, '20'], { fetchImpl, now: '2026-12-19T12:00:00.000Z' });
  assert.equal(n, 1); // 只有 20 需要新查
  assert.equal(fetchImpl.calls.length, 1);
  assert.deepEqual(db.removedNames['10'], { appid: 10, name: 'Cached Game', at: '2026-12-18T00:00:00.000Z' });
  assert.deepEqual(db.removedNames['20'], { appid: 20, name: 'New Name 20', at: '2026-12-19T12:00:00.000Z' });
  assert.equal(db.removedNames['77'], undefined); // 不再残留的旧缓存被清理

  // 第二次全部命中缓存，不再发请求
  const n2 = await ensureRemovedNames(db, [10, 20], { fetchImpl });
  assert.equal(n2, 0);
  assert.equal(fetchImpl.calls.length, 1);
});

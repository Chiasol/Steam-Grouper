import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import { familyTokenInfo, pickSharedGames, pullFamilyLibrary, loadFamilyForScan, testFamilyConnection } from '../server/family.js';

function makeJwt(payload) {
  const b64 = (o) => Buffer.from(JSON.stringify(o)).toString('base64url');
  return `${b64({ alg: 'HS256', typ: 'JWT' })}.${b64(payload)}.sig`;
}

const ME = '76561198411460354';

test('familyTokenInfo: 有效 / 过期 / 格式错误 / 空', () => {
  const now = 1_800_000_000_000;
  const good = makeJwt({ sub: ME, exp: Math.floor(now / 1000) + 3600 });
  const g = familyTokenInfo(good, now);
  assert.equal(g.present, true);
  assert.equal(g.ok, true);
  assert.equal(g.steamId, ME);
  assert.equal(g.exp, Math.floor(now / 1000) + 3600);

  const expired = familyTokenInfo(good, now + 7200_000);
  assert.equal(expired.present, true);
  assert.equal(expired.ok, false);
  assert.equal(expired.expired, true);
  assert.match(expired.error, /过期/);

  const bad = familyTokenInfo('not-a-jwt', now);
  assert.equal(bad.ok, false);
  assert.equal(bad.expired, false);

  const empty = familyTokenInfo('', now);
  assert.equal(empty.present, false);
  assert.equal(empty.ok, false);
});

test('pickSharedGames: 排除自己拥有的、被排除/不可共享的，保留可玩的共享游戏并去重', () => {
  const apps = [
    { appid: 10, name: 'OwnGame', owner_steamids: [ME], exclude_reason: 0, rt_playtime: 100 },
    { appid: 11, name: 'OwnAndShared', owner_steamids: ['111', ME], exclude_reason: 0 },
    { appid: 12, name: 'SharedGame', owner_steamids: ['222'], exclude_reason: 0, rt_playtime: 45 },
    { appid: 13, name: 'OwnerExcluded', owner_steamids: ['222'], exclude_reason: 1 },
    { appid: 14, name: 'RegionLocked', owner_steamids: ['222'], exclude_reason: 3 },
    { appid: 15, name: 'SharedNoReasonField', owner_steamids: ['222'] },
    { appid: 15, name: 'SharedNoReasonField', owner_steamids: ['222'] },
    { appid: 'bad', name: 'Bad' },
  ];
  const out = pickSharedGames(apps, { mySteamId: ME });
  assert.deepEqual(out.map((g) => g.appid), [12, 15]);
  assert.deepEqual(out[0], { appid: 12, name: 'SharedGame', playtime: 45 });
  assert.deepEqual(out[1], { appid: 15, name: 'SharedNoReasonField', playtime: 0 });
});

test('pickSharedGames: 自有以 GetOwnedGames 为准，owner_steamids 含本人但不在自有列表的共享游戏仍算家庭库', () => {
  const apps = [
    { appid: 10, name: 'OwnGame', owner_steamids: [ME], exclude_reason: 0, rt_playtime: 100 },
    // 双影奇境的情形：owner_steamids 同时列了本人和实际拥有者，但 GetOwnedGames 里没有
    { appid: 2001120, name: '双影奇境', owner_steamids: [ME, '111'], exclude_reason: 0, rt_playtime: 936 },
    { appid: 12, name: 'SharedGame', owner_steamids: ['222'], exclude_reason: 0, rt_playtime: 45 },
    { appid: 13, name: 'OwnerExcluded', owner_steamids: ['222'], exclude_reason: 1 },
  ];
  const out = pickSharedGames(apps, { ownedIds: new Set([10]) });
  assert.deepEqual(out.map((g) => g.appid), [2001120, 12]);
  assert.equal(out[0].name, '双影奇境');
  assert.equal(out[0].playtime, 936);
});

function startFamilyApi(handler) {
  return new Promise((resolve) => {
    const srv = http.createServer((req, res) => {
      const u = new URL(req.url, 'http://127.0.0.1');
      const r = handler(u);
      res.writeHead(r.status || 200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify(r.body));
    });
    srv.listen(0, '127.0.0.1', () => resolve({ srv, base: `http://127.0.0.1:${srv.address().port}` }));
  });
}

test('loadFamilyForScan: 成功读取共享库并写入缓存，只把别人共享且可玩的算家庭库', async () => {
  let seenGroupQuery = null;
  let seenLibQuery = null;
  const { srv, base } = await startFamilyApi((u) => {
    if (u.pathname.includes('GetFamilyGroupForUser')) {
      seenGroupQuery = Object.fromEntries(u.searchParams);
      return {
        body: {
          response: {
            family_groupid: '5335050',
            family_group: { name: 'Game_Group', members: [{ steamid: ME }, { steamid: '111' }, { steamid: '222' }] },
          },
        },
      };
    }
    if (u.pathname.includes('GetSharedLibraryApps')) {
      seenLibQuery = Object.fromEntries(u.searchParams);
      return {
        body: {
          response: {
            apps: [
              { appid: 1, name: 'MyOwn', owner_steamids: [ME], exclude_reason: 0 },
              { appid: 2, name: 'Shared A', owner_steamids: ['111'], exclude_reason: 0, rt_playtime: 120 },
              { appid: 3, name: 'Blocked', owner_steamids: ['222'], exclude_reason: 1 },
            ],
          },
        },
      };
    }
    return { status: 404, body: {} };
  });
  try {
    const token = makeJwt({ sub: ME, exp: Math.floor(Date.now() / 1000) + 3600 });
    const config = { familyToken: token, steamId64: ME };
    const db = {};
    const r = await loadFamilyForScan(config, db, { apiBase: base, now: Date.parse('2026-12-19T03:00:00Z') });
    assert.equal(r.source, 'api');
    assert.deepEqual(r.notes, []);
    assert.deepEqual(r.apps, [{ appid: 2, name: 'Shared A', playtime: 120 }]);
    assert.equal(seenGroupQuery.access_token, token);
    assert.equal(seenGroupQuery.steamid, ME);
    assert.equal(seenLibQuery.family_groupid, '5335050');
    assert.equal(seenLibQuery.include_own, 'true');
    assert.equal(seenLibQuery.include_excluded, 'true');
    assert.equal(db.family.groupId, '5335050');
    assert.equal(db.family.groupName, 'Game_Group');
    assert.equal(db.family.memberCount, 3);
    assert.equal(db.family.fetchedAt, '2026-12-19T03:00:00.000Z');
    assert.deepEqual(db.family.apps, [{ appid: 2, name: 'Shared A', playtime: 120 }]);
  } finally {
    srv.close();
  }
});

test('loadFamilyForScan: 没令牌不启用家庭库（即使有缓存）；令牌过期/接口 401 时沿用缓存并给出提示', async () => {
  const cached = {
    fetchedAt: '2026-12-18T03:00:00.000Z',
    groupId: '5335050',
    groupName: 'Game_Group',
    memberCount: 3,
    apps: [{ appid: 2, name: 'Shared A', playtime: 120 }],
  };
  // 没令牌（清空令牌 = 停用家庭库）：返回空列表，不提示
  {
    const db = { family: { ...cached } };
    const r = await loadFamilyForScan({ familyToken: '', steamId64: ME }, db);
    assert.equal(r.source, 'none');
    assert.deepEqual(r.notes, []);
    assert.deepEqual(r.apps, []);
  }
  // 没令牌 + 没缓存：静默跳过
  {
    const r = await loadFamilyForScan({ familyToken: '', steamId64: ME }, {});
    assert.equal(r.source, 'none');
    assert.deepEqual(r.apps, []);
    assert.deepEqual(r.notes, []);
  }
  // 令牌过期（本地即可判断，不发请求）
  {
    const db = { family: { ...cached } };
    const expired = makeJwt({ sub: ME, exp: 1 });
    const r = await loadFamilyForScan({ familyToken: expired, steamId64: ME }, db);
    assert.equal(r.source, 'cache');
    assert.deepEqual(r.apps, cached.apps);
    assert.equal(r.notes.length, 1);
    assert.match(r.notes[0], /令牌已过期/);
    assert.match(r.notes[0], /沿用 2026-12-18 的缓存/);
    assert.equal(db.family.fetchedAt, cached.fetchedAt); // 缓存未被覆盖
  }
  // 接口返回 401：沿用缓存并提示
  {
    const { srv, base } = await startFamilyApi(() => ({ status: 401, body: {} }));
    try {
      const db = { family: { ...cached } };
      const token = makeJwt({ sub: ME, exp: Math.floor(Date.now() / 1000) + 3600 });
      const r = await loadFamilyForScan({ familyToken: token, steamId64: ME }, db, { apiBase: base });
      assert.equal(r.source, 'cache');
      assert.deepEqual(r.apps, cached.apps);
      assert.match(r.notes[0], /401/);
      assert.match(r.notes[0], /沿用 2026-12-18 的缓存/);
    } finally {
      srv.close();
    }
  }
});

test('pullFamilyLibrary / testFamilyConnection: 令牌账户与 SteamID64 不一致、非家庭组成员、连接成功', async () => {
  const token = makeJwt({ sub: ME, exp: Math.floor(Date.now() / 1000) + 3600 });
  // SteamID64 不一致（不发请求）
  await assert.rejects(
    () => pullFamilyLibrary({ familyToken: token, steamId64: '76561198000000000' }),
    /不一致/,
  );

  // 非成员
  {
    const { srv, base } = await startFamilyApi(() => ({ body: { response: { is_not_member_of_any_group: true } } }));
    try {
      const r = await pullFamilyLibrary({ familyToken: token, steamId64: ME }, { apiBase: base });
      assert.equal(r.isMember, false);
      const t = await testFamilyConnection(token, ME, { apiBase: base });
      assert.equal(t.ok, false);
      assert.match(t.error, /不在 Steam 家庭组/);
    } finally {
      srv.close();
    }
  }

  // 成功
  {
    const { srv, base } = await startFamilyApi((u) => {
      if (u.pathname.includes('GetFamilyGroupForUser')) {
        return { body: { response: { family_groupid: '99', family_group: { name: 'G', members: [{ steamid: ME }, { steamid: '111' }] } } } };
      }
      return { body: { response: { apps: [{ appid: 7, name: 'Shared', owner_steamids: ['111'], exclude_reason: 0, rt_playtime: 30 }] } } };
    });
    try {
      const r = await pullFamilyLibrary({ familyToken: token, steamId64: ME }, { apiBase: base });
      assert.equal(r.isMember, true);
      assert.deepEqual(r.apps, [{ appid: 7, name: 'Shared', playtime: 30 }]);
      const t = await testFamilyConnection(token, ME, { apiBase: base });
      assert.equal(t.ok, true);
      assert.match(t.message, /家庭组「G」2 人/);
      assert.match(t.message, /共享给你 1 款/);
    } finally {
      srv.close();
    }
  }
});

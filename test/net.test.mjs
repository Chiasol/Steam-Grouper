import test from 'node:test';
import assert from 'node:assert/strict';
import {
  parseProxyUrl,
  parseProxyServer,
  detectWindowsSystemProxy,
  resolveProxySetting,
  configureProxy,
  getProxyInfo,
  fetchWithRetry,
  netErrorReason,
} from '../server/net.js';

function fakeRes(status, body = '') {
  return {
    status,
    ok: status >= 200 && status < 300,
    body: { cancel() {} },
    async json() {
      return JSON.parse(body || '{}');
    },
    async text() {
      return body;
    },
  };
}

test('parseProxyUrl / parseProxyServer：补全协议、拆分 http=/https=、拒绝 socks', () => {
  assert.equal(parseProxyUrl('127.0.0.1:7897'), 'http://127.0.0.1:7897');
  assert.equal(parseProxyUrl('http://127.0.0.1:7897'), 'http://127.0.0.1:7897');
  assert.equal(parseProxyUrl('https://proxy.local:8443/'), 'https://proxy.local:8443');
  assert.equal(parseProxyUrl('socks5://127.0.0.1:1080'), '');
  assert.equal(parseProxyUrl('not a proxy'), '');

  assert.equal(parseProxyServer('127.0.0.1:7897'), 'http://127.0.0.1:7897');
  assert.equal(parseProxyServer('http=127.0.0.1:8080;https=127.0.0.1:8443'), 'http://127.0.0.1:8443');
  assert.equal(parseProxyServer('ftp=127.0.0.1:2121;http=127.0.0.1:8080'), 'http://127.0.0.1:8080');
  assert.equal(parseProxyServer('socks=127.0.0.1:1080'), '');
  assert.equal(parseProxyServer(''), '');
});

test('detectWindowsSystemProxy：读取注册表 ProxyEnable / ProxyServer', () => {
  const sample = `
HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings
    ProxyEnable    REG_DWORD    0x1
    ProxyServer    REG_SZ    127.0.0.1:7897
    ProxyOverride    REG_SZ    localhost;127.*
`;
  const fake = () => sample;
  assert.equal(detectWindowsSystemProxy({ execFileSyncImpl: fake }), 'http://127.0.0.1:7897');

  const disabled = sample.replace('0x1', '0x0');
  assert.equal(detectWindowsSystemProxy({ execFileSyncImpl: () => disabled }), '');
  assert.equal(detectWindowsSystemProxy({ execFileSyncImpl: () => { throw new Error('no reg'); } }), '');
});

test('resolveProxySetting：设置页 > 环境变量 > 系统代理 > 直连', () => {
  const opts = { env: { HTTPS_PROXY: 'http://127.0.0.1:7890' }, platform: 'linux' };

  // 设置页明确指定优先
  assert.deepEqual(resolveProxySetting('http://127.0.0.1:7897', opts), {
    proxyUrl: 'http://127.0.0.1:7897',
    source: 'config',
    note: '',
  });
  // direct / off 强制直连，不读环境或系统代理
  assert.equal(resolveProxySetting('direct', { ...opts, platform: 'win32', detectSystemProxy: () => 'http://127.0.0.1:7897' }).source, 'off');
  assert.equal(resolveProxySetting('direct', opts).proxyUrl, '');
  assert.equal(resolveProxySetting('off', opts).proxyUrl, '');
  // 不支持的类型或坏地址回退直连并说明
  const bad = resolveProxySetting('socks5://127.0.0.1:1080', opts);
  assert.equal(bad.proxyUrl, '');
  assert.match(bad.note, /SOCKS/);
  assert.match(resolveProxySetting('not a url', opts).note, /格式不对/);

  // 空值 = 自动：环境变量优先
  assert.deepEqual(resolveProxySetting('', opts), {
    proxyUrl: 'http://127.0.0.1:7890',
    source: 'env:HTTPS_PROXY',
    note: '',
  });
  // SG_PROXY 排在最前
  assert.equal(resolveProxySetting('', { env: { SG_PROXY: 'http://127.0.0.1:7891', HTTPS_PROXY: 'http://127.0.0.1:7890' } }).source, 'env:SG_PROXY');

  // 启动器读到的系统代理（SG_SYSTEM_PROXY）在环境变量之后生效
  const fromLauncher = resolveProxySetting('', { env: { SG_SYSTEM_PROXY: 'http://127.0.0.1:7897' }, platform: 'win32', detectSystemProxy: () => '' });
  assert.deepEqual(fromLauncher, { proxyUrl: 'http://127.0.0.1:7897', source: 'system', note: '' });
  assert.equal(resolveProxySetting('', { env: { SG_SYSTEM_PROXY: 'http://127.0.0.1:7897', HTTPS_PROXY: 'http://127.0.0.1:7890' } }).source, 'env:HTTPS_PROXY');

  // 没有环境变量时读 Windows 系统代理
  const sys = resolveProxySetting('', {
    env: {},
    platform: 'win32',
    detectSystemProxy: () => 'http://127.0.0.1:7897',
  });
  assert.deepEqual(sys, { proxyUrl: 'http://127.0.0.1:7897', source: 'system', note: '' });

  // 什么都没有 → 直连
  assert.deepEqual(resolveProxySetting('', { env: {}, platform: 'win32', detectSystemProxy: () => '' }), {
    proxyUrl: '',
    source: 'direct',
    note: '',
  });
});

test('fetchWithRetry：超时后重试成功；429/5xx 重试；4xx 不重试；用尽后抛错', async () => {
  // 1) 第一次超时，第二次成功
  {
    let calls = 0;
    const sleeps = [];
    const fetchImpl = async () => {
      calls++;
      if (calls === 1) {
        const e = new Error('The operation was aborted due to timeout');
        e.name = 'TimeoutError';
        throw e;
      }
      return fakeRes(200, '{"ok":true}');
    };
    const r = await fetchWithRetry('https://example.test/a', {}, { fetchImpl, attempts: 3, timeoutMs: 5000, delayMs: 10, sleep: async (ms) => sleeps.push(ms) });
    assert.equal(r.status, 200);
    assert.equal(calls, 2);
    assert.deepEqual(sleeps, [10]);
  }

  // 2) 503 两次后成功（尝试 3 次）
  {
    let calls = 0;
    const fetchImpl = async () => {
      calls++;
      return calls < 3 ? fakeRes(503) : fakeRes(200);
    };
    const r = await fetchWithRetry('u', {}, { fetchImpl, attempts: 3, delayMs: 1, sleep: async () => {} });
    assert.equal(r.status, 200);
    assert.equal(calls, 3);
  }

  // 3) 403 不重试
  {
    let calls = 0;
    const fetchImpl = async () => {
      calls++;
      return fakeRes(403);
    };
    const r = await fetchWithRetry('u', {}, { fetchImpl, attempts: 3, delayMs: 1, sleep: async () => {} });
    assert.equal(r.status, 403);
    assert.equal(calls, 1);
  }

  // 4) 一直 500：重试用完后返回最后一次响应
  {
    let calls = 0;
    const fetchImpl = async () => {
      calls++;
      return fakeRes(500);
    };
    const r = await fetchWithRetry('u', {}, { fetchImpl, attempts: 3, delayMs: 1, sleep: async () => {} });
    assert.equal(r.status, 500);
    assert.equal(calls, 3);
  }

  // 5) 一直超时：抛出并带 attempts
  {
    let calls = 0;
    const fetchImpl = async () => {
      calls++;
      const e = new Error('timeout');
      e.name = 'TimeoutError';
      throw e;
    };
    await assert.rejects(
      () => fetchWithRetry('u', {}, { fetchImpl, attempts: 3, delayMs: 1, sleep: async () => {} }),
      (e) => e.name === 'TimeoutError' && e.attempts === 3,
    );
    assert.equal(calls, 3);
  }

  // 6) 外部 signal 已中止：不重试直接抛
  {
    const ac = new AbortController();
    ac.abort();
    let calls = 0;
    const fetchImpl = async () => {
      calls++;
      throw Object.assign(new Error('aborted'), { name: 'AbortError' });
    };
    await assert.rejects(
      () => fetchWithRetry('u', { signal: ac.signal }, { fetchImpl, attempts: 3, delayMs: 1, sleep: async () => {} }),
      (e) => e.name === 'AbortError',
    );
    assert.equal(calls, 1);
  }
});

test('netErrorReason：超时 / 连接失败等给出简短中文原因', () => {
  const timeout = Object.assign(new Error('aborted'), { name: 'TimeoutError' });
  assert.equal(netErrorReason(timeout), '连接超时');
  const refused = Object.assign(new TypeError('fetch failed'), { cause: { code: 'ECONNREFUSED' } });
  assert.equal(netErrorReason(refused), '连接被拒绝');
  const dns = Object.assign(new TypeError('fetch failed'), { cause: { code: 'ENOTFOUND' } });
  assert.equal(netErrorReason(dns), '域名解析失败');
  const reset = Object.assign(new TypeError('fetch failed'), { cause: { code: 'UND_ERR_CONNECT_TIMEOUT' } });
  assert.equal(netErrorReason(reset), '连接超时');
});

test('configureProxy：安装 undici 后创建/撤掉代理，direct 恢复直连', async () => {
  const info = await configureProxy('http://127.0.0.1:7897');
  assert.equal(info.source, 'config');
  assert.equal(info.proxyUrl, 'http://127.0.0.1:7897');
  assert.equal(info.active, true, info.error);
  assert.equal(info.error, '');

  const off = await configureProxy('direct');
  assert.equal(off.active, false);
  assert.equal(off.proxyUrl, '');
  assert.equal(getProxyInfo().active, false);

  // 空值且传入空环境 + 非 Windows：直连
  const auto = await configureProxy('', { env: {}, platform: 'linux' });
  assert.equal(auto.source, 'direct');
  assert.equal(auto.active, false);
});

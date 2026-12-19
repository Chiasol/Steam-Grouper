import test from 'node:test';
import assert from 'node:assert/strict';
import { checkApiRequest, hostNameOf, isAllowedHost, isAllowedOrigin } from '../server/security.js';

const OK_HEADERS = {
  host: '127.0.0.1:5178',
  'content-type': 'application/json',
  origin: 'http://127.0.0.1:5178',
  'x-sg-token': 'tok-123',
};

test('Host 白名单：只接受本机地址，DNS rebinding 域名被拒', () => {
  assert.equal(hostNameOf('127.0.0.1:5178'), '127.0.0.1');
  assert.equal(hostNameOf('localhost:5178'), 'localhost');
  assert.equal(hostNameOf('[::1]:5178'), '[::1]');
  assert.equal(isAllowedHost('127.0.0.1:5178'), true);
  assert.equal(isAllowedHost('localhost'), true);
  assert.equal(isAllowedHost('[::1]:5178'), true);
  assert.equal(isAllowedHost('evil.example:5178'), false);
  assert.equal(isAllowedHost(''), false);
  const r = checkApiRequest({ method: 'GET', headers: { host: 'evil.example' }, token: 'tok-123' });
  assert.equal(r.ok, false);
  assert.equal(r.status, 403);
  assert.equal(r.code, 'BAD_HOST');
});

test('写请求防护：必须 application/json + 同源 Origin + 正确令牌', () => {
  // GET 只要 Host 合法，不要求令牌
  assert.equal(checkApiRequest({ method: 'GET', headers: { host: '127.0.0.1:5178' }, token: 'tok-123' }).ok, true);
  // 非 JSON（跨站表单可直接发出）一律拒绝
  const plain = checkApiRequest({
    method: 'POST',
    headers: { ...OK_HEADERS, 'content-type': 'text/plain' },
    token: 'tok-123',
  });
  assert.equal(plain.ok, false);
  assert.equal(plain.status, 415);
  assert.equal(plain.code, 'BAD_CONTENT_TYPE');
  const noType = checkApiRequest({ method: 'POST', headers: { host: '127.0.0.1:5178', 'x-sg-token': 'tok-123' }, token: 'tok-123' });
  assert.equal(noType.code, 'BAD_CONTENT_TYPE');
  // 跨站 Origin
  const badOrigin = checkApiRequest({ method: 'POST', headers: { ...OK_HEADERS, origin: 'http://evil.example' }, token: 'tok-123' });
  assert.equal(badOrigin.ok, false);
  assert.equal(badOrigin.status, 403);
  assert.equal(badOrigin.code, 'BAD_ORIGIN');
  assert.equal(isAllowedOrigin('https://127.0.0.1:5178', '127.0.0.1:5178'), false);
  // 缺令牌 / 错令牌 / 服务端未生成令牌
  for (const headers of [{ ...OK_HEADERS, 'x-sg-token': '' }, { ...OK_HEADERS, 'x-sg-token': 'wrong' }]) {
    const r = checkApiRequest({ method: 'POST', headers, token: 'tok-123' });
    assert.equal(r.ok, false);
    assert.equal(r.code, 'BAD_TOKEN');
    assert.equal(r.status, 403);
  }
  assert.equal(checkApiRequest({ method: 'POST', headers: OK_HEADERS, token: '' }).code, 'BAD_TOKEN');
  // DELETE / PUT 也按写请求处理
  for (const method of ['POST', 'PUT', 'DELETE', 'PATCH']) {
    assert.equal(checkApiRequest({ method, headers: OK_HEADERS, token: 'tok-123' }).ok, true);
    const bare = checkApiRequest({ method, headers: { host: '127.0.0.1:5178' }, token: 'tok-123' });
    assert.equal(bare.ok, false);
    assert.equal(bare.code, 'BAD_CONTENT_TYPE');
    const noToken = checkApiRequest({
      method,
      headers: { host: '127.0.0.1:5178', 'content-type': 'application/json' },
      token: 'tok-123',
    });
    assert.equal(noToken.ok, false);
    assert.equal(noToken.code, 'BAD_TOKEN');
  }
  // 带 charset 的 JSON 也接受
  const charset = checkApiRequest({
    method: 'POST',
    headers: { ...OK_HEADERS, 'content-type': 'application/json; charset=utf-8' },
    token: 'tok-123',
  });
  assert.equal(charset.ok, true);
  // 本机脚本（无 Origin）带正确令牌允许
  const { origin, ...noOrigin } = OK_HEADERS;
  assert.equal(checkApiRequest({ method: 'POST', headers: noOrigin, token: 'tok-123' }).ok, true);
});

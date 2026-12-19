import test from 'node:test';
import assert from 'node:assert/strict';
import { sanitizeConfigForExport, importConfigFromFile, SENSITIVE_CONFIG_FIELDS } from '../server/config-io.js';
import { defaultConfig } from '../server/store.js';

const STEAM_ID = '76561198012345678';

test('导出：清空所有密钥与个人标识，其余设置保留并带格式标记', () => {
  const cfg = {
    ...defaultConfig(),
    steamId64: STEAM_ID,
    steamApiKey: 'steam-secret-key',
    leveldbUser: '1070096371',
    familyToken: 'eyJfamily-secret',
    ignoreCollections: ['收藏夹', '已隐藏', '测试分组'],
    scan: { groupedPerRun: 12, batchSize: 16, metaPerRun: 20 },
  };
  cfg.llm = { ...cfg.llm, baseUrl: 'https://api.deepseek.com/v1', model: 'deepseek-chat', apiKey: 'sk-llm-secret' };
  const out = sanitizeConfigForExport(cfg, '2026-12-19T00:00:00.000Z');
  assert.equal(out.format, 'steam-grouper-settings');
  assert.equal(out.version, 1);
  assert.equal(out.exportedAt, '2026-12-19T00:00:00.000Z');
  assert.equal(out.config.steamId64, '');
  assert.equal(out.config.steamApiKey, '');
  assert.equal(out.config.leveldbUser, '');
  assert.equal(out.config.familyToken, '');
  assert.equal(out.config.llm.apiKey, '');
  // 非密钥设置保留
  assert.equal(out.config.llm.model, 'deepseek-chat');
  assert.equal(out.config.scan.groupedPerRun, 12);
  assert.deepEqual(out.config.ignoreCollections, ['收藏夹', '已隐藏', '测试分组']);
  // 导出的 JSON 文本里不能出现任何敏感值
  const text = JSON.stringify(out);
  for (const secret of [STEAM_ID, 'steam-secret-key', 'sk-llm-secret', 'eyJfamily-secret', '1070096371']) {
    assert.equal(text.includes(secret), false, `导出内容不应包含 ${secret}`);
  }
  assert.deepEqual(SENSITIVE_CONFIG_FIELDS, ['steamId64', 'steamApiKey', 'leveldbUser', 'familyToken', 'llm.apiKey']);
});

test('导入：覆盖非密钥设置；导出文件里为空的密钥保留当前值，非空才覆盖', () => {
  const current = {
    ...defaultConfig(),
    steamId64: STEAM_ID,
    steamApiKey: 'cur-steam-key',
    familyToken: 'cur-family-token',
  };
  current.llm = { ...current.llm, apiKey: 'cur-llm-key', model: 'old-model' };

  const exported = sanitizeConfigForExport({
    ...current,
    engine: 'rules',
    ignoreCollections: ['收藏夹'],
    scan: { groupedPerRun: 5, batchSize: 10, metaPerRun: 0 },
    regroup: { rules: '按玩法分组', batchSize: 30, metaBudget: 60 },
    rules: { minScore: 0.35 },
    network: { proxy: 'http://127.0.0.1:7897' },
  });
  const r = importConfigFromFile(exported, current);
  assert.equal(r.ok, true);
  assert.equal(r.config.engine, 'rules');
  assert.deepEqual(r.config.ignoreCollections, ['收藏夹']);
  assert.equal(r.config.scan.groupedPerRun, 5);
  assert.equal(r.config.scan.batchSize, 10);
  assert.equal(r.config.regroup.batchSize, 30);
  assert.equal(r.config.regroup.rules, '按玩法分组');
  assert.equal(r.config.rules.minScore, 0.35);
  assert.equal(r.config.network.proxy, 'http://127.0.0.1:7897');
  // 密钥 / 个人标识：文件里为空，保留当前值
  assert.equal(r.config.steamId64, STEAM_ID);
  assert.equal(r.config.steamApiKey, 'cur-steam-key');
  assert.equal(r.config.familyToken, 'cur-family-token');
  assert.equal(r.config.llm.apiKey, 'cur-llm-key');
  assert.equal(r.config.llm.model, 'old-model');

  // 文件里明确填了新的密钥 / SteamID64 时才覆盖
  const withSecrets = {
    ...exported,
    config: {
      ...exported.config,
      steamId64: '76561198000000000',
      steamApiKey: ' new-steam-key ',
      leveldbUser: '999',
      llm: { ...exported.config.llm, apiKey: 'new-llm-key', baseUrl: 'https://api.openai.com/v1' },
    },
  };
  const r2 = importConfigFromFile(withSecrets, current);
  assert.equal(r2.ok, true);
  assert.equal(r2.config.steamId64, '76561198000000000');
  assert.equal(r2.config.steamApiKey, 'new-steam-key');
  assert.equal(r2.config.leveldbUser, '999');
  assert.equal(r2.config.llm.apiKey, 'new-llm-key');
  assert.equal(r2.config.llm.baseUrl, 'https://api.openai.com/v1');
  assert.equal(r2.config.familyToken, 'cur-family-token');

  // 裸配置对象（没有外层 format/config 包装）也接受
  const r3 = importConfigFromFile({ engine: 'llm', llm: { model: 'plain-model' } }, current);
  assert.equal(r3.ok, true);
  assert.equal(r3.config.engine, 'llm');
  assert.equal(r3.config.llm.model, 'plain-model');
});

test('导入：格式错误或字段校验失败时返回错误，不改动当前配置', () => {
  const current = defaultConfig();
  for (const bad of [null, undefined, [], 'text', 42]) {
    const r = importConfigFromFile(bad, current);
    assert.equal(r.ok, false);
    assert.ok(r.errors.length > 0);
    assert.deepEqual(r.config, current);
  }
  const badId = importConfigFromFile({ steamId64: 'abc' }, current);
  assert.equal(badId.ok, false);
  assert.match(badId.errors.join('；'), /17 位/);
  const badEngine = importConfigFromFile({ engine: 'magic' }, current);
  // 未知引擎被忽略而不是报错，引擎保持当前值
  assert.equal(badEngine.ok, true);
  assert.equal(badEngine.config.engine, current.engine);
  const badTpl = importConfigFromFile({ llm: { userPromptTemplate: '缺少占位符' } }, current);
  assert.equal(badTpl.ok, false);
  assert.match(badTpl.errors.join('；'), /\{\{games\}\}/);
});

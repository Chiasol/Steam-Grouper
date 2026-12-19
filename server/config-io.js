/**
 * 设置导出 / 导入（纯函数，便于单测）：
 * - 导出时清空密钥与个人标识（SteamID64 / API Key / 家庭库令牌 / 本地 LevelDB UID）
 * - 导入时密钥与个人标识类字段若为空则保留当前值，非密钥设置按文件覆盖
 */
import { mergeConfig, validateConfigForSave, defaultConfig } from './store.js';

export const SENSITIVE_CONFIG_FIELDS = ['steamId64', 'steamApiKey', 'leveldbUser', 'familyToken', 'llm.apiKey'];

export function sanitizeConfigForExport(config, now = new Date().toISOString()) {
  const base = mergeConfig(defaultConfig(), config || {});
  const out = {
    ...base,
    steamId64: '',
    steamApiKey: '',
    leveldbUser: '',
    familyToken: '',
    llm: { ...base.llm, apiKey: '' },
  };
  return {
    format: 'steam-grouper-settings',
    version: 1,
    exportedAt: now,
    note: '不含 SteamID64、Steam API Key、大模型 API Key、家庭库令牌；导入时这些字段保留目标电脑当前值。',
    config: out,
  };
}

function nonEmptyString(v) {
  return typeof v === 'string' && v.trim() ? v.trim() : '';
}

/**
 * 把导入文件合并到当前配置：
 * - 返回 { ok, config, errors, message }
 * - 允许传入原始导出文件（带 config 包装）或裸配置对象
 */
export function importConfigFromFile(payload, currentConfig) {
  const current = mergeConfig(defaultConfig(), currentConfig || {});
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    return { ok: false, errors: ['导入文件格式不正确：应为 JSON 对象。'], config: current };
  }
  const raw = payload.config && typeof payload.config === 'object' && !Array.isArray(payload.config) ? payload.config : payload;
  const clean = {};

  // 非敏感设置：原样交给 mergeConfig 白名单合并
  if (raw.engine === 'llm' || raw.engine === 'rules') clean.engine = raw.engine;
  if (raw.llm && typeof raw.llm === 'object' && !Array.isArray(raw.llm)) {
    const l = raw.llm;
    clean.llm = {};
    for (const k of ['baseUrl', 'model', 'temperature', 'timeoutMs', 'systemPrompt', 'userPromptTemplate', 'extraRules']) {
      if (l[k] !== undefined && l[k] !== null) clean.llm[k] = l[k];
    }
    const key = nonEmptyString(l.apiKey);
    if (key) clean.llm.apiKey = key;
  }
  if (raw.rules && typeof raw.rules === 'object') clean.rules = { minScore: raw.rules.minScore };
  if (raw.scan && typeof raw.scan === 'object') clean.scan = { ...raw.scan };
  if (Array.isArray(raw.ignoreCollections)) clean.ignoreCollections = raw.ignoreCollections;
  if (raw.regroup && typeof raw.regroup === 'object') clean.regroup = { ...raw.regroup };
  if (raw.network && typeof raw.network === 'object' && typeof raw.network.proxy === 'string') {
    clean.network = { proxy: raw.network.proxy };
  }
  // 敏感 / 个人标识字段：只有非空才覆盖，导出文件里为空时保留当前值
  for (const k of ['steamId64', 'steamApiKey', 'leveldbUser', 'familyToken']) {
    const v = nonEmptyString(raw[k]);
    if (v) clean[k] = v;
  }

  const errors = validateConfigForSave(clean);
  if (errors.length) return { ok: false, errors, config: current };
  const merged = mergeConfig(current, clean);
  return {
    ok: true,
    errors: [],
    config: merged,
    message: '已导入设置（密钥、SteamID64 等为空时保留当前值；其余设置已覆盖）。',
  };
}

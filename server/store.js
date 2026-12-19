import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { DATA_DIR, ensureDataDir } from './paths.js';
import {
  DEFAULT_SYSTEM_PROMPT,
  DEFAULT_USER_TEMPLATE,
  LEGACY_SYSTEM_PROMPTS,
  LEGACY_USER_TEMPLATES,
} from './prompts.js';

export const CONFIG_FILE = path.join(DATA_DIR, 'config.json');
export const DB_FILE = path.join(DATA_DIR, 'db.json');
export const DEFAULT_IGNORED_COMMUNITY = ['收藏夹', '已隐藏'];

export function defaultConfig() {
  return {
    steamId64: '',
    steamApiKey: '',
    leveldbUser: '',
    familyToken: '', // 家庭共享库令牌（access_token，网页会话 JWT，可选）
    engine: 'llm', // llm | rules
    llm: {
      baseUrl: 'https://api.deepseek.com/v1',
      model: 'deepseek-chat',
      apiKey: '',
      temperature: 0.2,
      timeoutMs: 120000,
      systemPrompt: DEFAULT_SYSTEM_PROMPT,
      userPromptTemplate: DEFAULT_USER_TEMPLATE,
      extraRules: '',
    },
    rules: { minScore: 0.1 },
    scan: { groupedPerRun: 20, batchSize: 20, metaPerRun: 36 },
    ignoreCollections: [...DEFAULT_IGNORED_COMMUNITY],
    regroup: { rules: '', batchSize: 24, metaBudget: 80 },
    network: { proxy: '' }, // '' = 自动跟随系统代理；'direct' = 强制直连；也可以填 http://主机:端口
  };
}

export function defaultDb() {
  return {
    version: 1,
    games: {},
    groups: [],
    lastScanAt: null,
    collectionsUserId: '',
    suggestions: {},
    suggestedOnce: {},
    ignoredGames: {},
    removedNames: {}, // 分组里已不在账户库存的残留 appid -> 名称缓存（只读展示用）
    family: null,
    metaCache: {},
    groupProfiles: {},
    regroupPlan: null, // 按规则重新生成的待确认方案（预览用，不写 Steam）
    applies: [], // 写入 Steam / 恢复备份的记录
    runs: [],
    warnings: [],
  };
}

export function readJsonFile(file, fallback) {
  try {
    const txt = fs.readFileSync(file, 'utf8');
    if (!txt.trim()) return fallback();
    const obj = JSON.parse(txt);
    return obj && typeof obj === 'object' ? obj : fallback();
  } catch {
    return fallback();
  }
}

export function writeJsonAtomic(file, obj) {
  ensureDataDir();
  const tmp = `${file}.${process.pid}.${Date.now()}.tmp`;
  fs.writeFileSync(tmp, JSON.stringify(obj, null, 2), 'utf8');
  fs.renameSync(tmp, file);
}

function clampInt(v, min, max, dflt) {
  const n = Number(v);
  if (!Number.isFinite(n)) return dflt;
  return Math.min(max, Math.max(min, Math.round(n)));
}

export function mergeConfig(base, patch) {
  const cfg = JSON.parse(JSON.stringify(base));
  if (!patch || typeof patch !== 'object') return cfg;
  for (const k of ['steamId64', 'steamApiKey', 'leveldbUser', 'familyToken']) {
    if (typeof patch[k] === 'string') cfg[k] = patch[k].trim();
  }
  if (patch.engine === 'llm' || patch.engine === 'rules') cfg.engine = patch.engine;
  if (patch.llm && typeof patch.llm === 'object') {
    const l = patch.llm;
    for (const k of ['baseUrl', 'model', 'apiKey', 'systemPrompt', 'userPromptTemplate', 'extraRules']) {
      if (typeof l[k] === 'string') cfg.llm[k] = k === 'apiKey' ? l[k].trim() : l[k];
    }
    if (l.temperature !== undefined) {
      const t = Number(l.temperature);
      if (Number.isFinite(t)) cfg.llm.temperature = Math.min(1.5, Math.max(0, t));
    }
    if (l.timeoutMs !== undefined) cfg.llm.timeoutMs = clampInt(l.timeoutMs, 10000, 600000, cfg.llm.timeoutMs);
  }
  if (patch.rules && patch.rules.minScore !== undefined) {
    const s = Number(patch.rules.minScore);
    if (Number.isFinite(s)) cfg.rules.minScore = Math.min(1, Math.max(0, s));
  }
  if (patch.scan && typeof patch.scan === 'object') {
    if (patch.scan.groupedPerRun !== undefined) cfg.scan.groupedPerRun = clampInt(patch.scan.groupedPerRun, 0, 500, cfg.scan.groupedPerRun);
    if (patch.scan.batchSize !== undefined) cfg.scan.batchSize = clampInt(patch.scan.batchSize, 5, 40, cfg.scan.batchSize);
    if (patch.scan.metaPerRun !== undefined) cfg.scan.metaPerRun = clampInt(patch.scan.metaPerRun, 0, 200, cfg.scan.metaPerRun);
  }
  if (Array.isArray(patch.ignoreCollections)) {
    cfg.ignoreCollections = [...new Set(patch.ignoreCollections.map((s) => String(s).trim()).filter(Boolean))];
  }
  if (patch.regroup && typeof patch.regroup === 'object') {
    if (typeof patch.regroup.rules === 'string') cfg.regroup.rules = patch.regroup.rules.slice(0, 6000);
    if (patch.regroup.batchSize !== undefined) {
      cfg.regroup.batchSize = clampInt(patch.regroup.batchSize, 8, 40, cfg.regroup.batchSize);
    }
    if (patch.regroup.metaBudget !== undefined) {
      cfg.regroup.metaBudget = clampInt(patch.regroup.metaBudget, 0, 300, cfg.regroup.metaBudget);
    }
  }
  if (patch.network && typeof patch.network === 'object' && typeof patch.network.proxy === 'string') {
    cfg.network.proxy = patch.network.proxy.trim().slice(0, 200);
  }
  return cfg;
}

export function validateConfigForSave(patch) {
  const errors = [];
  if (patch.steamId64 && !/^\d{17}$/.test(patch.steamId64)) errors.push('SteamID64 应为 17 位数字');
  if (patch.engine && !['llm', 'rules'].includes(patch.engine)) errors.push('未知的引擎类型');
  if (patch.llm && typeof patch.llm.userPromptTemplate === 'string') {
    const tpl = patch.llm.userPromptTemplate;
    if (tpl.trim() && !tpl.includes('{{games}}')) errors.push('用户提示词模板里必须保留 {{games}} 占位符');
  }
  return errors;
}

/** 旧版默认提示词（用户没改过）自动升级为当前默认，避免旧措辞继续影响建议 */
export function migratePrompts(cfg) {
  const l = cfg && cfg.llm;
  if (!l) return cfg;
  if (LEGACY_SYSTEM_PROMPTS.includes(String(l.systemPrompt || '').trim())) l.systemPrompt = DEFAULT_SYSTEM_PROMPT;
  if (LEGACY_USER_TEMPLATES.includes(String(l.userPromptTemplate || '').trim())) l.userPromptTemplate = DEFAULT_USER_TEMPLATE;
  return cfg;
}

export function loadConfig() {
  const raw = readJsonFile(CONFIG_FILE, () => ({}));
  return migratePrompts(mergeConfig(defaultConfig(), raw));
}

export function saveConfig(patch) {
  const cur = loadConfig();
  const next = mergeConfig(cur, patch);
  writeJsonAtomic(CONFIG_FILE, next);
  return next;
}

export function loadDb() {
  const raw = readJsonFile(DB_FILE, defaultDb);
  const db = { ...defaultDb(), ...raw };
  for (const k of ['games', 'suggestions', 'suggestedOnce', 'ignoredGames', 'removedNames', 'metaCache', 'groupProfiles']) {
    if (!db[k] || typeof db[k] !== 'object' || Array.isArray(db[k])) db[k] = {};
  }
  if (!Array.isArray(db.groups)) db.groups = [];
  if (db.family && typeof db.family !== 'object') db.family = null;
  if (!Array.isArray(db.runs)) db.runs = [];
  if (!Array.isArray(db.warnings)) db.warnings = [];
  if (!Array.isArray(db.applies)) db.applies = [];
  if (db.regroupPlan && typeof db.regroupPlan !== 'object') db.regroupPlan = null;
  return db;
}

export function saveDb(db) {
  writeJsonAtomic(DB_FILE, db);
}

/** 引擎签名：决定「什么时候该重新生成新游戏建议」的一部分 */
export function engineSignature(config) {
  // v2：分组名匹配忽略编号前缀、新分组名按现有编号规则补齐，旧建议下次扫描自动重算
  if (config.engine === 'rules') {
    return 'v2:rules:' + String(config.rules && config.rules.minScore);
  }
  const l = config.llm || {};
  return (
    'v2:llm:' +
    crypto
      .createHash('sha1')
      .update(
        [l.baseUrl || '', l.model || '', l.systemPrompt || '', l.userPromptTemplate || '', l.extraRules || ''].join('\u0001'),
      )
      .digest('hex')
      .slice(0, 12)
  );
}

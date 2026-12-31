/**
 * 端到端冒烟测试（真实 HTTP 服务 + 假 Steam 目录 + 无头 Edge/Chrome）：
 *   1) 页面加载、待处理两块卡片渲染、建议分组下拉列出全部分组、扫描历史无 tokens 列，无脚本错误
 *   2) 改卡片上的建议分组后「采用并写入」→ Steam 分组写入改过的组名 → 只撤销这次 → 恢复
 *   3) 按规则重置方案预览 → 确认写入 → 「只撤销这次重置」→ 分组与本地记录恢复
 *   4) 静态资源 / 模块加载正常；取消按钮空闲时隐藏
 * 运行：node scripts/e2e-smoke.mjs（需先构建 rust/target/release/sg-server.exe；没有可用浏览器时跳过并退出 0）
 */
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import http from 'node:http';
import crypto from 'node:crypto';
import { fileURLToPath } from 'node:url';

const ROOT_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const TMP = fs.mkdtempSync(path.join(os.tmpdir(), 'sg-e2e-'));
const DATA = path.join(TMP, 'data');
const STEAM = path.join(TMP, 'Steam');
const ACCOUNT = '52079950';
const STEAM_ID = '76561198012345678';
const CLOUD = path.join(STEAM, 'userdata', ACCOUNT, 'config', 'cloudstorage');
fs.mkdirSync(DATA, { recursive: true });
fs.mkdirSync(CLOUD, { recursive: true });
process.env.SG_DATA_DIR = DATA;
process.env.SG_STEAM_PATH = STEAM;
process.env.SG_ALLOW_STEAM_RUNNING = '1';

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
function fail(msg) {
  console.error('E2E 失败：' + msg);
  throw new Error(msg);
}
function assert(cond, msg) {
  if (!cond) fail(msg);
}

/* ---------- 假 Steam 数据 ---------- */
function collPair(id, name, added, version = 1) {
  const key = `user-collections.${id}`;
  return [
    key,
    {
      key,
      timestamp: 100,
      value: JSON.stringify({ id, name, added, removed: [] }),
      version: String(version),
      conflictResolutionMethod: 'custom',
      strMethodId: 'union-collections',
    },
  ];
}
fs.writeFileSync(
  path.join(CLOUD, 'cloud-storage-namespace-1.json'),
  JSON.stringify([
    collPair('favorite', '收藏夹', [999], 1),
    collPair('uc-g1', 'G1', [1, 2], 2),
    collPair('uc-g2', 'G2', [3], 3),
  ]),
);
fs.writeFileSync(path.join(CLOUD, 'cloud-storage-namespace-1.modified.json'), '[]');
fs.writeFileSync(path.join(CLOUD, 'cloud-storage-namespaces.json'), JSON.stringify([[1, '10']]));

const now = new Date().toISOString();
fs.writeFileSync(
  path.join(DATA, 'config.json'),
  JSON.stringify({
    steamId64: STEAM_ID,
    steamApiKey: 'test-key',
    engine: 'llm',
    llm: { baseUrl: 'http://127.0.0.1:1/v1', model: 'fake-model', apiKey: '', extraRules: '' },
    ignoreCollections: ['收藏夹', '已隐藏'],
    scan: { groupedPerRun: 20, batchSize: 20, metaPerRun: 36 },
    regroup: { rules: '', batchSize: 24, metaBudget: 80 },
    network: { proxy: 'direct' },
  }),
);
const sugg = (appid, name, mode, group, isNewGroup = false) => ({
  appid,
  name,
  mode,
  group,
  isNewGroup,
  confidence: 'high',
  reason: '测试建议：' + group,
  engine: 'llm',
  createdAt: now,
});
fs.writeFileSync(
  path.join(DATA, 'db.json'),
  JSON.stringify({
    version: 1,
    games: {
      1: { name: 'Alpha', playtime: 600 },
      2: { name: 'Beta', playtime: 500 },
      3: { name: 'Gamma', playtime: 400 },
      4: { name: 'Delta', playtime: 300 },
      5: { name: 'Epsilon', playtime: 200 },
      6: { name: 'Zeta', playtime: 100 },
    },
    groups: [
      { name: 'G1', appids: [1, 2] },
      { name: 'G2', appids: [3] },
    ],
    lastScanAt: now,
    suggestions: {
      1: sugg(1, 'Alpha', 'grouped', 'G2'),
      2: sugg(2, 'Beta', 'grouped', 'G1'),
      4: sugg(4, 'Delta', 'new', 'G2'),
      5: sugg(5, 'Epsilon', 'new', 'Fresh', true),
    },
    suggestedOnce: {},
    ignoredGames: {},
    metaCache: {},
    groupProfiles: {},
    runs: [
      {
        id: 'seed-run',
        at: now,
        engine: 'llm',
        owned: 6,
        familyCount: 0,
        newCount: 3,
        groupedSuggested: 3,
        groupedDeferred: 0,
        generated: 2,
        reused: 4,
        failed: 0,
        metaUsed: 0,
        notes: [],
      },
    ],
    warnings: [],
  }),
);

/* ---------- 定位浏览器 ---------- */
function findBrowser() {
  const cands =
    process.platform === 'win32'
      ? [
          process.env.SG_BROWSER_PATH,
          path.join(process.env['ProgramFiles(x86)'] || 'C:\\Program Files (x86)', 'Microsoft', 'Edge', 'Application', 'msedge.exe'),
          path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Microsoft', 'Edge', 'Application', 'msedge.exe'),
          path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Google', 'Chrome', 'Application', 'chrome.exe'),
        ]
      : ['/usr/bin/google-chrome', '/usr/bin/chromium', '/usr/bin/chromium-browser', '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'];
  return cands.find((p) => p && fs.existsSync(p));
}

/* ---------- 启动服务 ---------- */
const PORT = 5391;
const BASE = `http://127.0.0.1:${PORT}`;
const serverExe = [process.env.SG_EXE, 'rust/target/release/sg-server.exe', 'rust/target/debug/sg-server.exe']
  .filter(Boolean)
  .map((p) => path.resolve(ROOT_DIR, p))
  .find((p) => fs.existsSync(p));
if (!serverExe) {
  console.error('找不到 sg-server 可执行文件，请先执行 cargo build --release -p sg-server');
  process.exit(1);
}
const server = spawn(serverExe, [], {
  cwd: ROOT_DIR,
  env: { ...process.env, SG_DATA_DIR: DATA, SG_STEAM_PATH: STEAM, SG_ALLOW_STEAM_RUNNING: '1', SG_NO_OPEN: '1', SG_PORT: String(PORT) },
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverLog = '';
server.stdout.on('data', (d) => (serverLog += d));
server.stderr.on('data', (d) => (serverLog += d));

let browserProc = null;
let cdp = null;

async function cleanup() {
  try {
    if (cdp) cdp.ws.close();
  } catch {}
  try {
    browserProc && browserProc.kill();
  } catch {}
  try {
    server.kill();
  } catch {}
  await sleep(300);
  try {
    fs.rmSync(TMP, { recursive: true, force: true });
  } catch {}
}

async function waitFor(fn, { timeout = 15000, interval = 150, label = '条件' } = {}) {
  const start = Date.now();
  let lastErr = null;
  while (Date.now() - start < timeout) {
    try {
      const v = await fn();
      if (v) return v;
    } catch (e) {
      lastErr = e;
    }
    await sleep(interval);
  }
  fail(`等待超时：${label}${lastErr ? `（${lastErr.message}）` : ''}`);
}

/* ---------- 极简 CDP 客户端（Node 22 自带 WebSocket） ---------- */
class CDP {
  constructor(ws) {
    this.ws = ws;
    this.seq = 0;
    this.pending = new Map();
    this.handlers = new Map();
    ws.addEventListener('message', (ev) => {
      const msg = JSON.parse(String(ev.data));
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.error) reject(new Error(msg.error.message));
        else resolve(msg.result);
      } else if (msg.method) {
        for (const fn of this.handlers.get(msg.method) || []) fn(msg.params);
      }
    });
  }
  send(method, params = {}) {
    const id = ++this.seq;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
      setTimeout(() => {
        if (this.pending.has(id)) {
          this.pending.delete(id);
          reject(new Error(`CDP 超时：${method}`));
        }
      }, 15000);
    });
  }
  on(method, fn) {
    if (!this.handlers.has(method)) this.handlers.set(method, []);
    this.handlers.get(method).push(fn);
  }
  async eval(expression) {
    const r = await this.send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) {
      fail('页面脚本异常：' + (r.exceptionDetails.exception?.description || r.exceptionDetails.text) + ' @ ' + expression.slice(0, 80));
    }
    return r.result.value;
  }
}

const pageErrors = [];

async function connectBrowser() {
  const exe = findBrowser();
  if (!exe) return false;
  const dbgPort = 9300 + Math.floor(Math.random() * 500);
  const profile = path.join(TMP, 'browser-profile');
  browserProc = spawn(
    exe,
    [
      '--headless=new',
      `--remote-debugging-port=${dbgPort}`,
      `--user-data-dir=${profile}`,
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-gpu',
      '--disable-extensions',
      '--window-size=1280,1000',
      'about:blank',
    ],
    { stdio: 'ignore' },
  );
  const list = await waitFor(
    async () => {
      const r = await fetch(`http://127.0.0.1:${dbgPort}/json/list`);
      const arr = await r.json();
      return arr.find((t) => t.type === 'page') || null;
    },
    { timeout: 20000, label: '浏览器调试端口' },
  );
  const ws = new WebSocket(list.webSocketDebuggerUrl);
  await new Promise((res, rej) => {
    ws.addEventListener('open', res, { once: true });
    ws.addEventListener('error', () => rej(new Error('WebSocket 连接失败')), { once: true });
  });
  cdp = new CDP(ws);
  await cdp.send('Page.enable');
  await cdp.send('Runtime.enable');
  await cdp.send('Log.enable');
  cdp.on('Page.javascriptDialogOpening', () => {
    cdp.send('Page.handleJavaScriptDialog', { accept: true }).catch(() => {});
  });
  cdp.on('Runtime.exceptionThrown', (p) => {
    pageErrors.push(p.exceptionDetails?.exception?.description || p.exceptionDetails?.text || 'exception');
  });
  cdp.on('Log.entryAdded', (p) => {
    // 忽略封面图等网络资源加载失败（无外网时会大量出现），只关心脚本 / 页面自身错误
    if (!p.entry || p.entry.level !== 'error' || p.entry.source === 'network') return;
    if (/Failed to load resource/i.test(p.entry.text || '')) return;
    pageErrors.push('log: ' + p.entry.text);
  });
  return true;
}

/* ---------- 主流程 ---------- */
/* ---------- 读取假 Steam 文件与本地数据库的辅助函数（不依赖 Node 服务端代码） ---------- */
const MAIN_NS_FILE = 'cloud-storage-namespace-1.json';
const COLLECTION_PREFIX = 'user-collections.';
const NON_CUSTOM_IDS = new Set(['favorite', 'hidden']);

function sortUniqueNumbers(list) {
  return [...new Set((Array.isArray(list) ? list : []).map(Number).filter((n) => Number.isInteger(n) && n > 0))].sort((a, b) => a - b);
}

function parseEditableCollection(key, entry) {
  if (typeof key !== 'string' || !key.startsWith(COLLECTION_PREFIX)) return null;
  const keyId = key.slice(COLLECTION_PREFIX.length);
  if (!keyId || NON_CUSTOM_IDS.has(keyId) || keyId.startsWith('from-tag-')) return null;
  if (!entry || typeof entry !== 'object' || entry.is_deleted || typeof entry.value !== 'string') return null;
  let payload;
  try {
    payload = JSON.parse(entry.value);
  } catch {
    return null;
  }
  if (!payload || typeof payload !== 'object' || Array.isArray(payload) || !Array.isArray(payload.added)) return null;
  const id = String(payload.id ?? keyId).trim() || keyId;
  const name = String(payload.name ?? id).trim() || id;
  const removed = new Set(sortUniqueNumbers(payload.removed));
  return { key, id, name, appids: sortUniqueNumbers(payload.added).filter((n) => !removed.has(n)) };
}

function extractEditableCollections(pairs) {
  const out = [];
  for (const pair of Array.isArray(pairs) ? pairs : []) {
    if (!Array.isArray(pair) || pair.length < 2) continue;
    const c = parseEditableCollection(String(pair[0] ?? ''), pair[1]);
    if (c) out.push(c);
  }
  return out;
}

function readPairs() {
  return JSON.parse(fs.readFileSync(path.join(CLOUD, MAIN_NS_FILE), 'utf8'));
}

function steamCollections() {
  return extractEditableCollections(readPairs())
    .map((c) => `${c.name}:${c.appids.join(',')}`)
    .sort()
    .join('|');
}

const DB_FILE = path.join(DATA, 'db.json');
function loadDb() {
  return JSON.parse(fs.readFileSync(DB_FILE, 'utf8'));
}
function saveDb(db) {
  fs.writeFileSync(DB_FILE, JSON.stringify(db, null, 2));
}
function librarySignature(db) {
  const ignored = db.ignoredGames || {};
  const ids = Object.entries(db.games || {})
    .filter(([id, g]) => g && !ignored[id])
    .map(([id]) => Number(id))
    .sort((a, b) => a - b);
  return crypto.createHash('sha1').update(ids.join(',')).digest('hex').slice(0, 12);
}
function readManagedBaseSig() {
  const preserve = new Set(['收藏夹', '已隐藏']);
  const norm = (n) => String(n == null ? '' : n).replace(/\s+/g, ' ').trim();
  const managed = extractEditableCollections(readPairs())
    .filter((c) => !preserve.has(norm(c.name)))
    .map((c) => ({ id: c.id, name: norm(c.name), appids: sortUniqueNumbers(c.appids) }))
    .sort((a, b) => (a.id || a.name).localeCompare(b.id || b.name));
  return crypto.createHash('sha1').update(JSON.stringify(managed)).digest('hex').slice(0, 16);
}

let exitCode = 0;
try {
  await waitFor(() => fetch(`${BASE}/api/state`).then((r) => r.ok).catch(() => false), { label: '本地服务启动' });
  const st0 = await fetch(`${BASE}/api/state`).then((r) => r.json());
  assert(typeof st0.csrfToken === 'string' && st0.csrfToken.length >= 16, 'state 应返回 csrfToken');
  assert(!('estimate' in st0), 'state 不应再返回调用量粗估');
  assert(st0.history.length === 1 && !('tokensUsed' in st0.history[0]), '扫描历史不应再记录 tokensUsed');

  // 本地接口防护
  const noTok = await fetch(`${BASE}/api/apply/suggestions`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ appids: [1] }),
  });
  assert(noTok.status === 403 && (await noTok.json()).code === 'BAD_TOKEN', '缺少 X-SG-Token 的写请求应被 403 拒绝');
  const badOrigin = await fetch(`${BASE}/api/apply/suggestions`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Origin: 'http://evil.example', 'X-SG-Token': st0.csrfToken },
    body: JSON.stringify({ appids: [1] }),
  });
  assert(badOrigin.status === 403 && (await badOrigin.json()).code === 'BAD_ORIGIN', '跨站 Origin 的写请求应被拒绝');
  // fetch 不允许改 Host，这里用 http.request 模拟 DNS rebinding 的 Host 头
  const badHost = await new Promise((resolve, reject) => {
    const req = http.request(
      { host: '127.0.0.1', port: PORT, path: '/api/state', method: 'GET', headers: { Host: 'evil.example:5391' } },
      (res) => {
        let body = '';
        res.on('data', (c) => (body += c));
        res.on('end', () => {
          try {
            resolve({ status: res.statusCode, json: JSON.parse(body) });
          } catch {
            resolve({ status: res.statusCode, json: {} });
          }
        });
      },
    );
    req.on('error', reject);
    req.end();
  });
  assert(badHost.status === 403 && badHost.json.code === 'BAD_HOST', '非本机 Host 应被 403 BAD_HOST 拒绝');
  const exported = await fetch(`${BASE}/api/settings/export`).then((r) => r.json());
  assert(exported.format === 'steam-grouper-settings' && exported.config.steamId64 === '' && exported.config.llm.apiKey === '', '导出设置应清空密钥与 SteamID64');
  const imported = await fetch(`${BASE}/api/settings/import`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-SG-Token': st0.csrfToken },
    body: JSON.stringify({ ...exported, config: { ...exported.config, scan: { ...exported.config.scan, groupedPerRun: 15 } } }),
  }).then((r) => r.json());
  assert(imported.ok === true, '导入设置应成功');
  assert(imported.state.config.scan.groupedPerRun === 15 && imported.state.config.steamId64 === STEAM_ID, '导入应覆盖非密钥设置并保留 SteamID64');
  // 恢复原值，避免影响后续断言
  await fetch(`${BASE}/api/settings/import`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-SG-Token': st0.csrfToken },
    body: JSON.stringify(exported),
  });

  const hasBrowser = await connectBrowser();
  if (!hasBrowser) {
    console.log('E2E 跳过浏览器部分：未找到 Edge / Chrome（接口冒烟已通过）');
  } else {
    await cdp.send('Page.navigate', { url: `${BASE}/` });
    const ready = await waitFor(
      async () =>
        (await cdp.eval(`document.querySelectorAll('#listNew .card').length`)) >= 2 &&
        (await cdp.eval(`document.querySelectorAll('#listGrouped .card').length`)) >= 2,
      { label: '待处理卡片渲染' },
    );
    assert(ready, '卡片未渲染');
    const summary = await cdp.eval(`({
      badge: document.querySelector('#badgePending').textContent,
      hasEstimateUi: !!document.querySelector('#scanEstimate, #regroupEstimate'),
      cancelHidden: document.querySelector('#btnCancelJob').hidden,
      pickHidden: document.querySelector('#btnApplyPickedNew').hidden,
      noSuggText: document.querySelectorAll('#listNew .card[data-appid="6"] .sugg-empty').length,
      groupedKeepChip: [...document.querySelectorAll('#listGrouped .card[data-appid="2"] .chip')].some(c => c.textContent.includes('保留当前分组')),
      historyHead: document.querySelector('.table thead').textContent,
      historyText: document.querySelector('#historyBody').textContent,
      newHeading: document.querySelector('#secNew h3').textContent,
      groupedHint: document.querySelector('#secGrouped .pending-head .hint'),
      ackLabel: (document.querySelector('#listGrouped [data-act="ack"]') || {}).textContent || '',
      noDescribeAll: !!document.querySelector('#btnDescribeAll'),
      scanTitle: (document.querySelector('#btnScan') || {}).title || '',
      ovHint: (document.querySelector('#panel-overview .hint') || {}).textContent || '',
    })`);
    assert(summary.badge === '6', `待处理角标应为 6（3 未分组 + 3 待确认），实际 ${summary.badge}`);
    assert(summary.hasEstimateUi === false, '页面不应再有 tokens 预估区域');
    assert(summary.cancelHidden === true, '空闲时取消任务按钮应隐藏');
    assert(summary.pickHidden === true, '未勾选时「采用所选」应隐藏');
    assert(summary.noSuggText === 1, '没有建议的未分组游戏应显示占位提示');
    assert(summary.groupedKeepChip === true, '待确认应标注「建议保留当前分组」');
    assert(!summary.historyHead.includes('tokens') && !summary.historyText.includes('1,234'), '扫描历史不应再有 tokens 列');
    assert(summary.newHeading.startsWith('未分组') && !summary.newHeading.includes('新游戏'), `标题应为「未分组」，实际：${summary.newHeading}`);
    assert(summary.groupedHint == null, '「已分组 · 待确认」不应再显示说明文字');
    assert(summary.ackLabel.includes('归档') && !summary.ackLabel.includes('看过'), `按钮应为「归档」，实际：${summary.ackLabel}`);
    assert(summary.noDescribeAll === false, '分组总览不应再有独立的「生成缺少的分组描述」按钮（已并入扫描）');
    assert(summary.scanTitle.includes('描述'), `「扫描并生成建议」的悬浮说明应提到会补齐分组描述，实际：${summary.scanTitle}`);
    assert(summary.ovHint.includes('扫描'), `分组总览说明应写明描述随扫描补齐，实际：${summary.ovHint}`);

    // 建议分组下拉：输入框有值时也直接列出当前全部分组，点选后写入输入框并标记已修改
    await cdp.eval(`(() => { const el = document.querySelector('#grp-4'); el.focus(); el.click(); })()`);
    const groupMenu = await cdp.eval(`(() => {
      const menu = document.querySelector('#groupMenu');
      return { hidden: menu.hidden, opts: [...menu.querySelectorAll('.group-option')].map(b => b.dataset.value) };
    })()`);
    assert(groupMenu.hidden === false, '聚焦建议分组输入框应显示下拉');
    assert(['G1', 'G2', 'Fresh'].every((n) => groupMenu.opts.includes(n)), `下拉应列出全部当前分组与建议组，实际：${JSON.stringify(groupMenu.opts)}`);
    await cdp.eval(`document.querySelector('#groupMenu .group-option[data-value="G1"]').click()`);
    const pickedGroup = await cdp.eval(`({ value: document.querySelector('#grp-4').value, edited: document.querySelector('#grp-4').classList.contains('edited'), menuHidden: document.querySelector('#groupMenu').hidden })`);
    assert(pickedGroup.value === 'G1' && pickedGroup.edited === true && pickedGroup.menuHidden === true, `点选下拉项后应写入并收起：${JSON.stringify(pickedGroup)}`);

    // --- 1) 改卡片上的分组后单条采用并写入 ---
    await cdp.eval(`(() => {
      const el = document.querySelector('#grp-4');
      el.value = 'Custom Group';
      el.dispatchEvent(new Event('input', { bubbles: true }));
      const card = document.querySelector('#listNew .card[data-appid="4"]');
      card.querySelector('[data-act="apply"]').click();
    })()`);
    await waitFor(async () => steamCollections() === 'Custom Group:4|G1:1,2|G2:3', { label: '采用（改过组名）写入 Steam' });
    await waitFor(async () => (await cdp.eval(`!!(document.querySelector('#toast') && !document.querySelector('#toast').hidden && document.querySelector('#toast').textContent.includes('已写入 Steam'))`)), { label: '写入完成提示' });
    const afterApply = await cdp.eval(`({
      newCards: [...document.querySelectorAll('#listNew .card')].map(c => c.dataset.appid),
      toast: document.querySelector('#toast').textContent,
    })`);
    assert(!afterApply.newCards.includes('4'), '采用后的游戏应离开待处理列表');
    assert(afterApply.toast.includes('Custom Group'), `写入提示应包含新建分组名：${afterApply.toast}`);

    // 只撤销这次采用（记录与备份页）
    await cdp.eval(`document.querySelector('.tab[data-tab="history"]').click()`);
    const undoLabel = await waitFor(async () => cdp.eval(`(document.querySelector('#backupList [data-undo-apply]') || {}).textContent || ''`), { label: '备份行的撤销按钮' });
    assert(undoLabel.includes('只撤销这次'), `备份行应显示「只撤销这次」，实际：${undoLabel}`);
    await cdp.eval(`document.querySelector('#backupList [data-undo-apply]').click()`);
    await waitFor(async () => steamCollections() === 'G1:1,2|G2:3', { label: '只撤销这次采用后恢复分组' });
    await waitFor(async () => (await cdp.eval(`document.querySelector('#listNew .card[data-appid="4"]') !== null`)), { label: '撤销后卡片回到待办' });

    // --- 2) 按规则重置方案：预览 → 写入 → 只撤销这次重置 ---
    const dbNow = loadDb();
    const live = { baseSig: readManagedBaseSig() };
    const plan = {
      id: 'e2e-plan-1',
      createdAt: new Date().toISOString(),
      rules: 'E2E 测试规则：按玩法分两组',
      librarySig: librarySignature(dbNow),
      baseSig: live.baseSig,
      groups: [
        { name: 'Action', description: '动作', members: [{ appid: 1, name: 'Alpha' }, { appid: 4, name: 'Delta' }] },
        { name: 'Puzzle', description: '解谜', members: [{ appid: 2, name: 'Beta' }, { appid: 3, name: 'Gamma' }] },
      ],
      stats: { totalGames: 4, groupCount: 2, createdGroups: ['Action', 'Puzzle'], reusedGroups: [], deletedGroups: ['G1', 'G2'] },
    };
    dbNow.regroupPlan = plan;
    saveDb(dbNow);
    await cdp.eval(`location.reload()`);
    // 等状态真正加载完（角标渲染出来）再操作，避免刷新瞬间点标签页
    await waitFor(async () => (await cdp.eval(`document.querySelector('#badgePending').textContent === '6'`)), { label: '页面重新加载并完成状态渲染' });
    await cdp.eval(`document.querySelector('.tab[data-tab="auto"]').click()`);
    const planVisible = await waitFor(async () => cdp.eval(`!!document.querySelector('#regroupPlanArea [data-plan="apply"]')`), { label: '方案预览渲染' });
    assert(planVisible, '方案预览未渲染');
    await cdp.eval(`document.querySelector('#regroupPlanArea [data-plan="apply"]').click()`);
    await waitFor(async () => steamCollections() === 'Action:1,4|Puzzle:2,3', { label: '按规则重置写入 Steam' });
    await cdp.eval(`document.querySelector('.tab[data-tab="history"]').click()`);
    const regroupUndoLabel = await waitFor(
      async () => cdp.eval(`(document.querySelector('#backupList [data-undo-apply]') || {}).textContent || ''`),
      { label: '重置后的撤销按钮' },
    );
    assert(regroupUndoLabel.includes('只撤销这次重置'), `重置后备份行应显示「只撤销这次重置」，实际：${regroupUndoLabel}`);
    const applyRow = await cdp.eval(`document.querySelector('#applyHistory').textContent`);
    assert(applyRow.includes('按规则重置'), '写入记录应显示按规则重置');
    await cdp.eval(`document.querySelector('#backupList [data-undo-apply]').click()`);
    await waitFor(async () => steamCollections() === 'G1:1,2|G2:3', { label: '只撤销重置后恢复分组' });
    try {
      await waitFor(async () => (await cdp.eval(`!!document.querySelector('#listNew .card[data-appid="4"]')`)), { label: '撤销重置后卡片回到待办', timeout: 5000 });
    } catch (e) {
      const dbg = await cdp.eval(`fetch('/api/state').then(r => r.json()).then(s => ({
        newIds: s.pendingNew.map(x => x.appid),
        groupedIds: s.pendingGrouped.map(x => x.appid),
        has4: !!s.pendingNew.find(x => x.appid === 4),
        sug4: s.pendingNew.find(x => x.appid === 4) && s.pendingNew.find(x => x.appid === 4).suggestion,
        toast: document.querySelector('#toast').textContent,
        domCount: document.querySelectorAll('#listNew .card').length,
      }))`);
      console.error('DEBUG after undo regroup:', JSON.stringify(dbg));
      throw e;
    }
    const afterUndo = await cdp.eval(`({
      newCards: [...document.querySelectorAll('#listNew .card')].map(c => c.dataset.appid),
      toast: document.querySelector('#toast').textContent,
    })`);
    assert(afterUndo.newCards.includes('4'), '撤销重置后，原来的未分组建议应回到待办');
    assert(afterUndo.toast.includes('已撤销这次按规则重置') || afterUndo.toast.includes('已撤销'), `撤销提示：${afterUndo.toast}`);

    // --- 3) 模块拆分后各标签页与设置页可正常切换，无脚本错误 ---
    for (const tab of ['pending', 'overview', 'auto', 'history', 'settings']) {
      await cdp.eval(`document.querySelector('.tab[data-tab="${tab}"]').click()`);
    }
    const settingsOk = await cdp.eval(`({
      steamIdFilled: document.querySelector('#steamId64').value === '${STEAM_ID}',
      hasExport: !!document.querySelector('#btnExportSettings'),
      hasImport: !!document.querySelector('#btnImportSettings'),
    })`);
    assert(settingsOk.steamIdFilled && settingsOk.hasExport && settingsOk.hasImport, '设置页应正常填充并包含导出/导入按钮');
    assert(pageErrors.length === 0, '页面出现脚本错误：\n' + pageErrors.join('\n'));
    console.log('E2E 全部通过：页面渲染与下拉/归档/无 tokens 列、改分组采用并撤销、规则重置与撤销重置、接口防护、设置导出导入');
  }
} catch (e) {
  exitCode = 1;
  console.error(e && e.stack ? e.stack : e);
  if (serverLog) console.error('--- 服务日志 ---\n' + serverLog);
  if (pageErrors.length) console.error('--- 页面错误 ---\n' + pageErrors.join('\n'));
} finally {
  await cleanup();
  process.exit(exitCode);
}

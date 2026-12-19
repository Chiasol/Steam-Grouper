import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { spawn } from 'node:child_process';
import { DATA_DIR, PUBLIC_DIR, ensureDataDir } from './paths.js';
import { defaultConfig, validateConfigForSave, saveConfig, loadConfig, loadDb, saveDb } from './store.js';
import { DEFAULT_SYSTEM_PROMPT, DEFAULT_USER_TEMPLATE } from './prompts.js';
import { buildState } from './state.js';
import { isSteamRunning, testSteamConnection } from './steam.js';
import { testFamilyConnection } from './family.js';
import { callLLM } from './engine.js';
import { startScan, resuggestAppid, ackAppid, ignoreAppid, unignoreAppid } from './scan.js';
import { getJob, cancelJob } from './jobs.js';
import { sanitizeConfigForExport, importConfigFromFile } from './config-io.js';
import { estimateRegroup } from './estimate.js';
import { startDescribeGroups, startAnalyzeGroup } from './overview.js';
import { configureProxy, getProxyInfo } from './net.js';
import { applySuggestions } from './apply.js';
import { undoApply } from './undo.js';
import {
  startRegroupPlan,
  applyRegroupPlan,
  discardRegroupPlan,
  restoreBackupToSteam,
  saveRegroupRules,
} from './regroup.js';
import { checkApiRequest } from './security.js';

const HOST = '127.0.0.1';
const BASE_PORT = Number(process.env.SG_PORT) || 5178;
const RUNTIME_FILE = path.join(DATA_DIR, 'runtime.json');
// 每次启动生成随机令牌：页面从 /api/state 取一次，之后所有写请求带 X-SG-Token；
// 防止其它网页对本地端口发起跨站写入（采用建议、恢复备份、退出程序等）
const API_TOKEN = crypto.randomBytes(24).toString('hex');

/** 记录本次运行的地址，供启动器判断是否已在运行、找到实际端口（5178 被占时会顺延） */
function writeRuntime(port) {
  try {
    ensureDataDir();
    fs.writeFileSync(
      RUNTIME_FILE,
      JSON.stringify({ pid: process.pid, port, url: `http://${HOST}:${port}`, startedAt: new Date().toISOString() }, null, 2),
      'utf8',
    );
  } catch {}
}

function clearRuntime() {
  try {
    const cur = JSON.parse(fs.readFileSync(RUNTIME_FILE, 'utf8'));
    if (cur && cur.pid === process.pid) fs.unlinkSync(RUNTIME_FILE);
  } catch {}
}
process.on('exit', clearRuntime);
process.on('SIGINT', () => process.exit(0));
process.on('SIGTERM', () => process.exit(0));
const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.ico': 'image/x-icon',
};

function sendJson(res, status, obj) {
  const body = JSON.stringify(obj);
  res.writeHead(status, {
    'Content-Type': 'application/json; charset=utf-8',
    'Cache-Control': 'no-store',
  });
  res.end(body);
}

function readJson(req, limit = 1024 * 1024) {
  const bad = (message) => {
    const err = new Error(message);
    err.statusCode = 400;
    return err;
  };
  return new Promise((resolve, reject) => {
    let size = 0;
    const chunks = [];
    req.on('data', (c) => {
      size += c.length;
      if (size > limit) {
        reject(bad('请求体过大'));
        req.destroy();
        return;
      }
      chunks.push(c);
    });
    req.on('end', () => {
      if (!chunks.length) return resolve({});
      try {
        const obj = JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}');
        resolve(obj && typeof obj === 'object' ? obj : {});
      } catch {
        reject(bad('请求 JSON 格式错误'));
      }
    });
    req.on('error', reject);
  });
}

const CONFLICT_CODES = new Set(['STEAM_RUNNING', 'JOB_BUSY', 'STALE_PLAN', 'NO_PLAN', 'NOT_PENDING']);
function errorStatus(e) {
  return e && CONFLICT_CODES.has(e.code) ? 409 : 400;
}

function sendError(res, e) {
  return sendJson(res, errorStatus(e), { ok: false, error: e.message, code: e.code || 'ERROR' });
}

async function handleApi(req, res, url) {
  const guard = checkApiRequest({ method: req.method, headers: req.headers, token: API_TOKEN });
  if (!guard.ok) {
    return sendJson(res, guard.status, { ok: false, error: guard.error, code: guard.code });
  }
  const route = `${req.method} ${url.pathname}`;

  if (route === 'GET /api/state') {
    return sendJson(res, 200, { ...buildState(), dataDir: DATA_DIR, csrfToken: API_TOKEN });
  }

  if (route === 'GET /api/defaults') {
    return sendJson(res, 200, { systemPrompt: DEFAULT_SYSTEM_PROMPT, userPromptTemplate: DEFAULT_USER_TEMPLATE });
  }

  if (route === 'POST /api/shutdown') {
    sendJson(res, 200, { ok: true });
    // 先把响应发完，再关闭服务并退出进程（后台启动时由页面右上角「退出程序」或 launcher.ps1 -Stop 调用）
    setTimeout(() => {
      const finish = () => process.exit(0);
      try {
        server.close(finish); // 没有挂起连接时立即退出
      } catch {
        finish();
        return;
      }
      setTimeout(finish, 1500); // 有 keep-alive 连接时最多等 1.5 秒兜底
    }, 100);
    return;
  }

  if (route === 'GET /api/steam-status') {
    return sendJson(res, 200, { running: isSteamRunning(), at: Date.now() });
  }

  if (route === 'POST /api/scan') {
    const body = await readJson(req);
    const scanEst = buildState().estimate.scan;
    const r = startScan(!!body.force, body.force ? scanEst.force : scanEst);
    return sendJson(res, 200, { ok: true, ...r });
  }

  if (route === 'POST /api/job/cancel') {
    const body = await readJson(req);
    try {
      const r = cancelJob(body.jobId || '');
      return sendJson(res, 200, { ok: true, ...r, job: getJob(r.jobId) });
    } catch (e) {
      return sendError(res, e);
    }
  }

  if (route === 'GET /api/job') {
    const job = getJob(url.searchParams.get('id') || '');
    if (!job) return sendJson(res, 404, { ok: false, error: '任务不存在或已过期' });
    return sendJson(res, 200, { ok: true, job });
  }

  if (route === 'GET /api/settings/export') {
    return sendJson(res, 200, sanitizeConfigForExport(loadConfig()));
  }

  if (route === 'POST /api/settings/import') {
    const body = await readJson(req, 4 * 1024 * 1024);
    const r = importConfigFromFile(body, loadConfig());
    if (!r.ok) return sendJson(res, 400, { ok: false, error: r.errors.join('；'), code: 'BAD_CONFIG' });
    const saved = saveConfig(r.config);
    await configureProxy(saved.network && saved.network.proxy);
    return sendJson(res, 200, { ok: true, message: r.message, state: buildState() });
  }

  if (route === 'POST /api/settings') {
    const body = await readJson(req);
    const errors = validateConfigForSave(body);
    if (errors.length) return sendJson(res, 400, { ok: false, error: errors.join('；') });
    const saved = saveConfig(body);
    await configureProxy(saved.network && saved.network.proxy);
    return sendJson(res, 200, { ok: true, state: buildState() });
  }

  if (route === 'POST /api/test/steam') {
    const body = await readJson(req);
    if (body.network && typeof body.network.proxy === 'string') {
      await configureProxy(body.network.proxy);
    }
    const r = await testSteamConnection(body.steamApiKey, body.steamId64);
    return sendJson(res, 200, { ...r, network: getProxyInfo() });
  }

  if (route === 'POST /api/test/family') {
    const body = await readJson(req);
    const r = await testFamilyConnection(body.familyToken, body.steamId64, { steamApiKey: body.steamApiKey });
    return sendJson(res, 200, r);
  }

  if (route === 'POST /api/test/llm') {
    const body = await readJson(req);
    const llm = { ...defaultConfig().llm, ...(body.llm || {}), timeoutMs: 60000 };
    try {
      const content = await callLLM(llm, {
        groups: [
          { name: '动作冒险', total: 12, examples: [{ name: 'Hades' }, { name: 'Dead Cells' }] },
          { name: '休闲放松', total: 8, examples: [{ name: 'Stardew Valley' }, { name: 'Unpacking' }] },
        ],
        games: [
          { appid: 1145360, name: 'Hades II', playtime: 600, mode: 'new', genres: ['动作', '独立'], tags: ['Roguelike', 'Action Roguelike'], desc: '一款动作类 Roguelike 游戏。' },
        ],
      });
      return sendJson(res, 200, { ok: true, message: `模型已响应：${content.replace(/\s+/g, ' ').slice(0, 100)}` });
    } catch (e) {
      return sendJson(res, 200, { ok: false, error: e.message });
    }
  }

  if (route === 'POST /api/resuggest') {
    const body = await readJson(req);
    try {
      const state = await resuggestAppid(body.appid);
      return sendJson(res, 200, { ok: true, state });
    } catch (e) {
      return sendError(res, e);
    }
  }

  if (route === 'POST /api/ack') {
    const body = await readJson(req);
    try {
      const state = ackAppid(body.appid);
      return sendJson(res, 200, { ok: true, state });
    } catch (e) {
      return sendError(res, e);
    }
  }

  if (route === 'POST /api/ignore') {
    const body = await readJson(req);
    try {
      const state = ignoreAppid(body.appid);
      return sendJson(res, 200, { ok: true, state });
    } catch (e) {
      return sendError(res, e);
    }
  }

  if (route === 'POST /api/unignore') {
    const body = await readJson(req);
    try {
      const state = unignoreAppid(body.appid);
      return sendJson(res, 200, { ok: true, state });
    } catch (e) {
      return sendError(res, e);
    }
  }

  if (route === 'POST /api/overview/describe') {
    const body = await readJson(req);
    try {
      const r = startDescribeGroups(body, buildState);
      return sendJson(res, 200, { ok: true, ...r });
    } catch (e) {
      return sendError(res, e);
    }
  }

  if (route === 'POST /api/overview/analyze') {
    const body = await readJson(req);
    try {
      const r = startAnalyzeGroup(body, buildState);
      return sendJson(res, 200, { ok: true, ...r });
    } catch (e) {
      return sendError(res, e);
    }
  }

  /* ---------- 自动分组：采用建议 / 按规则重置并重新分组 / 备份恢复 ---------- */

  if (route === 'POST /api/apply/suggestions') {
    const body = await readJson(req);
    try {
      const r = await applySuggestions(body);
      return sendJson(res, 200, r);
    } catch (e) {
      return sendError(res, e);
    }
  }

  if (route === 'POST /api/applies/undo') {
    const body = await readJson(req);
    try {
      const r = await undoApply(body);
      return sendJson(res, 200, r);
    } catch (e) {
      return sendError(res, e);
    }
  }

  if (route === 'POST /api/regroup/rules') {
    const body = await readJson(req);
    try {
      const state = saveRegroupRules(body.rules);
      return sendJson(res, 200, { ok: true, state, message: '分组规则已保存' });
    } catch (e) {
      return sendError(res, e);
    }
  }

  if (route === 'POST /api/regroup/plan') {
    const body = await readJson(req);
    try {
      const st = buildState();
      const rules = String(body && body.rules != null ? body.rules : '');
      const est = estimateRegroup({
        config: st.config,
        gameCount: st.stats.owned + st.stats.family,
        rules,
      });
      const r = startRegroupPlan(body, buildState, est);
      return sendJson(res, 200, { ok: true, ...r });
    } catch (e) {
      return sendError(res, e);
    }
  }

  if (route === 'POST /api/regroup/apply') {
    const body = await readJson(req);
    try {
      const r = await applyRegroupPlan(body);
      return sendJson(res, 200, r);
    } catch (e) {
      return sendError(res, e);
    }
  }

  if (route === 'POST /api/regroup/discard') {
    try {
      return sendJson(res, 200, discardRegroupPlan());
    } catch (e) {
      return sendError(res, e);
    }
  }

  if (route === 'POST /api/backups/restore') {
    const body = await readJson(req);
    try {
      const r = await restoreBackupToSteam(body);
      return sendJson(res, 200, r);
    } catch (e) {
      return sendError(res, e);
    }
  }

  if (route === 'POST /api/reset') {
    const body = await readJson(req);
    const db = loadDb();
    if (body.scope === 'grouped') {
      db.suggestedOnce = {};
      for (const k of Object.keys(db.suggestions)) {
        if (db.suggestions[k].mode === 'grouped') delete db.suggestions[k];
      }
    } else if (body.scope === 'all') {
      db.suggestions = {};
      db.suggestedOnce = {};
      db.runs = [];
      db.warnings = [];
    } else {
      return sendJson(res, 400, { ok: false, error: '未知的重置范围' });
    }
    saveDb(db);
    return sendJson(res, 200, { ok: true, state: buildState() });
  }

  return sendJson(res, 404, { ok: false, error: '接口不存在' });
}

function serveStatic(req, res, url) {
  let rel;
  try {
    rel = decodeURIComponent(url.pathname);
  } catch {
    res.writeHead(400);
    return res.end('Bad Request');
  }
  if (rel === '/') rel = '/index.html';
  if (rel === '/favicon.ico') {
    res.writeHead(204);
    return res.end();
  }
  const file = path.normalize(path.join(PUBLIC_DIR, rel));
  if (!file.startsWith(PUBLIC_DIR + path.sep) && file !== path.join(PUBLIC_DIR, 'index.html')) {
    res.writeHead(403);
    return res.end('Forbidden');
  }
  fs.readFile(file, (err, buf) => {
    if (err) {
      res.writeHead(404, { 'Content-Type': 'text/plain; charset=utf-8' });
      return res.end('Not Found');
    }
    res.writeHead(200, {
      'Content-Type': MIME[path.extname(file).toLowerCase()] || 'application/octet-stream',
      'Cache-Control': 'no-store',
    });
    res.end(buf);
  });
}

const server = http.createServer(async (req, res) => {
  try {
    const url = new URL(req.url, `http://${HOST}`);
    if (url.pathname.startsWith('/api/')) {
      await handleApi(req, res, url);
    } else if (req.method === 'GET' || req.method === 'HEAD') {
      serveStatic(req, res, url);
    } else {
      res.writeHead(405);
      res.end('Method Not Allowed');
    }
  } catch (e) {
    if (!res.headersSent) sendJson(res, e.statusCode || 500, { ok: false, error: e && e.message ? e.message : String(e) });
    else res.end();
  }
});

function openBrowser(url) {
  if (process.env.SG_NO_OPEN === '1') return;
  try {
    let cmd;
    let args;
    if (process.platform === 'win32') {
      cmd = 'cmd';
      args = ['/c', 'start', '', url];
    } else if (process.platform === 'darwin') {
      cmd = 'open';
      args = [url];
    } else {
      cmd = 'xdg-open';
      args = [url];
    }
    const child = spawn(cmd, args, { detached: true, stdio: 'ignore', windowsHide: true });
    child.unref();
  } catch {}
}

/** 判断某个 /api/state 返回的 dataDir 是否就是本实例的数据目录（同一份工具，而不是另一份拷贝） */
function sameDataDir(remote) {
  if (!remote) return false;
  const norm = (p) => {
    const abs = path.resolve(String(p)).replace(/[\\/]+$/, '');
    return process.platform === 'win32' ? abs.toLowerCase() : abs;
  };
  try {
    return norm(remote) === norm(DATA_DIR);
  } catch {
    return false;
  }
}

/** 探测端口上已有的 /api/state：{ same } 其中 same 表示数据目录与本实例一致；不是本程序返回 null */
async function probeExisting(port) {
  try {
    const r = await fetch(`http://${HOST}:${port}/api/state`, { signal: AbortSignal.timeout(1500) });
    if (!r.ok) return null;
    const j = await r.json().catch(() => null);
    return { same: !!(j && sameDataDir(j.dataDir)) };
  } catch {
    return null;
  }
}

function listen(port, attempt = 0) {
  server.once('error', async (err) => {
    if (err.code === 'EADDRINUSE' && attempt < 10) {
      const existing = await probeExisting(port);
      // 只有同一份工具（同一 data 目录）已在运行时才复用它；另一份拷贝/别的程序占着端口就顺延到下一个端口
      if (existing && existing.same) {
        console.log(`steam-grouper 已经在运行：http://${HOST}:${port}`);
        openBrowser(`http://${HOST}:${port}`);
        process.exit(0);
      }
      listen(port + 1, attempt + 1);
      return;
    }
    console.error('启动失败：', err.message);
    process.exit(1);
  });
  server.listen(port, HOST, () => {
    const url = `http://${HOST}:${port}`;
    console.log('');
    console.log('  Steam 分组助手 已启动');
    console.log(`  请在浏览器打开：${url}`);
    console.log('  使用方式：先在设置里填好 SteamID64 与 API Key；每次扫描前请完全退出 Steam。');
    console.log('  按 Ctrl+C 可停止本程序；后台启动时点页面右上角「退出程序」即可停止。');
    console.log('');
    ensureDataDir();
    writeRuntime(port);
    openBrowser(url);
  });
}

/** 启动前启用网络层：优先设置页指定的代理 / 环境变量，其次 Windows 系统代理 */
async function initNetwork() {
  try {
    const info = await configureProxy(loadConfig().network && loadConfig().network.proxy);
    if (info.active) {
      console.log(`  网络代理：${info.proxyUrl}（${info.source}）`);
    } else if (info.error) {
      console.log(`  网络代理未启用：${info.error}（Steam 接口将直连）`);
    } else if (info.note) {
      console.log(`  网络代理：${info.note}`);
    } else {
      console.log('  网络代理：直连（未检测到可用的系统代理）');
    }
  } catch (e) {
    console.error('初始化网络代理失败：', e && e.message ? e.message : e);
  }
}

await initNetwork();
listen(BASE_PORT);

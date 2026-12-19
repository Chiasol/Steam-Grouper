import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

// 单文件（SEA）运行时由入口注入 SG_APP_ROOT；普通运行按源码位置计算
const here = typeof __dirname === 'string' ? __dirname : path.dirname(fileURLToPath(import.meta.url));

export const APP_ROOT = process.env.SG_APP_ROOT ? path.resolve(process.env.SG_APP_ROOT) : path.resolve(here, '..');
export const PUBLIC_DIR = path.join(APP_ROOT, 'public');
export const DATA_DIR = process.env.SG_DATA_DIR
  ? path.resolve(process.env.SG_DATA_DIR)
  : path.join(APP_ROOT, 'data');

export function ensureDataDir() {
  fs.mkdirSync(DATA_DIR, { recursive: true });
}

let cachedSteamPath = null;

function looksLikeSteamDir(p) {
  try {
    if (!p) return false;
    return (
      fs.existsSync(path.join(p, 'steam.exe')) ||
      fs.existsSync(path.join(p, 'steamapps')) ||
      fs.existsSync(path.join(p, 'config', 'loginusers.vdf'))
    );
  } catch {
    return false;
  }
}

function findSteamDirs() {
  const rels = [
    'ProgramFiles\\Steam',
    'Program Files\\Steam',
    'Program Files (x86)\\Steam',
    'Steam',
    'SteamLibrary',
    'Games\\Steam',
  ];
  const found = [];
  for (const letter of 'CDEFGHIJKLMNOPQRSTUVWXYZ') {
    const root = `${letter}:\\`;
    try {
      if (!fs.existsSync(root)) continue;
    } catch {
      continue;
    }
    for (const rel of rels) {
      const p = path.join(root, rel);
      if (looksLikeSteamDir(p)) found.push(p);
    }
    if (found.length) break;
  }
  if (!found.length) {
    const lad = process.env.LOCALAPPDATA || '';
    const p = lad ? path.join(lad, 'Steam') : '';
    if (looksLikeSteamDir(p)) found.push(p);
  }
  return found;
}

export function getSteamPath() {
  if (cachedSteamPath !== null) return cachedSteamPath;
  const envP = process.env.SG_STEAM_PATH;
  if (envP && fs.existsSync(envP)) {
    cachedSteamPath = envP;
    return cachedSteamPath;
  }
  if (process.platform === 'win32') {
    try {
      const out = execFileSync(
        'reg',
        ['query', 'HKCU\\Software\\Valve\\Steam', '/v', 'SteamPath'],
        { encoding: 'latin1', windowsHide: true, timeout: 5000 },
      ).toString();
      const m = out.match(/SteamPath\s+REG_SZ\s+(.+)/);
      if (m && m[1]) {
        const p = path.normalize(m[1].trim());
        if (fs.existsSync(p)) {
          cachedSteamPath = p;
          return cachedSteamPath;
        }
      }
    } catch {}
    // 注册表读不到（被禁用/无权限）时，逐个盘符找常见安装位置
    for (const p of findSteamDirs()) {
      cachedSteamPath = p;
      return cachedSteamPath;
    }
    cachedSteamPath = '';
    return cachedSteamPath;
  }
  if (process.platform === 'darwin') {
    const p = path.join(os.homedir(), 'Library', 'Application Support', 'Steam');
    cachedSteamPath = fs.existsSync(p) ? p : '';
    return cachedSteamPath;
  }
  for (const p of [
    path.join(os.homedir(), '.steam', 'steam'),
    path.join(os.homedir(), '.local', 'share', 'Steam'),
  ]) {
    if (fs.existsSync(p)) {
      cachedSteamPath = p;
      return cachedSteamPath;
    }
  }
  cachedSteamPath = '';
  return cachedSteamPath;
}

function cacheRoots() {
  const roots = [];
  if (process.platform === 'win32') {
    const lad = process.env.LOCALAPPDATA || '';
    const sp = getSteamPath();
    if (lad) roots.push(path.join(lad, 'Steam', 'htmlcache'));
    if (sp) roots.push(path.join(sp, 'config', 'htmlcache'));
  } else if (process.platform === 'darwin') {
    roots.push(path.join(os.homedir(), 'Library', 'Application Support', 'Steam', 'config', 'htmlcache'));
  } else {
    const hp = os.homedir();
    roots.push(path.join(hp, '.steam', 'steam', 'config', 'htmlcache'));
    roots.push(path.join(hp, '.local', 'share', 'Steam', 'config', 'htmlcache'));
  }
  return roots;
}

export function levelDbCandidates() {
  const list = [];
  if (process.env.SG_LEVELDB_PATH) list.push(process.env.SG_LEVELDB_PATH);
  for (const root of cacheRoots()) {
    list.push(path.join(root, 'Default', 'Local Storage', 'leveldb'));
    list.push(path.join(root, 'Local Storage', 'leveldb'));
  }
  return [...new Set(list)];
}

export function findLevelDbDir() {
  for (const p of levelDbCandidates()) {
    try {
      if (fs.existsSync(p) && fs.statSync(p).isDirectory()) return p;
    } catch {}
  }
  return '';
}

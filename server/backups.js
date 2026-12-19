/**
 * 写入 Steam 分组前的本地备份与列表（data/backups/steam-<时间>/）。
 * 备份只保存 cloudstorage 下与 namespace 1 相关的原始文件及 meta.json，恢复时由写入层走同一套安全写入流程。
 */
import fs from 'node:fs';
import path from 'node:path';
import { DATA_DIR } from './paths.js';

export const BACKUP_PREFIX = 'steam-';
const KEEP_BACKUPS = 12;

export const BACKUP_FILES = {
  main: 'cloud-storage-namespace-1.json',
  modified: 'cloud-storage-namespace-1.modified.json',
  namespaces: 'cloud-storage-namespaces.json',
};

export function backupsRoot() {
  return path.join(DATA_DIR, 'backups');
}

function stamp(date = new Date()) {
  const p = (n, w = 2) => String(n).padStart(w, '0');
  return (
    `${date.getFullYear()}${p(date.getMonth() + 1)}${p(date.getDate())}-` +
    `${p(date.getHours())}${p(date.getMinutes())}${p(date.getSeconds())}-${p(date.getMilliseconds(), 3)}`
  );
}

function safeBackupId(id) {
  const s = String(id || '').trim();
  if (!/^steam-\d{8}-\d{6}-\d{3}(?:-\d+)?$/.test(s)) return '';
  return s;
}

function writeJson(file, obj) {
  fs.writeFileSync(file, JSON.stringify(obj, null, 2), 'utf8');
}

function pruneBackups(root) {
  let dirs;
  try {
    dirs = fs
      .readdirSync(root, { withFileTypes: true })
      .filter((d) => d.isDirectory() && d.name.startsWith(BACKUP_PREFIX))
      .map((d) => d.name)
      .sort();
  } catch {
    return;
  }
  while (dirs.length > KEEP_BACKUPS) {
    const oldest = dirs.shift();
    try {
      fs.rmSync(path.join(root, oldest), { recursive: true, force: true });
    } catch {}
  }
}

/**
 * 把三个云端存储文件（存在的）复制到备份目录，并写 meta.json。
 * files: { mainPath, modifiedPath, namespacesPath }
 * 返回 { id, dir, meta }；备份失败直接抛错（调用方应在写入前中止）。
 */
export function createBackup({
  backupRoot = backupsRoot(),
  accountId = '',
  reason = '',
  summary = {},
  files = {},
  now = new Date(),
} = {}) {
  fs.mkdirSync(backupRoot, { recursive: true });
  let base = `${BACKUP_PREFIX}${stamp(now)}`;
  let id = base;
  for (let n = 1; fs.existsSync(path.join(backupRoot, id)); n++) id = `${base}-${n}`;
  const dir = path.join(backupRoot, id);
  fs.mkdirSync(dir, { recursive: true });

  const exists = {};
  for (const [key, filename] of Object.entries(BACKUP_FILES)) {
    const src = files[`${key}Path`];
    exists[key] = false;
    if (!src) continue;
    try {
      if (!fs.existsSync(src)) continue;
      fs.copyFileSync(src, path.join(dir, filename));
      exists[key] = true;
    } catch (e) {
      try {
        fs.rmSync(dir, { recursive: true, force: true });
      } catch {}
      throw new Error(`备份 Steam 分组文件失败（${filename}）：${e.message}`);
    }
  }
  if (!exists.main) {
    try {
      fs.rmSync(dir, { recursive: true, force: true });
    } catch {}
    throw new Error('找不到要备份的 Steam 分组文件，已取消写入');
  }

  const meta = {
    id,
    createdAt: now.toISOString(),
    accountId: String(accountId || ''),
    reason: String(reason || '').slice(0, 200),
    summary: summary && typeof summary === 'object' ? summary : {},
    files: { ...BACKUP_FILES },
    exists,
  };
  writeJson(path.join(dir, 'meta.json'), meta);
  pruneBackups(backupRoot);
  return { id, dir, meta };
}

export function listBackups(backupRoot = backupsRoot()) {
  let entries;
  try {
    entries = fs.readdirSync(backupRoot, { withFileTypes: true });
  } catch {
    return [];
  }
  const out = [];
  for (const ent of entries) {
    if (!ent.isDirectory() || !ent.name.startsWith(BACKUP_PREFIX)) continue;
    const id = safeBackupId(ent.name);
    if (!id) continue;
    const dir = path.join(backupRoot, id);
    let meta = null;
    try {
      meta = JSON.parse(fs.readFileSync(path.join(dir, 'meta.json'), 'utf8'));
    } catch {}
    const hasMain = fs.existsSync(path.join(dir, BACKUP_FILES.main));
    if (!hasMain) continue;
    out.push({
      id,
      createdAt: (meta && meta.createdAt) || '',
      reason: (meta && meta.reason) || '',
      accountId: (meta && meta.accountId) || '',
      summary: (meta && meta.summary) || {},
    });
  }
  out.sort((a, b) => String(b.id).localeCompare(String(a.id)));
  return out;
}

/** 读取备份的完整信息（id 仅允许安全字符），找不到返回 null */
export function getBackup(id, backupRoot = backupsRoot()) {
  const safe = safeBackupId(id);
  if (!safe) return null;
  const dir = path.join(backupRoot, safe);
  if (!fs.existsSync(dir)) return null;
  let meta = null;
  try {
    meta = JSON.parse(fs.readFileSync(path.join(dir, 'meta.json'), 'utf8'));
  } catch {}
  return { id: safe, dir, meta };
}

/** 把备份文件复制回原位置（用于写入/校验失败时立即回滚） */
export function rollbackFilesFromBackup(backupDir, files) {
  for (const [key, filename] of Object.entries(BACKUP_FILES)) {
    const src = backupDir ? path.join(backupDir, filename) : '';
    const dest = files[`${key}Path`];
    if (!dest) continue;
    try {
      if (src && fs.existsSync(src)) fs.copyFileSync(src, dest);
      else if (fs.existsSync(dest)) fs.unlinkSync(dest);
    } catch {}
  }
}

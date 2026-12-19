/**
 * 把目标分组写入新版 Steam 的本地云端存储文件（只改自定义静态收藏集，写前备份、写后回读校验、失败回滚）。
 * 写入协议参考 SteamLibraryOrganizer / Steam 客户端实际行为：
 *   config/cloudstorage/cloud-storage-namespace-1.json           收藏集本体
 *   config/cloudstorage/cloud-storage-namespace-1.modified.json  本次改动待上传的 key 列表
 *   config/cloudstorage/cloud-storage-namespaces.json            各 namespace 的最高版本水位
 * 必须在 Steam 完全退出后写入，否则退出时 Steam 可能用内存/云端旧数据覆盖本地改动。
 */
import fs from 'node:fs';
import path from 'node:path';
import { steamId64ToAccountId } from './steam.js';
import { getSteamPath } from './paths.js';
import {
  COLLECTION_PREFIX,
  NAMESPACE_ID,
  collectionsSignature,
  extractEditableCollections,
  namespaceVersionFromRecord,
  parseNamespacePairs,
  planNamespaceWrite,
  verifyNamespaceWrite,
  withNamespaceVersion,
} from './collection-format.js';
import {
  BACKUP_FILES,
  backupsRoot,
  createBackup,
  getBackup,
  listBackups as listBackupDirs,
  rollbackFilesFromBackup,
} from './backups.js';

function fail(message, code) {
  return Object.assign(new Error(message), { code });
}

function trimName(name) {
  return String(name == null ? '' : name).replace(/\s+/g, ' ').trim();
}

function resolveAccountId({ steamId64, accountId }) {
  const explicit = String(accountId || '').trim();
  if (explicit) {
    if (!/^\d+$/.test(explicit)) throw fail('Steam 账户 ID 格式不正确', 'BAD_ACCOUNT');
    return explicit;
  }
  const derived = steamId64ToAccountId(steamId64);
  if (!derived) throw fail('SteamID64 格式不正确，无法定位本地分组文件，请先到「设置」检查。', 'BAD_STEAMID');
  return derived;
}

/** 定位某个账户的 cloudstorage 文件路径 */
export function cloudStoragePaths({ steamId64, accountId, steamPath } = {}) {
  const sp = steamPath || getSteamPath();
  if (!sp) throw fail('没有找到 Steam 安装目录，无法读取/写入本地分组文件。', 'NO_CLOUDSTORAGE');
  const acct = resolveAccountId({ steamId64, accountId });
  const dir = path.join(sp, 'userdata', acct, 'config', 'cloudstorage');
  const mainPath = path.join(dir, BACKUP_FILES.main);
  if (!fs.existsSync(mainPath)) {
    throw fail(
      `没有找到新版 Steam 的分组存储文件（Steam\\userdata\\${acct}\\config\\cloudstorage\\${BACKUP_FILES.main}）。自动写入需要新版 Steam 客户端并登录一次该账户；旧版 htmlcache 只支持只读建议。`,
      'NO_CLOUDSTORAGE',
    );
  }
  return {
    steamPath: sp,
    accountId: acct,
    dir,
    mainPath,
    modifiedPath: path.join(dir, BACKUP_FILES.modified),
    namespacesPath: path.join(dir, BACKUP_FILES.namespaces),
  };
}

function readJsonArrayFile(file, label) {
  if (!fs.existsSync(file)) return [];
  let text;
  try {
    text = fs.readFileSync(file, 'utf8');
  } catch (e) {
    throw fail(`读取 Steam ${label} 失败：${e.message}`, 'NO_CLOUDSTORAGE');
  }
  if (!text.trim()) return [];
  let data;
  try {
    data = JSON.parse(text);
  } catch (e) {
    throw fail(`Steam ${label} 不是合法 JSON（${e.message}），为避免损坏已取消写入。`, 'BAD_STORAGE_FILE');
  }
  if (!Array.isArray(data)) {
    throw fail(`Steam ${label} 顶层不是数组，为避免损坏已取消写入。`, 'BAD_STORAGE_FILE');
  }
  return data;
}

/** 读当前文件并解析（不要求 Steam 退出；只读） */
export function readCloudStorageState(opts = {}) {
  const paths = cloudStoragePaths(opts);
  let text;
  try {
    text = fs.readFileSync(paths.mainPath, 'utf8');
  } catch (e) {
    throw fail(`读取 Steam 分组文件失败：${e.message}`, 'NO_CLOUDSTORAGE');
  }
  const pairs = parseNamespacePairs(text);
  const modified = readJsonArrayFile(paths.modifiedPath, '修改队列（modified）');
  const namespaces = readJsonArrayFile(paths.namespacesPath, '版本记录（namespaces）');
  const namespaceVersion = namespaceVersionFromRecord(namespaces);
  return { paths, pairs, modified, namespaces, namespaceVersion };
}

/** 当前「受管」静态收藏集（排除配置里忽略的分组名，如 收藏夹/已隐藏） */
export function managedCollectionsFromEditable(editable, preserveNames = []) {
  const preserve = new Set((preserveNames || []).map(trimName).filter(Boolean));
  return editable
    .filter((c) => !preserve.has(trimName(c.name)))
    .map((c) => ({ id: c.id, name: c.name, appids: [...c.appids] }));
}

/**
 * 读取当前 Steam 分组（用于生成方案时的基线签名、写入前核对）。
 * 返回 { paths, managed, baseSig, editable, pairs, ... }
 */
export function readManagedCollections({ steamId64, accountId, steamPath, preserveNames = [] } = {}) {
  const state = readCloudStorageState({ steamId64, accountId, steamPath });
  const editable = extractEditableCollections(state.pairs).map((c) => ({
    id: c.id,
    name: c.name,
    appids: [...c.appids],
  }));
  const managed = managedCollectionsFromEditable(editable, preserveNames);
  return {
    ...state,
    editable,
    managed,
    baseSig: collectionsSignature(managed),
  };
}

function writeFileAtomic(file, text) {
  const dir = path.dirname(file);
  fs.mkdirSync(dir, { recursive: true });
  const tmp = path.join(dir, `.${path.basename(file)}.sg-${process.pid}-${Date.now()}.tmp`);
  let fd = null;
  try {
    fd = fs.openSync(tmp, 'w');
    fs.writeFileSync(fd, text, 'utf8');
    try {
      fs.fsyncSync(fd);
    } catch {}
    fs.closeSync(fd);
    fd = null;
    fs.renameSync(tmp, file);
  } catch (e) {
    try {
      if (fd !== null) fs.closeSync(fd);
    } catch {}
    try {
      if (fs.existsSync(tmp)) fs.unlinkSync(tmp);
    } catch {}
    throw e;
  }
}

/**
 * 把「受管静态收藏集」整体替换成 desired，并同步维护 modified / namespaces 侧车。
 * 返回 { ok, changed, backup, collections, stats, message }
 *   collections: 写入后文件里的全部可编辑静态收藏集（含被保留的忽略分组）
 */
export async function writeSteamCollections({
  steamId64,
  accountId,
  steamPath,
  desired = [],
  preserveNames = [],
  reason = '',
  backupRoot,
  requireClosed = true,
  nowSeconds,
} = {}) {
  if (requireClosed && process.env.SG_ALLOW_STEAM_RUNNING !== '1') {
    // 延迟加载，避免测试/纯函数调用时无关依赖
    const { isSteamRunning } = await import('./steam.js');
    if (isSteamRunning()) {
      throw fail('Steam 正在运行。请先从系统托盘完全退出 Steam，再写入分组。', 'STEAM_RUNNING');
    }
  }

  const state = readCloudStorageState({ steamId64, accountId, steamPath });
  const { paths, pairs, modified, namespaces, namespaceVersion } = state;
  const now = Number.isFinite(Number(nowSeconds)) ? Math.floor(Number(nowSeconds)) : Math.floor(Date.now() / 1000);

  const plan = planNamespaceWrite({
    pairs,
    desired,
    preserveNames,
    modified,
    namespaceVersion,
    now,
  });

  const editableNow = extractEditableCollections(pairs).map(({ id, name, appids }) => ({ id, name, appids }));
  if (!plan.changed) {
    return {
      ok: true,
      changed: false,
      backup: null,
      collections: editableNow,
      stats: { created: [], updated: [], deleted: [], unchanged: plan.unchanged },
      changedKeys: [],
    };
  }

  const backup = createBackup({
    backupRoot: backupRoot || backupsRoot(),
    accountId: paths.accountId,
    reason: reason || '写入 Steam 分组',
    summary: {
      created: plan.created.length,
      updated: plan.updated.length,
      deleted: plan.deleted.length,
      unchanged: plan.unchanged.length,
      groups: desired.length,
    },
    files: paths,
  });

  try {
    writeFileAtomic(paths.mainPath, JSON.stringify(plan.pairs));
    writeFileAtomic(paths.modifiedPath, JSON.stringify(plan.modified));
    writeFileAtomic(
      paths.namespacesPath,
      JSON.stringify(withNamespaceVersion(namespaces, plan.namespaceVersion)),
    );

    // 回读校验：主文件里的目标分组与墓碑、待上传队列、版本水位
    const rePairs = parseNamespacePairs(fs.readFileSync(paths.mainPath, 'utf8'));
    const deletedMap = new Map(plan.deletedKeys.map((k) => [k, plan.deleted[plan.deletedKeys.indexOf(k)] || '']));
    const v = verifyNamespaceWrite(rePairs, { desired, deleted: deletedMap });
    if (!v.ok) throw fail(`写入后校验失败：${v.error}`, 'VERIFY_FAILED');

    const reModified = JSON.parse(fs.readFileSync(paths.modifiedPath, 'utf8'));
    const modSet = new Set(Array.isArray(reModified) ? reModified.map(String) : []);
    for (const key of plan.changedKeys) {
      if (!modSet.has(key)) throw fail(`写入后校验失败：修改队列缺少 ${key}`, 'VERIFY_FAILED');
    }
    const reNs = namespaceVersionFromRecord(JSON.parse(fs.readFileSync(paths.namespacesPath, 'utf8')));
    if (reNs !== Number(plan.namespaceVersion)) {
      throw fail('写入后校验失败：版本记录不一致', 'VERIFY_FAILED');
    }
  } catch (e) {
    rollbackFilesFromBackup(backup.dir, paths);
    const err = e && e.code ? e : fail(`写入 Steam 分组失败：${e.message}`, 'WRITE_FAILED');
    throw err;
  }

  return {
    ok: true,
    changed: true,
    backup: { id: backup.id, dir: backup.dir, createdAt: backup.meta.createdAt },
    collections: plan.collections,
    stats: {
      created: plan.created,
      updated: plan.updated,
      deleted: plan.deleted,
      unchanged: plan.unchanged,
    },
    changedKeys: plan.changedKeys,
  };
}

/** 列出写入备份（供页面展示与恢复） */
export function listSteamBackups(backupRoot = backupsRoot()) {
  return listBackupDirs(backupRoot);
}

/**
 * 从备份恢复：不是直接覆盖文件，而是把备份里的收藏集作为目标状态走同一套写入流程，
 * 这样版本号、modified 队列都会正确更新，Steam 同步时不会用云端旧数据把它盖回去。
 */
export async function restoreSteamBackup({
  backupId,
  steamId64,
  accountId,
  steamPath,
  preserveNames = [],
  backupRoot,
  requireClosed = true,
} = {}) {
  const dirRoot = backupRoot || backupsRoot();
  const backup = getBackup(backupId, dirRoot);
  if (!backup) throw fail('找不到这份备份（可能已被清理）。', 'BAD_BACKUP');
  const backupMain = path.join(backup.dir, BACKUP_FILES.main);
  let pairs;
  try {
    pairs = parseNamespacePairs(fs.readFileSync(backupMain, 'utf8'));
  } catch (e) {
    throw fail(`备份文件已损坏：${e.message}`, 'BAD_BACKUP');
  }
  const preserve = new Set((preserveNames || []).map(trimName).filter(Boolean));
  const editable = extractEditableCollections(pairs);
  const desired = editable
    .filter((c) => !preserve.has(trimName(c.name)))
    .map((c) => ({ id: c.id, name: c.name, appids: c.appids }));
  if (!editable.length) throw fail('备份里没有可恢复的自定义分组。', 'BAD_BACKUP');

  const res = await writeSteamCollections({
    steamId64,
    accountId,
    steamPath,
    desired,
    preserveNames,
    reason: `恢复备份 ${backup.id}`,
    backupRoot: dirRoot,
    requireClosed,
  });
  return { ...res, restoredFrom: backup.id, backupMeta: backup.meta };
}

export { COLLECTION_PREFIX, NAMESPACE_ID, collectionsSignature };

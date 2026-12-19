/**
 * Steam 新版云存储文件（cloud-storage-namespace-1.json）里「自定义静态收藏集」的解析与写前计算。
 * 纯函数、不碰磁盘，便于测试。
 *
 * 文件格式（按 Steam 客户端实际写法）：
 *   [ [key, entry], ... ]
 *   key   = "user-collections.<collectionId>"
 *   entry = { key, timestamp, value, version, conflictResolutionMethod, strMethodId }
 *   value = 紧凑 JSON 字符串：{"id","name","added":[...],"removed":[...]}
 * 删除收藏集不能直接删条目，必须写入同 key 的墓碑：
 *   { key, timestamp, is_deleted: true, version }
 *
 * 只改写「user-collections.* 且 value 里有 added 数组」的静态收藏集；
 * favorite / hidden / from-tag-* / 动态收藏集（带 filterSpec）/ 其他云端数据一律原样保留。
 */
import crypto from 'node:crypto';

export const COLLECTION_PREFIX = 'user-collections.';
export const NAMESPACE_ID = 1;
export const UNION_METHOD_ID = 'union-collections';
const NON_CUSTOM_IDS = new Set(['favorite', 'hidden']);

function toInt(v) {
  const n = Number(v);
  return Number.isInteger(n) && n > 0 ? n : null;
}

function sortUniqueNumbers(list) {
  return [...new Set((Array.isArray(list) ? list : []).map(toInt).filter((n) => n !== null))].sort((a, b) => a - b);
}

/** entry 的 version 字段转数字（无效按 0） */
export function entryVersion(entry) {
  const n = Number(entry && entry.version);
  return Number.isFinite(n) && n > 0 ? Math.floor(n) : 0;
}

/** 解析单个可编辑静态收藏集；不是则返回 null */
export function parseEditableCollection(key, entry) {
  if (typeof key !== 'string' || !key.startsWith(COLLECTION_PREFIX)) return null;
  const keyId = key.slice(COLLECTION_PREFIX.length);
  if (!keyId || NON_CUSTOM_IDS.has(keyId) || keyId.startsWith('from-tag-')) return null;
  if (!entry || typeof entry !== 'object' || entry.is_deleted) return null;
  if (typeof entry.value !== 'string') return null;
  let payload;
  try {
    payload = JSON.parse(entry.value);
  } catch {
    return null;
  }
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) return null;
  // 动态收藏集（filterSpec）没有 added 成员列表，不能改写成静态列表
  if (!Array.isArray(payload.added)) return null;
  const id = String(payload.id ?? keyId).trim() || keyId;
  const name = String(payload.name ?? id).trim() || id;
  const removed = new Set(sortUniqueNumbers(payload.removed));
  const appids = sortUniqueNumbers(payload.added).filter((n) => !removed.has(n));
  return { key, keyId, id, name, appids, payload };
}

/**
 * 从完整 pairs 里提取所有可编辑的静态收藏集（含空组；保留 id/key/原始 payload）。
 * pairs: [[key, entry], ...]
 */
export function extractEditableCollections(pairs) {
  const out = [];
  for (const pair of Array.isArray(pairs) ? pairs : []) {
    if (!Array.isArray(pair) || pair.length < 2) continue;
    const c = parseEditableCollection(String(pair[0] ?? ''), pair[1]);
    if (c) out.push(c);
  }
  return out;
}

function normalizeName(name) {
  return String(name == null ? '' : name).replace(/\s+/g, ' ').trim();
}

function newCollectionId(taken) {
  for (let i = 0; i < 50; i++) {
    const id = `uc-${crypto.randomBytes(9).toString('base64url')}`;
    if (!taken.has(`${COLLECTION_PREFIX}${id}`)) return id;
  }
  throw new Error('无法生成不冲突的收藏集 ID');
}

function buildEntry({ key, payload, version, now, previous }) {
  return {
    key,
    timestamp: now,
    value: JSON.stringify(payload),
    version: String(version),
    conflictResolutionMethod:
      (previous && previous.conflictResolutionMethod) || 'custom',
    strMethodId: (previous && previous.strMethodId) || UNION_METHOD_ID,
  };
}

function buildTombstone(key, version, now) {
  return { key, timestamp: now, is_deleted: true, version: String(version) };
}

/** 有效成员比较：忽略 removed 残留、顺序与无关字段 */
function sameMembership(existing, name, appids) {
  if (!existing || existing.name !== name) return false;
  const a = existing.appids;
  if (a.length !== appids.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== appids[i]) return false;
  return true;
}

/**
 * 计算一次完整改写（不写盘）。
 *
 * desired: [{ id?, name, appids }] —— 本次操作后「受管静态收藏集」的完整目标状态。
 *   - 若带 id 且该 id 存在，按 id 匹配（可用于改名）；否则按名称匹配已有收藏集。
 *   - 未出现在 desired 里、且不在 preserveNames 中的可编辑静态收藏集会被写墓碑删除。
 * preserveNames: 名称在此集合里的收藏集（如「收藏夹」「已隐藏」或用户配置忽略的分组）原样保留，不受影响。
 * modified: 现有 cloud-storage-namespace-1.modified.json 内容（待上传 key 数组）。
 * namespaceVersion: 现有 cloud-storage-namespaces.json 里 namespace 1 的版本水位（数字）。
 *
 * 返回 { pairs, changed, created, updated, deleted, unchanged, changedKeys, modified, namespaceVersion, collections }
 */
export function planNamespaceWrite({
  pairs,
  desired = [],
  preserveNames = [],
  modified = [],
  namespaceVersion = 0,
  now = Math.floor(Date.now() / 1000),
  genId,
} = {}) {
  if (!Array.isArray(pairs)) throw new Error('命名空间文件内容不是数组，拒绝改写');
  const preserve = new Set(
    (Array.isArray(preserveNames) ? preserveNames : []).map(normalizeName).filter(Boolean),
  );
  const desiredList = [];
  const seenNames = new Set();
  for (const raw of Array.isArray(desired) ? desired : []) {
    const name = normalizeName(raw && raw.name);
    if (!name) throw Object.assign(new Error('目标分组名为空'), { code: 'BAD_GROUP_NAME' });
    const keyName = name.toLowerCase();
    if (seenNames.has(keyName)) {
      throw Object.assign(new Error(`目标分组有重名：「${name}」`), { code: 'DUPLICATE_GROUP' });
    }
    if (preserve.has(name)) {
      throw Object.assign(
        new Error(`分组「${name}」在忽略名单里，不能被自动分组改写`),
        { code: 'NAME_CONFLICT' },
      );
    }
    seenNames.add(keyName);
    desiredList.push({
      id: raw.id != null && String(raw.id).trim() ? String(raw.id).trim() : '',
      name,
      appids: sortUniqueNumbers(raw.appids),
    });
  }

  // 现有可编辑项，按文件顺序编号
  const existing = [];
  for (let i = 0; i < pairs.length; i++) {
    const pair = pairs[i];
    if (!Array.isArray(pair) || pair.length < 2) continue;
    const key = String(pair[0] ?? '');
    const c = parseEditableCollection(key, pair[1]);
    if (c) existing.push({ ...c, pairIndex: i });
  }

  // 被保留的（收藏夹/已隐藏/忽略名单）不参与匹配和删除
  const preserved = existing.filter((e) => preserve.has(e.name));
  const preservedIdx = new Set(preserved.map((e) => e.pairIndex));
  const pool = existing.filter((e) => !preservedIdx.has(e.pairIndex));

  const matchedByIndex = new Map(); // pairIndex -> desired item
  const usedDesired = new Set();
  // 按 id 匹配优先
  for (const d of desiredList) {
    if (!d.id) continue;
    const hit = pool.find((e) => e.id === d.id && !matchedByIndex.has(e.pairIndex));
    if (hit) {
      matchedByIndex.set(hit.pairIndex, d);
      usedDesired.add(d);
    }
  }
  // 再按名称匹配
  for (const d of desiredList) {
    if (usedDesired.has(d)) continue;
    const hit = pool.find((e) => e.name === d.name && !matchedByIndex.has(e.pairIndex));
    if (hit) {
      matchedByIndex.set(hit.pairIndex, d);
      usedDesired.add(d);
    }
  }

  // 名称冲突（目标与保留项重名已在上面拦截）；计算最高版本
  let maxVersion = Math.max(0, Math.floor(Number(namespaceVersion) || 0));
  for (const pair of pairs) {
    if (Array.isArray(pair) && pair[1] && typeof pair[1] === 'object') {
      maxVersion = Math.max(maxVersion, entryVersion(pair[1]));
    }
  }
  let nextVersion = maxVersion + 1;

  const takenKeys = new Set();
  for (const pair of pairs) if (Array.isArray(pair) && pair[0] != null) takenKeys.add(String(pair[0]));
  const mkId =
    typeof genId === 'function'
      ? (taken) => String(genId(taken))
      : newCollectionId;

  const result = [];
  const created = [];
  const updated = [];
  const deleted = [];
  const deletedKeys = [];
  const unchanged = [];
  const changedKeys = [];
  const processedDesired = new Set();

  for (let i = 0; i < pairs.length; i++) {
    const pair = pairs[i];
    if (!Array.isArray(pair) || pair.length < 2) {
      result.push(pair);
      continue;
    }
    const key = String(pair[0] ?? '');
    const entry = pair[1];
    if (!entry || typeof entry !== 'object' || entry.is_deleted) {
      result.push(pair);
      continue;
    }
    const ex = existing.find((e) => e.pairIndex === i);
    if (!ex) {
      // 非收藏数据（或动态/旧标签等）：原样保留
      result.push(pair);
      continue;
    }
    if (preservedIdx.has(i)) {
      result.push(pair);
      continue;
    }
    const d = matchedByIndex.get(i);
    if (!d) {
      // 不在目标状态里 → 墓碑删除
      result.push([key, buildTombstone(key, nextVersion++, now)]);
      deleted.push(ex.name);
      deletedKeys.push(key);
      changedKeys.push(key);
      continue;
    }
    processedDesired.add(d);
    if (sameMembership(ex, d.name, d.appids)) {
      result.push(pair);
      unchanged.push(d.name);
      continue;
    }
    const payload = {
      ...ex.payload,
      id: ex.id,
      name: d.name,
      added: d.appids,
      removed: [],
    };
    result.push([
      key,
      buildEntry({ key, payload, version: nextVersion++, now, previous: entry }),
    ]);
    updated.push(d.name);
    changedKeys.push(key);
  }

  // 新建收藏集（按 desired 顺序追加）
  for (const d of desiredList) {
    if (processedDesired.has(d)) continue;
    const id = mkId(takenKeys);
    const cid = id.startsWith('uc-') ? id : `uc-${id}`;
    const key = `${COLLECTION_PREFIX}${cid}`;
    if (takenKeys.has(key)) {
      throw Object.assign(new Error(`新收藏集 ID 冲突：${cid}`), { code: 'ID_CONFLICT' });
    }
    takenKeys.add(key);
    const payload = { id: cid, name: d.name, added: d.appids, removed: [] };
    result.push([key, buildEntry({ key, payload, version: nextVersion++, now })]);
    created.push(d.name);
    changedKeys.push(key);
  }

  const changed = changedKeys.length > 0;
  const oldPending = Array.isArray(modified) ? modified.map(String) : [];
  const nextModified = changed ? [...new Set([...oldPending, ...changedKeys])] : oldPending;
  const collections = extractEditableCollections(result).map(({ id, name, appids }) => ({
    id,
    name,
    appids,
  }));

  return {
    pairs: result,
    changed,
    created,
    updated,
    deleted,
    deletedKeys,
    unchanged,
    changedKeys,
    modified: nextModified,
    namespaceVersion: changed ? String(nextVersion - 1) : null,
    collections,
  };
}

/**
 * 一组收藏集的状态签名（用于判断生成方案后 Steam 里的分组是否被改过）。
 * 对顺序不敏感；包含 id / name / 有效成员。
 */
export function collectionsSignature(collections) {
  const norm = (Array.isArray(collections) ? collections : [])
    .map((c) => ({
      id: String((c && c.id) || ''),
      name: normalizeName(c && c.name),
      appids: sortUniqueNumbers(c && c.appids),
    }))
    .sort((a, b) => (a.id || a.name).localeCompare(b.id || b.name));
  return crypto.createHash('sha1').update(JSON.stringify(norm)).digest('hex').slice(0, 16);
}

/** 回读校验：期望的收藏集都在、名称/成员正确，且被删的 key 都成了墓碑 */
export function verifyNamespaceWrite(pairs, { desired = [], deleted } = {}) {
  const editable = extractEditableCollections(pairs);
  for (const d of desired) {
    const name = normalizeName(d.name);
    const appids = sortUniqueNumbers(d.appids);
    // 指定 id 一般用于按 id 匹配/改名；若该 id 在文件里已不存在（如备份恢复时旧 id 已墓碑，新建了同组名），按名称回退
    let hit = d.id ? editable.find((c) => c.id === d.id) : null;
    if (!hit) hit = editable.find((c) => c.name === name);
    if (!hit) return { ok: false, error: `回读时找不到分组「${name}」` };
    if (hit.name !== name) return { ok: false, error: `分组「${name}」名称写入不一致` };
    if (!sameMembership(hit, name, appids)) {
      return { ok: false, error: `分组「${name}」成员与预期不一致` };
    }
  }
  if (deleted && typeof deleted === 'object') {
    const alive = new Set(editable.map((c) => c.key));
    for (const [id, name] of deleted instanceof Map ? deleted : Object.entries(deleted)) {
      const key = id.startsWith(COLLECTION_PREFIX) ? id : `${COLLECTION_PREFIX}${id}`;
      if (alive.has(key)) return { ok: false, error: `旧分组「${name}」未删除干净` };
    }
  }
  return { ok: true };
}

/** 读取命名空间文件文本 → pairs（顶层必须是数组，否则抛错，避免损坏文件被覆盖） */
export function parseNamespacePairs(text) {
  if (typeof text !== 'string' || !text.trim()) {
    throw Object.assign(new Error('Steam 云端存储文件为空，拒绝改写'), { code: 'BAD_STORAGE_FILE' });
  }
  let data;
  try {
    data = JSON.parse(text);
  } catch (e) {
    throw Object.assign(new Error(`Steam 云端存储文件不是合法 JSON（${e.message}），拒绝改写`), {
      code: 'BAD_STORAGE_FILE',
    });
  }
  if (!Array.isArray(data)) {
    throw Object.assign(new Error('Steam 云端存储文件顶层不是数组，拒绝改写'), {
      code: 'BAD_STORAGE_FILE',
    });
  }
  return data;
}

/** 从 cloud-storage-namespaces.json 里取 namespace 1 的版本水位 */
export function namespaceVersionFromRecord(records) {
  let best = 0;
  for (const rec of Array.isArray(records) ? records : []) {
    if (!Array.isArray(rec) || rec.length < 2) continue;
    if (String(rec[0]) !== String(NAMESPACE_ID)) continue;
    const n = Number(rec[1]);
    if (Number.isFinite(n)) best = Math.max(best, Math.floor(n));
  }
  return best;
}

/** 更新 cloud-storage-namespaces.json 中 namespace 1 的版本水位（保留其他记录） */
export function withNamespaceVersion(records, version) {
  const list = Array.isArray(records) ? records : [];
  let found = false;
  const out = list.map((rec) => {
    if (Array.isArray(rec) && rec.length >= 2 && String(rec[0]) === String(NAMESPACE_ID)) {
      found = true;
      return [rec[0], String(version)];
    }
    return rec;
  });
  if (!found) out.push([NAMESPACE_ID, String(version)]);
  return out;
}

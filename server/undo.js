/**
 * 只撤销某一次「采用建议」的写入：
 *   - 只把那次改动过的游戏移回写入前的分组；之后的其他采用 / 撤销保持不动
 *   - 那次新建、撤销后已经空掉的分组一并删除
 *   - 对应的本地建议回到待办（旧版记录缺少快照时只把游戏放回待扫描，建议需重新生成）
 * 依赖 apply 记录里保存的 changes / localUndo；旧记录用相邻备份推断那次改了什么。
 * 注意：这不是整份备份回退——整体回退（restoreBackupToSteam）仍会连同此后的改动一起恢复。
 */
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { loadConfig, loadDb, saveDb } from './store.js';
import { readManagedCollections, writeSteamCollections } from './steam-write.js';
import { BACKUP_FILES, getBackup, listBackups } from './backups.js';
import { extractEditableCollections, parseNamespacePairs } from './collection-format.js';
import { steamId64ToAccountId } from './steam.js';
import { buildState } from './state.js';
import { UserError, isJobActive } from './jobs.js';

function nowIso() {
  return new Date().toISOString();
}

function trimName(name) {
  return String(name == null ? '' : name).replace(/\s+/g, ' ').trim();
}

function findApply(list, { applyId = '', backupId = '' } = {}) {
  const id = String(applyId || '').trim();
  const bid = String(backupId || '').trim();
  if (!id && !bid) return null;
  const index = list.findIndex(
    (a) => a && ((id && String(a.id) === id) || (bid && a.backupId && String(a.backupId) === bid)),
  );
  return index < 0 ? null : { entry: list[index], index };
}

/** 某条记录涉及过的 appid（新格式记录有 changes / localUndo） */
function touchedAppids(entry) {
  const ids = new Set();
  for (const c of Array.isArray(entry.changes) ? entry.changes : []) {
    const n = Number(c && c.appid);
    if (Number.isFinite(n)) ids.add(n);
  }
  for (const l of Array.isArray(entry.localUndo) ? entry.localUndo : []) {
    const n = Number(l && l.appid);
    if (Number.isFinite(n)) ids.add(n);
  }
  return ids;
}

/* ---------- 旧记录（升级前写入、没有 changes）的改动推断 ---------- */

function readBackupManaged(backupId, preserveNames) {
  const b = getBackup(backupId);
  if (!b) return null;
  try {
    const pairs = parseNamespacePairs(fs.readFileSync(path.join(b.dir, BACKUP_FILES.main), 'utf8'));
    const preserve = new Set((preserveNames || []).map(trimName).filter(Boolean));
    return extractEditableCollections(pairs)
      .filter((c) => !preserve.has(trimName(c.name)))
      .map((c) => ({ name: c.name, appids: [...c.appids] }));
  } catch {
    return null;
  }
}

function membershipOf(collections) {
  const map = new Map();
  for (const c of collections || []) {
    for (const id of c.appids || []) {
      if (!map.has(id)) map.set(id, new Set());
      map.get(id).add(c.name);
    }
  }
  return map;
}

/** 对比写入前（备份）与写入后（下一份相邻备份 / 当前实时状态），还原那次采用的逐条改动 */
function diffCollections(before, after) {
  const bMap = membershipOf(before);
  const aMap = membershipOf(after);
  const ids = [...new Set([...bMap.keys(), ...aMap.keys()])].sort((x, y) => x - y);
  const changes = [];
  for (const appid of ids) {
    const b = bMap.get(appid) || new Set();
    const a = aMap.get(appid) || new Set();
    const bArr = [...b].sort();
    const aArr = [...a].sort();
    if (bArr.join('\u0000') === aArr.join('\u0000')) continue;
    const added = aArr.filter((n) => !b.has(n));
    const removed = bArr.filter((n) => !a.has(n));
    if (!added.length) continue; // 只被移出/删除不是「采用建议」写入的形态
    for (const toGroup of added) {
      changes.push({
        appid,
        name: '',
        type: removed.length ? 'move' : 'add',
        toGroup,
        fromGroups: removed.filter((n) => n !== toGroup),
      });
    }
  }
  return changes;
}

function legacyChanges(entry, { steamId64, preserveNames }) {
  if (!entry.backupId) return [];
  const asc = [...listBackups()].sort((a, b) => String(a.id).localeCompare(String(b.id)));
  const i = asc.findIndex((b) => b.id === entry.backupId);
  if (i < 0) return [];
  const before = readBackupManaged(asc[i].id, preserveNames);
  if (!before) return [];
  let after;
  if (i + 1 < asc.length) {
    after = readBackupManaged(asc[i + 1].id, preserveNames);
  } else {
    // 这份就是最新的备份：之后没有别的写入改过分组，当前实时分组就是那次采用后的状态
    try {
      after = readManagedCollections({ steamId64, preserveNames }).managed.map((c) => ({
        name: c.name,
        appids: [...c.appids],
      }));
    } catch {
      after = null;
    }
  }
  if (!after) return [];
  return diffCollections(before, after);
}

/* ---------- 撤销 ---------- */

/**
 * 只撤销一次「采用建议」。
 * body: { applyId } 或 { backupId }（两者都能定位同一份写入记录）
 */
export async function undoApply({ applyId = '', backupId = '' } = {}) {
  if (isJobActive()) {
    throw new UserError('有任务正在进行（扫描/分析/生成方案），请等它完成后再撤销。', 'JOB_BUSY');
  }
  const config = loadConfig();
  if (!config.steamId64) {
    throw new UserError('还没有填写 SteamID64，无法定位并恢复 Steam 分组。', 'NEED_STEAM_ID');
  }
  const preserveNames = config.ignoreCollections || [];
  const db = loadDb();
  const list = Array.isArray(db.applies) ? db.applies : [];
  const hit = findApply(list, { applyId, backupId });
  if (!hit) {
    throw new UserError('找不到这次写入记录（可能已被清理），请刷新「记录与备份」页后再试。', 'NOT_FOUND');
  }
  const { entry, index } = hit;
  if (entry.kind !== 'suggestions' && entry.kind !== 'regroup') {
    throw new UserError(
      '只有「采用建议」与「按规则重置」可以只撤销那一次；「恢复备份」「撤销写入」请用「整体回退到这份备份」。',
      'NOT_UNDOABLE',
    );
  }
  if (entry.undone) {
    throw new UserError(
      entry.kind === 'regroup' ? '这次重置已经撤销过了。' : '这次采用已经撤销过了。',
      'ALREADY_UNDONE',
    );
  }

  const newer = list.slice(0, index).filter(Boolean);
  if (entry.kind === 'regroup') {
    const newerSteam = newer.filter((a) => ['restore', 'regroup', 'suggestions', 'undo'].includes(a.kind));
    if (newerSteam.length) {
      throw new UserError(
        '这次按规则重置之后又做过写入 / 撤销 / 恢复操作，分组已经不是重置后的状态，无法只撤销这一次；请改用「整体回退」。',
        'NOT_UNDOABLE',
      );
    }
  } else if (newer.some((a) => a.kind === 'restore' || a.kind === 'regroup')) {
    throw new UserError(
      '这次采用之后又做过「按规则重置」或「恢复备份」，整组已经被重写，无法只撤销那一次；请改用整体回退，或重新生成建议后再处理。',
      'NOT_UNDOABLE',
    );
  }
  const legacy = entry.kind === 'suggestions' && !Array.isArray(entry.changes);
  if (legacy && newer.some((a) => a.kind !== 'suggestions')) {
    // 旧记录没有逐条改动，只能靠相邻备份推断；中间夹着撤销会让推断失准
    throw new UserError(
      '这条写入记录来自旧版本，且之后还有撤销记录，无法可靠地只撤销这一次；请改用整体回退。',
      'NOT_UNDOABLE',
    );
  }

  const newerTouched = new Set();
  for (const a of newer) {
    for (const id of touchedAppids(a)) newerTouched.add(id);
  }

  const changes = legacy ? legacyChanges(entry, { steamId64: config.steamId64, preserveNames }) : (entry.changes || []).slice();
  const rawLocalUndo = entry.localUndo;
  const regroupSnapshot =
    entry.kind === 'regroup' && rawLocalUndo && !Array.isArray(rawLocalUndo) && typeof rawLocalUndo === 'object'
      ? rawLocalUndo
      : null;
  const localUndo = Array.isArray(rawLocalUndo) ? rawLocalUndo : [];
  if (!changes.length && !localUndo.length && !regroupSnapshot) {
    throw new UserError(
      legacy
        ? '这条旧写入记录缺少撤销所需的信息，也没有可用来推断改动的相邻备份；请改用整体回退到这份备份。'
        : '这次写入没有可撤销的改动。',
      'NOT_UNDOABLE',
    );
  }

  // 以磁盘上的实时分组为准，把这次改动逐条反做；之后其他操作改过的游戏直接跳过
  const live = readManagedCollections({ steamId64: config.steamId64, preserveNames });
  const working = live.managed.map((c) => ({ id: c.id, name: c.name, appids: new Set(c.appids) }));
  const reverted = [];
  const skipped = [];
  const restoredGroups = new Set();

  for (const ch of [...changes].reverse()) {
    const appid = Number(ch.appid);
    const name = ch.name || '';
    if (newerTouched.has(appid)) {
      skipped.push({ appid, name, toGroup: ch.toGroup, why: 'later' });
      continue;
    }
    if (ch.type === 'remove' || !ch.toGroup) {
      // 重置时被移出所有分组的游戏（例如后来被忽略的）：恢复回原分组
      let touched = false;
      for (const from of Array.isArray(ch.fromGroups) ? ch.fromGroups : []) {
        if (!from) continue;
        let g = working.find((c) => c.name === from);
        const fresh = !g;
        if (!g) {
          g = { id: null, name: from, appids: new Set() };
          working.push(g);
        }
        if (!g.appids.has(appid)) {
          g.appids.add(appid);
          restoredGroups.add(from);
          touched = true;
        } else if (fresh) {
          // 创建了空组但游戏已在其中，不算改动
        }
      }
      if (touched) reverted.push({ appid, name, toGroup: '', fromGroups: [...(ch.fromGroups || [])] });
      continue;
    }
    const target = working.find((c) => c.name === ch.toGroup);
    if (!target || !target.appids.has(appid)) {
      skipped.push({ appid, name, toGroup: ch.toGroup, why: 'moved' });
      continue;
    }
    target.appids.delete(appid);
    for (const from of Array.isArray(ch.fromGroups) ? ch.fromGroups : []) {
      if (!from || from === ch.toGroup) continue;
      let g = working.find((c) => c.name === from);
      if (!g) {
        g = { id: null, name: from, appids: new Set() };
        working.push(g);
      }
      g.appids.add(appid);
      restoredGroups.add(from);
    }
    reverted.push({ appid, name, toGroup: ch.toGroup, fromGroups: [...(ch.fromGroups || [])] });
  }

  // 那次采用新建、现在已空的分组一并删掉（Steam 会写墓碑）
  const removedGroups = [];
  for (const gname of Array.isArray(entry.createdGroups) ? entry.createdGroups : []) {
    const idx = working.findIndex((c) => c.name === gname);
    if (idx >= 0 && working[idx].appids.size === 0) {
      working.splice(idx, 1);
      removedGroups.push(gname);
    }
  }

  let writeResult = null;
  if (reverted.length || removedGroups.length) {
    const desired = working.map((c) => ({ id: c.id || undefined, name: c.name, appids: [...c.appids] }));
    const reason =
      entry.kind === 'regroup'
        ? `撤销按规则重置：${reverted.length} 款游戏恢复重置前的分组`
        : reverted.length === 1 && reverted[0].name
          ? `撤销采用：《${reverted[0].name}》移出「${reverted[0].toGroup}」`
          : `撤销采用：${reverted.length} 款游戏移回原分组`;
    writeResult = await writeSteamCollections({
      steamId64: config.steamId64,
      desired,
      preserveNames,
      reason,
    });
    db.groups = (writeResult.collections || [])
      .filter((c) => c.appids.length > 0)
      .map((c) => ({ name: c.name, appids: c.appids }));
    db.collectionsSource = 'cloudstorage';
    db.collectionsUserId = steamId64ToAccountId(config.steamId64) || db.collectionsUserId || '';
  }

  // 本地记录：那次归档掉的建议回到待办；按规则重置则还原重置前的建议 / 首次审视 / 描述快照
  if (!db.suggestions) db.suggestions = {};
  if (!db.suggestedOnce) db.suggestedOnce = {};
  const now = nowIso();
  const revertedIds = new Set(reverted.map((r) => r.appid));
  const restoredLocal = [];
  if (entry.kind === 'regroup') {
    if (regroupSnapshot) {
      db.suggestions = regroupSnapshot.suggestions && typeof regroupSnapshot.suggestions === 'object' ? regroupSnapshot.suggestions : {};
      db.suggestedOnce =
        regroupSnapshot.suggestedOnce && typeof regroupSnapshot.suggestedOnce === 'object' ? regroupSnapshot.suggestedOnce : {};
      db.groupProfiles =
        regroupSnapshot.groupProfiles && typeof regroupSnapshot.groupProfiles === 'object' ? regroupSnapshot.groupProfiles : {};
    } else {
      db.suggestions = {};
      db.suggestedOnce = {};
      db.groupProfiles = {};
    }
  } else if (legacy) {
    for (const appid of revertedIds) {
      if (newerTouched.has(appid)) continue;
      delete db.suggestedOnce[String(appid)];
      restoredLocal.push(appid);
    }
  } else {
    for (const lu of localUndo) {
      const appid = Number(lu.appid);
      if (!Number.isFinite(appid) || newerTouched.has(appid)) continue;
      const kind = lu.kind || 'keep';
      if (kind !== 'keep' && !revertedIds.has(appid)) continue;
      const key = String(appid);
      if (lu.prevSuggestedOnce == null) delete db.suggestedOnce[key];
      else db.suggestedOnce[key] = lu.prevSuggestedOnce;
      if (lu.suggestion) db.suggestions[key] = JSON.parse(JSON.stringify(lu.suggestion));
      else delete db.suggestions[key];
      restoredLocal.push(appid);
    }
  }

  const undoId = crypto.randomUUID().slice(0, 8);
  const parts = [];
  if (entry.kind === 'regroup') {
    if (reverted.length) {
      parts.push(`已撤销这次按规则重置：${reverted.length} 款游戏恢复重置前的分组`);
      if (removedGroups.length) parts.push(`空掉的临时分组已删除：${removedGroups.join('、')}`);
    } else {
      parts.push('已撤销这次按规则重置：Steam 分组无需改动');
    }
    if (regroupSnapshot) parts.push('本地建议、首次审视记录与分组描述已还原');
    if (skipped.length) {
      parts.push(`${skipped.length} 款因之后的操作已改动而跳过：${skipped.map((s) => s.name || `#${s.appid}`).join('、')}`);
    }
  } else if (reverted.length) {
    const toNames = [...new Set(reverted.map((r) => `「${r.toGroup}」`).filter((x) => x !== '「」'))];
    parts.push(
      `已撤销这次采用：${reverted.length} 款移出${toNames.slice(0, 2).join('')}${toNames.length > 2 ? '等' : ''}并恢复原分组` +
        (restoredGroups.size ? `（恢复分组：${[...restoredGroups].join('、')}）` : ''),
    );
    if (removedGroups.length) parts.push(`空掉的临时分组已删除：${removedGroups.join('、')}`);
  } else if (!changes.length) {
    parts.push('已撤销：这次只归档了「保留当前分组」建议，Steam 未改动');
  }
  if (entry.kind !== 'regroup' && skipped.length) {
    parts.push(`${skipped.length} 款因之后的操作已改动而跳过：${skipped.map((s) => s.name || `#${s.appid}`).join('、')}`);
  }
  if (restoredLocal.length) {
    parts.push(
      legacy
        ? `${restoredLocal.length} 款旧记录没有保存原建议文本，已放回待办（可重新生成建议）`
        : `${restoredLocal.length} 款对应建议已回到待办`,
    );
  }
  if (writeResult && writeResult.changed === false && reverted.length) {
    parts.push('Steam 分组已经与撤销后的状态一致，无需改动');
  } else if (writeResult && writeResult.backup) {
    parts.push(`撤销前的分组已备份（${writeResult.backup.id}）`);
  }
  const summary = parts.join('；') || (entry.kind === 'regroup' ? '已撤销这次按规则重置' : '已撤销这次采用');

  entry.undone = {
    at: now,
    undoId,
    reverted: reverted.map((r) => r.appid),
    skipped: skipped.map((s) => s.appid),
  };
  const undoEntry = {
    id: undoId,
    at: now,
    kind: 'undo',
    summary,
    undoneApplyId: entry.id,
    backupId: (writeResult && writeResult.backup && writeResult.backup.id) || '',
    reverted: reverted.length,
    skipped: skipped.length,
  };
  db.applies = [undoEntry, ...list].slice(0, 30);
  saveDb(db);

  return {
    ok: true,
    state: buildState(),
    message: summary,
    summary: {
      applyId: entry.id,
      undoId,
      reverted: reverted.map((r) => r.appid),
      skipped: skipped.map((s) => s.appid),
      removedGroups,
      backupId: undoEntry.backupId,
    },
  };
}

export { findApply };

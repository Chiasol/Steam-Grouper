//! 撤销链：只撤销某一次「采用建议」，以及把分组整体恢复到某份备份。
//! 对应 Node 版 server/undo.js 与 steam-write.js 的 restoreSteamBackup。

use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;

use serde::Serialize;

use crate::backups::list_backups;
use crate::collection::DesiredCollection;
use crate::error::SgError;
use crate::paths::StoragePaths;
use crate::steam_write::{
    read_managed_collections, restore_steam_backup, write_steam_collections, RestoreOptions,
    WriteResult,
};
use crate::store::{load_store, random_hex, save_store, ApplyEntry, Change, UndoMark};

use crate::apply::GroupSet;

fn now_iso() -> String {
    crate::util::iso_now()
}

pub struct UndoOptions {
    pub paths: StoragePaths,
    pub data_dir: PathBuf,
    pub backup_root: PathBuf,
    pub preserve_names: Vec<String>,
    pub apply_id: Option<String>,
    pub now_seconds: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoResult {
    pub message: String,
    pub apply_id: String,
    pub undo_id: String,
    pub reverted: Vec<i64>,
    pub skipped: Vec<i64>,
    pub removed_groups: Vec<String>,
    pub backup_id: String,
    pub write: Option<WriteResult>,
}

/// 只撤销一次「采用建议」：以磁盘上的实时分组为准，把这次改动逐条反做；
/// 之后其他操作改过的游戏直接跳过。
pub fn undo_apply(opts: &UndoOptions) -> Result<UndoResult, SgError> {
    let data_dir = opts.data_dir.clone();
    let mut store = load_store(&data_dir)?;
    let mut list = store.applies.clone();

    let index = match opts.apply_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => list
            .iter()
            .position(|e| e.id == id || (!e.backup_id.is_empty() && e.backup_id == id))
            .ok_or_else(|| {
                SgError::new(
                    "NOT_FOUND",
                    "找不到这次写入记录（可能已被清理），请刷新「记录与备份」页后再试。",
                )
            })?,
        None => list
            .iter()
            .position(|e| e.kind == "suggestions" && e.undone.is_none())
            .ok_or_else(|| {
                SgError::new(
                    "NOT_FOUND",
                    "没有可撤销的采用记录；可先用 restore 整体恢复备份。",
                )
            })?,
    };
    let entry = list[index].clone();
    if entry.kind != "suggestions" {
        return Err(SgError::new(
            "NOT_UNDOABLE",
            "只有「采用建议」可以只撤销那一次；「恢复备份」请用整体回退。",
        ));
    }
    if entry.undone.is_some() {
        return Err(SgError::new("ALREADY_UNDONE", "这次采用已经撤销过了。"));
    }

    let newer: Vec<ApplyEntry> = list[..index].to_vec();
    if newer
        .iter()
        .any(|a| a.kind == "restore" || a.kind == "regroup")
    {
        return Err(SgError::new(
            "NOT_UNDOABLE",
            "这次采用之后又做过「恢复备份」或「按规则重置」，整组已经被重写，无法只撤销那一次；请改用整体回退。",
        ));
    }
    if entry.changes.is_empty() {
        return Err(SgError::new(
            "NOT_UNDOABLE",
            "这次写入没有可撤销的改动。",
        ));
    }

    let mut newer_touched: HashSet<i64> = HashSet::new();
    for a in &newer {
        for c in &a.changes {
            newer_touched.insert(c.appid);
        }
    }

    let (_state, managed) = read_managed_collections(&opts.paths, &opts.preserve_names)?;
    let mut working: Vec<GroupSet> = managed
        .into_iter()
        .map(|c| GroupSet {
            id: c.id,
            name: c.name,
            appids: c.appids.into_iter().collect(),
        })
        .collect();

    let mut reverted: Vec<Change> = Vec::new();
    let mut skipped: Vec<Change> = Vec::new();

    for ch in entry.changes.iter().rev() {
        if newer_touched.contains(&ch.appid) {
            skipped.push(ch.clone());
            continue;
        }
        if ch.kind == "remove" || ch.to_group.is_empty() {
            for from in &ch.from_groups {
                if from.is_empty() {
                    continue;
                }
                let idx = match working.iter().position(|g| &g.name == from) {
                    Some(i) => i,
                    None => {
                        working.push(GroupSet {
                            id: String::new(),
                            name: from.clone(),
                            appids: BTreeSet::new(),
                        });
                        working.len() - 1
                    }
                };
                working[idx].appids.insert(ch.appid);
            }
            reverted.push(ch.clone());
            continue;
        }
        let Some(target_idx) = working.iter().position(|g| g.name == ch.to_group) else {
            skipped.push(ch.clone());
            continue;
        };
        if !working[target_idx].appids.contains(&ch.appid) {
            skipped.push(ch.clone());
            continue;
        }
        working[target_idx].appids.remove(&ch.appid);
        for from in &ch.from_groups {
            if from.is_empty() || from == &ch.to_group {
                continue;
            }
            let idx = match working.iter().position(|g| &g.name == from) {
                Some(i) => i,
                None => {
                    working.push(GroupSet {
                        id: String::new(),
                        name: from.clone(),
                        appids: BTreeSet::new(),
                    });
                    working.len() - 1
                }
            };
            working[idx].appids.insert(ch.appid);
        }
        reverted.push(ch.clone());
    }

    // 那次采用新建、现在已空的分组一并删掉（Steam 会写墓碑）
    let mut removed_groups: Vec<String> = Vec::new();
    for gname in &entry.created_groups {
        if let Some(pos) = working
            .iter()
            .position(|g| &g.name == gname && g.appids.is_empty())
        {
            working.remove(pos);
            removed_groups.push(gname.clone());
        }
    }

    let mut write_result: Option<WriteResult> = None;
    if !reverted.is_empty() || !removed_groups.is_empty() {
        let desired: Vec<DesiredCollection> = working
            .iter()
            .map(|g| DesiredCollection {
                id: if g.id.is_empty() {
                    None
                } else {
                    Some(g.id.clone())
                },
                name: g.name.clone(),
                appids: g.appids.iter().copied().collect(),
            })
            .collect();
        let reason = if reverted.len() == 1 && !reverted[0].name.trim().is_empty() {
            format!(
                "撤销采用：《{}》移出「{}」",
                reverted[0].name.trim(),
                reverted[0].to_group
            )
        } else {
            format!("撤销采用：{} 款游戏移回原分组", reverted.len())
        };
        write_result = Some(write_steam_collections(&crate::steam_write::WriteOptions {
            paths: opts.paths.clone(),
            desired,
            preserve_names: opts.preserve_names.clone(),
            reason,
            backup_root: opts.backup_root.clone(),
            require_closed: true,
            now_seconds: opts.now_seconds,
        })?);
    }

    let undo_id = random_hex(4);
    let at = now_iso();
    let reverted_ids: Vec<i64> = reverted.iter().map(|c| c.appid).collect();
    let skipped_ids: Vec<i64> = skipped.iter().map(|c| c.appid).collect();

    let mut parts: Vec<String> = Vec::new();
    if !reverted.is_empty() {
        let mut to_names: Vec<String> = Vec::new();
        for r in &reverted {
            if !r.to_group.is_empty() {
                let label = format!("「{}」", r.to_group);
                if !to_names.contains(&label) {
                    to_names.push(label);
                }
            }
        }
        let mut text = format!(
            "已撤销这次采用：{} 款移出{}{}并恢复原分组",
            reverted.len(),
            to_names
                .iter()
                .take(2)
                .cloned()
                .collect::<Vec<_>>()
                .join(""),
            if to_names.len() > 2 { "等" } else { "" }
        );
        let restored: Vec<String> = {
            let mut v: Vec<String> = Vec::new();
            for r in &reverted {
                for f in &r.from_groups {
                    if !f.is_empty() && !v.contains(f) {
                        v.push(f.clone());
                    }
                }
            }
            v
        };
        if !restored.is_empty() {
            text.push_str(&format!("（恢复分组：{}）", restored.join("、")));
        }
        parts.push(text);
    }
    if !removed_groups.is_empty() {
        parts.push(format!(
            "空掉的临时分组已删除：{}",
            removed_groups.join("、")
        ));
    }
    if !skipped.is_empty() {
        let names: Vec<String> = skipped
            .iter()
            .map(|s| {
                if s.name.trim().is_empty() {
                    format!("#{}", s.appid)
                } else {
                    s.name.trim().to_string()
                }
            })
            .collect();
        parts.push(format!(
            "{} 款因之后的操作已改动而跳过：{}",
            skipped.len(),
            names.join("、")
        ));
    }
    if parts.is_empty() {
        parts.push("已撤销这次采用：Steam 分组无需改动".to_string());
    }
    if let Some(wr) = &write_result {
        if !wr.changed && !reverted.is_empty() {
            parts.push("Steam 分组已经与撤销后的状态一致，无需改动".to_string());
        } else if let Some(b) = &wr.backup {
            parts.push(format!("撤销前的分组已备份（{}）", b.id));
        }
    }
    let message = parts.join("；");
    let backup_id = write_result
        .as_ref()
        .and_then(|w| w.backup.as_ref())
        .map(|b| b.id.clone())
        .unwrap_or_default();

    // 更新原记录与追加撤销记录
    list[index].undone = Some(UndoMark {
        at: at.clone(),
        undo_id: undo_id.clone(),
        reverted: reverted_ids.clone(),
        skipped: skipped_ids.clone(),
    });
    let undo_entry = ApplyEntry {
        id: undo_id.clone(),
        at,
        kind: "undo".to_string(),
        summary: message.clone(),
        added: 0,
        moved: 0,
        kept: 0,
        groups_touched: Vec::new(),
        created_groups: Vec::new(),
        backup_id: backup_id.clone(),
        changes: Vec::new(),
        undone: None,
        undone_apply_id: Some(entry.id.clone()),
        reverted: Some(reverted.len() as i64),
        skipped: Some(skipped.len() as i64),
        restored_from: None,
    };
    let mut next_list = vec![undo_entry];
    next_list.extend(list);
    store.applies = next_list.into_iter().take(30).collect();
    save_store(&data_dir, &store)?;

    Ok(UndoResult {
        message,
        apply_id: entry.id,
        undo_id,
        reverted: reverted_ids,
        skipped: skipped_ids,
        removed_groups,
        backup_id,
        write: write_result,
    })
}

pub struct RestoreChainOptions {
    pub paths: StoragePaths,
    pub data_dir: PathBuf,
    pub backup_root: PathBuf,
    pub preserve_names: Vec<String>,
    pub backup_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreChainResult {
    pub message: String,
    pub restored_from: String,
    pub backup_id: String,
    pub write: WriteResult,
}

/// 整体回退：把分组恢复到指定备份（默认最新一份），并记录一条 restore 记录。
pub fn restore_from_backup(opts: &RestoreChainOptions) -> Result<RestoreChainResult, SgError> {
    let wanted = opts.backup_id.trim();
    let target_id = if wanted.is_empty() || wanted.eq_ignore_ascii_case("latest") {
        let list = list_backups(&opts.backup_root);
        let first = list
            .first()
            .ok_or_else(|| SgError::new("BAD_BACKUP", "没有可用的备份。"))?;
        first.id.clone()
    } else {
        wanted.to_string()
    };

    let restored = restore_steam_backup(&RestoreOptions {
        backup_id: target_id,
        paths: opts.paths.clone(),
        preserve_names: opts.preserve_names.clone(),
        backup_root: opts.backup_root.clone(),
        require_closed: true,
    })?;

    let at = now_iso();
    let pre_backup_id = restored
        .write
        .backup
        .as_ref()
        .map(|b| b.id.clone())
        .unwrap_or_default();
    let message = if restored.write.changed {
        format!(
            "已恢复到备份 {}（恢复前状态已备份：{}）",
            restored.restored_from, pre_backup_id
        )
    } else {
        format!(
            "已恢复到备份 {}（当前分组与备份一致，无需改动）",
            restored.restored_from
        )
    };

    let mut store = load_store(&opts.data_dir)?;
    let entry = ApplyEntry {
        id: random_hex(4),
        at,
        kind: "restore".to_string(),
        summary: message.clone(),
        added: 0,
        moved: 0,
        kept: 0,
        groups_touched: Vec::new(),
        created_groups: Vec::new(),
        backup_id: pre_backup_id.clone(),
        changes: Vec::new(),
        undone: None,
        undone_apply_id: None,
        reverted: None,
        skipped: None,
        restored_from: Some(restored.restored_from.clone()),
    };
    let mut applies = vec![entry];
    applies.extend(store.applies.drain(..));
    store.applies = applies.into_iter().take(30).collect();
    save_store(&opts.data_dir, &store)?;

    Ok(RestoreChainResult {
        message,
        restored_from: restored.restored_from,
        backup_id: pre_backup_id,
        write: restored.write,
    })
}

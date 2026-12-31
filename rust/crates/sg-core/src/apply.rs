//! 采用建议并写入 Steam（垂直切片：直接给出 appid → 分组，add / move 两种模式）。
//! 对应 Node 版 server/apply.js 的写入主链。

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde::Serialize;

use crate::collection::DesiredCollection;
use crate::error::SgError;
use crate::paths::{normalize_name, StoragePaths};
use crate::steam_write::{
    read_managed_collections, write_steam_collections, WriteOptions, WriteResult,
};
use crate::store::{load_store, random_hex, save_store, ApplyEntry, Change};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyMode {
    Add,
    Move,
}

impl ApplyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ApplyMode::Add => "add",
            ApplyMode::Move => "move",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ApplyOp {
    pub appid: i64,
    pub name: String,
    pub mode: ApplyMode,
    pub to_group: String,
}

pub struct ApplyOptions {
    pub paths: StoragePaths,
    pub data_dir: PathBuf,
    pub backup_root: PathBuf,
    pub preserve_names: Vec<String>,
    pub ops: Vec<ApplyOp>,
    pub reason: Option<String>,
    pub now_seconds: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplySummary {
    pub applied_games: usize,
    pub added: usize,
    pub moved: usize,
    pub kept: usize,
    pub created_groups: Vec<String>,
    pub backup_id: String,
    pub apply_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    pub message: String,
    pub apply_id: String,
    pub summary: ApplySummary,
    pub write: WriteResult,
}

#[derive(Debug, Clone)]
pub(crate) struct GroupSet {
    pub id: String,
    pub name: String,
    pub appids: BTreeSet<i64>,
}

fn now_iso() -> String {
    crate::util::iso_now()
}

/// 对实时分组执行采用操作并写入 Steam；成功后记录一条 applies。
pub fn apply_games(opts: &ApplyOptions) -> Result<ApplyResult, SgError> {
    if opts.ops.is_empty() {
        return Err(SgError::new("BAD_REQUEST", "没有指定要采用的游戏或分组。"));
    }

    let mut ops = opts.ops.clone();
    for op in &mut ops {
        let name = normalize_name(&op.to_group);
        if name.is_empty() {
            return Err(SgError::new(
                "BAD_GROUP_NAME",
                "建议分组不能为空，请填一个分组名再采用。",
            ));
        }
        if name.chars().count() > 100 {
            return Err(SgError::new("BAD_GROUP_NAME", "分组名过长（最多 100 字）。"));
        }
        if op.appid <= 0 {
            return Err(SgError::new("BAD_REQUEST", "appid 不正确。"));
        }
        op.to_group = name;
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

    let mut changes: Vec<Change> = Vec::new();
    let mut added_count = 0usize;
    let mut moved_count = 0usize;

    for op in &ops {
        // 写入前在实时分组里的位置，供「只撤销这次采用」把游戏移回原分组
        let live_from: Vec<String> = working
            .iter()
            .filter(|g| g.name != op.to_group && g.appids.contains(&op.appid))
            .map(|g| g.name.clone())
            .collect();

        let target_idx = match working.iter().position(|g| g.name == op.to_group) {
            Some(i) => i,
            None => {
                working.push(GroupSet {
                    id: String::new(),
                    name: op.to_group.clone(),
                    appids: BTreeSet::new(),
                });
                working.len() - 1
            }
        };

        if op.mode == ApplyMode::Move {
            for (i, g) in working.iter_mut().enumerate() {
                if i != target_idx {
                    g.appids.remove(&op.appid);
                }
            }
        }
        working[target_idx].appids.insert(op.appid);

        match op.mode {
            ApplyMode::Add => added_count += 1,
            ApplyMode::Move => moved_count += 1,
        }
        changes.push(Change {
            appid: op.appid,
            name: op.name.clone(),
            kind: op.mode.as_str().to_string(),
            to_group: op.to_group.clone(),
            from_groups: live_from,
        });
    }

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

    let reason = opts.reason.clone().unwrap_or_else(|| {
        if ops.len() == 1 {
            let op = &ops[0];
            let disp = if op.name.trim().is_empty() {
                format!("#{}", op.appid)
            } else {
                op.name.trim().to_string()
            };
            format!("采用建议：《{}》→「{}」", disp, op.to_group)
        } else {
            format!("采用 {} 条分组建议", ops.len())
        }
    });

    let write = write_steam_collections(&WriteOptions {
        paths: opts.paths.clone(),
        desired,
        preserve_names: opts.preserve_names.clone(),
        reason,
        backup_root: opts.backup_root.clone(),
        require_closed: true,
        now_seconds: opts.now_seconds,
    })?;

    let created_groups = write.stats.created.clone();
    let backup_id = write
        .backup
        .as_ref()
        .map(|b| b.id.clone())
        .unwrap_or_default();
    let apply_id = random_hex(4);

    let mut parts: Vec<String> = Vec::new();
    let mut bits: Vec<String> = Vec::new();
    if added_count > 0 {
        bits.push(format!("{} 款未分组游戏入组", added_count));
    }
    if moved_count > 0 {
        bits.push(format!("{} 款换组", moved_count));
    }
    let mut head = format!("已写入 Steam：{}", bits.join("、"));
    if !created_groups.is_empty() {
        head.push_str(&format!("（新建分组：{}）", created_groups.join("、")));
    }
    parts.push(head);
    if write.changed {
        parts.push("原分组已备份，可在「记录与备份」页撤销这次采用".to_string());
    } else {
        parts.push("分组内容本来一致，无需改动".to_string());
    }
    let message = parts.join("；");

    let mut groups_touched: Vec<String> = Vec::new();
    for op in &ops {
        if !groups_touched.contains(&op.to_group) {
            groups_touched.push(op.to_group.clone());
        }
    }

    let entry = ApplyEntry {
        id: apply_id.clone(),
        at: now_iso(),
        kind: "suggestions".to_string(),
        summary: message.clone(),
        added: added_count as i64,
        moved: moved_count as i64,
        kept: 0,
        groups_touched,
        created_groups: created_groups.clone(),
        backup_id: backup_id.clone(),
        changes,
        undone: None,
        undone_apply_id: None,
        reverted: None,
        skipped: None,
        restored_from: None,
    };
    let mut store = load_store(&opts.data_dir)?;
    let mut applies = vec![entry];
    applies.extend(store.applies.drain(..));
    store.applies = applies.into_iter().take(30).collect();
    save_store(&opts.data_dir, &store)?;

    let summary = ApplySummary {
        applied_games: ops.len(),
        added: added_count,
        moved: moved_count,
        kept: 0,
        created_groups,
        backup_id,
        apply_id: apply_id.clone(),
    };

    Ok(ApplyResult {
        message,
        apply_id,
        summary,
        write,
    })
}

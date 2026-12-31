//! Steam 云端存储分组文件的读取、原子写入、回读校验与失败回滚。
//! 对应 Node 版 server/steam-write.js。

use std::collections::HashSet;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::backups::{
    create_backup, get_backup, rollback_files_from_backup, BackupMeta, MAIN_FILE,
};
use crate::collection::{
    extract_editable_collections, namespace_version_from_record, parse_namespace_pairs,
    plan_namespace_write, stringish, verify_namespace_write, CollectionSummary, DesiredCollection,
    PlanStats,
};
use crate::error::SgError;
use crate::paths::{normalize_name, StoragePaths};

const MODIFIED_LABEL: &str = "修改队列（modified）";
const NAMESPACES_LABEL: &str = "版本记录（namespaces）";

#[derive(Debug, Clone)]
pub struct CloudState {
    pub paths: StoragePaths,
    pub pairs: Vec<Value>,
    pub modified: Vec<String>,
    pub namespaces: Vec<Value>,
    pub namespace_version: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedCollection {
    pub id: String,
    pub name: String,
    pub appids: Vec<i64>,
}

fn read_json_array_file(file: &Path, label: &str) -> Result<Vec<Value>, SgError> {
    if !file.exists() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(file).map_err(|e| {
        SgError::new(
            "NO_CLOUDSTORAGE",
            format!("读取 Steam {} 失败：{}", label, e),
        )
    })?;
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let data: Value = serde_json::from_str(&text).map_err(|e| {
        SgError::bad_storage(format!(
            "Steam {} 不是合法 JSON（{}），为避免损坏已取消写入。",
            label, e
        ))
    })?;
    match data {
        Value::Array(arr) => Ok(arr),
        _ => Err(SgError::bad_storage(format!(
            "Steam {} 顶层不是数组，为避免损坏已取消写入。",
            label
        ))),
    }
}

/// 读当前文件并解析（不要求 Steam 退出；只读）。
pub fn read_cloud_storage_state(paths: &StoragePaths) -> Result<CloudState, SgError> {
    let text = fs::read_to_string(&paths.main_path).map_err(|e| {
        SgError::new(
            "NO_CLOUDSTORAGE",
            format!("读取 Steam 分组文件失败：{}", e),
        )
    })?;
    let pairs = parse_namespace_pairs(&text)?;
    let modified_raw = read_json_array_file(&paths.modified_path, MODIFIED_LABEL)?;
    let modified: Vec<String> = modified_raw.iter().map(stringish).collect();
    let namespaces = read_json_array_file(&paths.namespaces_path, NAMESPACES_LABEL)?;
    let namespace_version = namespace_version_from_record(&namespaces);
    Ok(CloudState {
        paths: paths.clone(),
        pairs,
        modified,
        namespaces,
        namespace_version,
    })
}

/// 当前「受管」静态收藏集（排除忽略名单里的分组名，如 收藏夹/已隐藏）。
pub fn read_managed_collections(
    paths: &StoragePaths,
    preserve_names: &[String],
) -> Result<(CloudState, Vec<ManagedCollection>), SgError> {
    let state = read_cloud_storage_state(paths)?;
    let preserve: HashSet<String> = preserve_names
        .iter()
        .map(|n| normalize_name(n))
        .filter(|n| !n.is_empty())
        .collect();
    let managed = extract_editable_collections(&state.pairs)
        .into_iter()
        .filter(|c| !preserve.contains(&normalize_name(&c.name)))
        .map(|c| ManagedCollection {
            id: c.id,
            name: c.name,
            appids: c.appids,
        })
        .collect();
    Ok((state, managed))
}

/// 检测 Steam 是否正在运行（Windows 用 tasklist，其它平台用 pgrep）。
pub fn is_steam_running() -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq steam.exe", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        return match out {
            Ok(o) => String::from_utf8_lossy(&o.stdout)
                .to_ascii_lowercase()
                .contains("steam.exe"),
            Err(_) => false,
        };
    }
    #[cfg(not(target_os = "windows"))]
    {
        let name = if cfg!(target_os = "macos") {
            "Steam"
        } else {
            "steam"
        };
        std::process::Command::new("pgrep")
            .args(["-x", name])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
}

fn write_file_atomic(file: &Path, text: &str) -> std::io::Result<()> {
    let dir = file.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let base = file
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let tmp = dir.join(format!(
        ".{}.sg-rs-{}-{}.tmp",
        base,
        std::process::id(),
        millis
    ));
    let res = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        let _ = f.sync_all();
        drop(f);
        fs::rename(&tmp, file)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

fn write_failed(e: impl std::fmt::Display) -> SgError {
    SgError::new("WRITE_FAILED", format!("写入 Steam 分组失败：{}", e))
}

fn verify_failed(msg: impl Into<String>) -> SgError {
    SgError::new("VERIFY_FAILED", format!("写入后校验失败：{}", msg.into()))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupRef {
    pub id: String,
    pub dir: PathBuf,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteResult {
    pub ok: bool,
    pub changed: bool,
    pub backup: Option<BackupRef>,
    pub collections: Vec<CollectionSummary>,
    pub stats: PlanStats,
    pub changed_keys: Vec<String>,
}

pub struct WriteOptions {
    pub paths: StoragePaths,
    pub desired: Vec<DesiredCollection>,
    pub preserve_names: Vec<String>,
    pub reason: String,
    pub backup_root: PathBuf,
    pub require_closed: bool,
    pub now_seconds: Option<i64>,
}

/// 把「受管静态收藏集」整体替换成 desired，并同步维护 modified / namespaces 侧车。
/// 写入前备份；写入后回读校验；任一步失败立即用备份回滚。
pub fn write_steam_collections(opts: &WriteOptions) -> Result<WriteResult, SgError> {
    if opts.require_closed
        && std::env::var("SG_ALLOW_STEAM_RUNNING").ok().as_deref() != Some("1")
        && is_steam_running()
    {
        return Err(SgError::new(
            "STEAM_RUNNING",
            "Steam 正在运行。请先从系统托盘完全退出 Steam，再写入分组。",
        ));
    }

    let state = read_cloud_storage_state(&opts.paths)?;
    let now = opts
        .now_seconds
        .unwrap_or_else(|| crate::util::now_unix_millis().0);
    let plan = plan_namespace_write(
        &state.pairs,
        &opts.desired,
        &opts.preserve_names,
        &state.modified,
        state.namespace_version,
        now,
        None,
    )?;

    if !plan.changed {
        let editable_now: Vec<CollectionSummary> = extract_editable_collections(&state.pairs)
            .into_iter()
            .map(|c| CollectionSummary {
                id: c.id,
                name: c.name,
                appids: c.appids,
            })
            .collect();
        return Ok(WriteResult {
            ok: true,
            changed: false,
            backup: None,
            collections: editable_now,
            stats: PlanStats {
                created: Vec::new(),
                updated: Vec::new(),
                deleted: Vec::new(),
                unchanged: plan.stats.unchanged,
            },
            changed_keys: Vec::new(),
        });
    }

    let summary = serde_json::json!({
        "created": plan.stats.created.len(),
        "updated": plan.stats.updated.len(),
        "deleted": plan.stats.deleted.len(),
        "unchanged": plan.stats.unchanged.len(),
        "groups": opts.desired.len(),
    });
    let backup = create_backup(
        &opts.backup_root,
        &opts.paths.account_id,
        &opts.reason,
        &summary,
        &opts.paths,
    )?;

    let ns_version = plan
        .namespace_version
        .clone()
        .unwrap_or_else(|| state.namespace_version.to_string());

    let apply_write = || -> Result<(), SgError> {
        let main_text = serde_json::to_string(&plan.pairs).map_err(write_failed)?;
        write_file_atomic(&opts.paths.main_path, &main_text).map_err(write_failed)?;
        let modified_text = serde_json::to_string(&plan.modified).map_err(write_failed)?;
        write_file_atomic(&opts.paths.modified_path, &modified_text).map_err(write_failed)?;
        let ns = crate::collection::with_namespace_version(&state.namespaces, &ns_version);
        let ns_text = serde_json::to_string(&ns).map_err(write_failed)?;
        write_file_atomic(&opts.paths.namespaces_path, &ns_text).map_err(write_failed)?;

        // 回读校验：主文件里的目标分组与墓碑、待上传队列、版本水位
        let re_main = fs::read_to_string(&opts.paths.main_path)
            .map_err(|e| verify_failed(format!("读取主文件失败：{}", e)))?;
        let re_pairs = parse_namespace_pairs(&re_main)?;
        let deleted: Vec<(String, String)> = plan
            .deleted_keys
            .iter()
            .enumerate()
            .map(|(i, k)| {
                (
                    k.clone(),
                    plan.stats.deleted.get(i).cloned().unwrap_or_default(),
                )
            })
            .collect();
        verify_namespace_write(&re_pairs, &opts.desired, &deleted)
            .map_err(|e| verify_failed(e))?;

        let re_mod_text = fs::read_to_string(&opts.paths.modified_path)
            .map_err(|e| verify_failed(format!("读取修改队列失败：{}", e)))?;
        let re_mod: Value = serde_json::from_str(&re_mod_text)
            .map_err(|e| verify_failed(format!("修改队列不是合法 JSON：{}", e)))?;
        let mod_set: HashSet<String> = re_mod
            .as_array()
            .map(|arr| arr.iter().map(stringish).collect())
            .unwrap_or_default();
        for key in &plan.changed_keys {
            if !mod_set.contains(key) {
                return Err(verify_failed(format!("修改队列缺少 {}", key)));
            }
        }

        let re_ns_text = fs::read_to_string(&opts.paths.namespaces_path)
            .map_err(|e| verify_failed(format!("读取版本记录失败：{}", e)))?;
        let re_ns_val: Value = serde_json::from_str(&re_ns_text)
            .map_err(|e| verify_failed(format!("版本记录不是合法 JSON：{}", e)))?;
        let re_ns_arr = re_ns_val
            .as_array()
            .ok_or_else(|| verify_failed("版本记录不是数组"))?;
        let re_ns = namespace_version_from_record(re_ns_arr);
        let expected: i64 = ns_version.parse().unwrap_or(-1);
        if re_ns != expected {
            return Err(verify_failed("版本记录不一致"));
        }
        Ok(())
    };

    if let Err(e) = apply_write() {
        rollback_files_from_backup(&backup.dir, &opts.paths);
        return Err(if e.code.is_empty() {
            write_failed(e.message)
        } else {
            e
        });
    }

    Ok(WriteResult {
        ok: true,
        changed: true,
        backup: Some(BackupRef {
            id: backup.id.clone(),
            dir: backup.dir.clone(),
            created_at: backup.meta.created_at.clone(),
        }),
        collections: plan.collections.clone(),
        stats: plan.stats.clone(),
        changed_keys: plan.changed_keys.clone(),
    })
}

pub struct RestoreOptions {
    pub backup_id: String,
    pub paths: StoragePaths,
    pub preserve_names: Vec<String>,
    pub backup_root: PathBuf,
    pub require_closed: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreResult {
    pub write: WriteResult,
    pub restored_from: String,
    pub backup_meta: Option<BackupMeta>,
}

/// 从备份恢复：不是直接覆盖文件，而是把备份里的收藏集作为目标状态走同一套写入流程，
/// 这样版本号、modified 队列都会正确更新，Steam 同步时不会用云端旧数据把它盖回去。
pub fn restore_steam_backup(opts: &RestoreOptions) -> Result<RestoreResult, SgError> {
    let backup = get_backup(&opts.backup_id, &opts.backup_root)
        .ok_or_else(|| SgError::new("BAD_BACKUP", "找不到这份备份（可能已被清理）。"))?;
    let backup_main = backup.dir.join(MAIN_FILE);
    let text = fs::read_to_string(&backup_main)
        .map_err(|e| SgError::new("BAD_BACKUP", format!("备份文件已损坏：{}", e)))?;
    let pairs = parse_namespace_pairs(&text)
        .map_err(|e| SgError::new("BAD_BACKUP", format!("备份文件已损坏：{}", e.message)))?;

    let preserve: HashSet<String> = opts
        .preserve_names
        .iter()
        .map(|n| normalize_name(n))
        .filter(|n| !n.is_empty())
        .collect();
    let editable = extract_editable_collections(&pairs);
    if editable.is_empty() {
        return Err(SgError::new("BAD_BACKUP", "备份里没有可恢复的自定义分组。"));
    }
    let desired: Vec<DesiredCollection> = editable
        .into_iter()
        .filter(|c| !preserve.contains(&normalize_name(&c.name)))
        .map(|c| DesiredCollection {
            id: Some(c.id),
            name: c.name,
            appids: c.appids,
        })
        .collect();

    let write = write_steam_collections(&WriteOptions {
        paths: opts.paths.clone(),
        desired,
        preserve_names: opts.preserve_names.clone(),
        reason: format!("恢复备份 {}", backup.id),
        backup_root: opts.backup_root.clone(),
        require_closed: opts.require_closed,
        now_seconds: None,
    })?;

    Ok(RestoreResult {
        write,
        restored_from: backup.id,
        backup_meta: Some(backup.meta),
    })
}

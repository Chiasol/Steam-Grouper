//! 写入 Steam 分组前的本地备份与列表（data/backups/steam-<时间>/）。
//! 对应 Node 版 server/backups.js。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::SgError;
use crate::paths::StoragePaths;
use crate::util::{iso_now, stamp_utc};

pub const BACKUP_PREFIX: &str = "steam-";
pub const KEEP_BACKUPS: usize = 12;

pub const MAIN_FILE: &str = "cloud-storage-namespace-1.json";
pub const MODIFIED_FILE: &str = "cloud-storage-namespace-1.modified.json";
pub const NAMESPACES_FILE: &str = "cloud-storage-namespaces.json";

pub fn backup_root_of(data_dir: &Path) -> PathBuf {
    data_dir.join("backups")
}

fn stamp() -> String {
    stamp_utc()
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// 备份目录名白名单：只接受 steam-YYYYMMDD-HHMMSS-mmm[-N]。
pub fn safe_backup_id(id: &str) -> Option<String> {
    let s = id.trim();
    let rest = s.strip_prefix(BACKUP_PREFIX)?;
    let parts: Vec<&str> = rest.split('-').collect();
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    if parts[0].len() != 8 || !all_digits(parts[0]) {
        return None;
    }
    if parts[1].len() != 6 || !all_digits(parts[1]) {
        return None;
    }
    if parts[2].len() != 3 || !all_digits(parts[2]) {
        return None;
    }
    if parts.len() == 4 && !all_digits(parts[3]) {
        return None;
    }
    Some(s.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupExists {
    pub main: bool,
    pub modified: bool,
    pub namespaces: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupMeta {
    pub id: String,
    pub created_at: String,
    pub account_id: String,
    pub reason: String,
    pub summary: Value,
    pub files: Value,
    pub exists: BackupExists,
}

#[derive(Debug, Clone)]
pub struct Backup {
    pub id: String,
    pub dir: PathBuf,
    pub meta: BackupMeta,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupInfo {
    pub id: String,
    pub created_at: String,
    pub reason: String,
    pub account_id: String,
    pub summary: Value,
}

fn backup_root_default() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("data")
        .join("backups")
}

#[allow(dead_code)]
pub fn default_backup_root() -> PathBuf {
    backup_root_default()
}

fn read_meta(dir: &Path, id: &str) -> BackupMeta {
    let fallback = || BackupMeta {
        id: id.to_string(),
        created_at: String::new(),
        account_id: String::new(),
        reason: String::new(),
        summary: Value::Null,
        files: Value::Null,
        exists: BackupExists {
            main: dir.join(MAIN_FILE).exists(),
            modified: dir.join(MODIFIED_FILE).exists(),
            namespaces: dir.join(NAMESPACES_FILE).exists(),
        },
    };
    match fs::read_to_string(dir.join("meta.json")) {
        Ok(text) => serde_json::from_str::<BackupMeta>(&text).unwrap_or_else(|_| fallback()),
        Err(_) => fallback(),
    }
}

fn prune_backups(root: &Path) {
    let Ok(rd) = fs::read_dir(root) else {
        return;
    };
    let mut dirs: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with(BACKUP_PREFIX))
        .collect();
    dirs.sort();
    while dirs.len() > KEEP_BACKUPS {
        let oldest = dirs.remove(0);
        let _ = fs::remove_dir_all(root.join(oldest));
    }
}

/// 把三个云端存储文件（存在的）复制到备份目录并写 meta.json。
/// 备份失败直接返回错误（调用方应在写入前中止）。
pub fn create_backup(
    backup_root: &Path,
    account_id: &str,
    reason: &str,
    summary: &Value,
    paths: &StoragePaths,
) -> Result<Backup, SgError> {
    fs::create_dir_all(backup_root).map_err(|e| {
        SgError::new(
            "BACKUP_FAILED",
            format!("创建备份目录失败：{e}"),
        )
    })?;

    let base = format!("{}{}", BACKUP_PREFIX, stamp());
    let mut id = base.clone();
    let mut n = 1;
    while backup_root.join(&id).exists() {
        id = format!("{}-{}", base, n);
        n += 1;
    }
    let dir = backup_root.join(&id);
    fs::create_dir_all(&dir)
        .map_err(|e| SgError::new("BACKUP_FAILED", format!("创建备份目录失败：{e}")))?;

    let files: [(&str, &str, &Path); 3] = [
        ("main", MAIN_FILE, &paths.main_path),
        ("modified", MODIFIED_FILE, &paths.modified_path),
        ("namespaces", NAMESPACES_FILE, &paths.namespaces_path),
    ];
    let mut exists = BackupExists {
        main: false,
        modified: false,
        namespaces: false,
    };

    for (key, filename, src) in files {
        let mut ok = false;
        if !src.as_os_str().is_empty() && src.exists() {
            if let Err(e) = fs::copy(src, dir.join(filename)) {
                let _ = fs::remove_dir_all(&dir);
                return Err(SgError::new(
                    "BACKUP_FAILED",
                    format!("备份 Steam 分组文件失败（{}）：{}", filename, e),
                ));
            }
            ok = true;
        }
        match key {
            "main" => exists.main = ok,
            "modified" => exists.modified = ok,
            "namespaces" => exists.namespaces = ok,
            _ => {}
        }
    }
    if !exists.main {
        let _ = fs::remove_dir_all(&dir);
        return Err(SgError::new(
            "BACKUP_FAILED",
            "找不到要备份的 Steam 分组文件，已取消写入",
        ));
    }

    let meta = BackupMeta {
        id: id.clone(),
        created_at: iso_now(),
        account_id: account_id.to_string(),
        reason: reason.chars().take(200).collect(),
        summary: summary.clone(),
        files: serde_json::json!({
            "main": MAIN_FILE,
            "modified": MODIFIED_FILE,
            "namespaces": NAMESPACES_FILE,
        }),
        exists,
    };
    let meta_text = serde_json::to_string_pretty(&meta)
        .map_err(|e| SgError::new("BACKUP_FAILED", format!("写入备份信息失败：{e}")))?;
    fs::write(dir.join("meta.json"), meta_text)
        .map_err(|e| SgError::new("BACKUP_FAILED", format!("写入备份信息失败：{e}")))?;

    prune_backups(backup_root);
    Ok(Backup { id, dir, meta })
}

/// 列出写入备份（按 id 倒序，最新在前）。
pub fn list_backups(backup_root: &Path) -> Vec<BackupInfo> {
    let Ok(rd) = fs::read_dir(backup_root) else {
        return Vec::new();
    };
    let mut out: Vec<BackupInfo> = Vec::new();
    for ent in rd.filter_map(|e| e.ok()) {
        if !ent.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let name = ent.file_name().to_string_lossy().to_string();
        if !name.starts_with(BACKUP_PREFIX) {
            continue;
        }
        let Some(id) = safe_backup_id(&name) else {
            continue;
        };
        let dir = backup_root.join(&id);
        if !dir.join(MAIN_FILE).exists() {
            continue;
        }
        let meta = read_meta(&dir, &id);
        out.push(BackupInfo {
            id,
            created_at: meta.created_at,
            reason: meta.reason,
            account_id: meta.account_id,
            summary: meta.summary,
        });
    }
    out.sort_by(|a, b| b.id.cmp(&a.id));
    out
}

/// 读取备份信息（id 仅允许安全字符），找不到返回 None。
pub fn get_backup(id: &str, backup_root: &Path) -> Option<Backup> {
    let safe = safe_backup_id(id)?;
    let dir = backup_root.join(&safe);
    if !dir.exists() {
        return None;
    }
    let meta = read_meta(&dir, &safe);
    Some(Backup {
        id: safe,
        dir,
        meta,
    })
}

/// 把备份文件复制回原位置（用于写入/校验失败时立即回滚）。错误忽略，与 Node 版一致。
pub fn rollback_files_from_backup(backup_dir: &Path, paths: &StoragePaths) {
    let files: [(&str, &Path); 3] = [
        (MAIN_FILE, &paths.main_path),
        (MODIFIED_FILE, &paths.modified_path),
        (NAMESPACES_FILE, &paths.namespaces_path),
    ];
    for (filename, dest) in files {
        if dest.as_os_str().is_empty() {
            continue;
        }
        let src = backup_dir.join(filename);
        if src.exists() {
            let _ = fs::copy(&src, dest);
        } else if dest.exists() {
            let _ = fs::remove_file(dest);
        }
    }
}

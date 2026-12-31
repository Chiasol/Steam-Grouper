//! 垂直切片的本地记录（data/rust-slice.json）：只保存写入 / 撤销 / 恢复记录，与 Node 版 db.json 分开。

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::SgError;
use crate::util::random_bytes;

/// 生成 n 字节随机外观数据的十六进制表示（2n 个字符）。
pub fn random_hex(n_bytes: usize) -> String {
    random_bytes(n_bytes)
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect()
}

/// 一次采用的逐条改动（撤销时按此把游戏移回写入前的分组）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub appid: i64,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub to_group: String,
    #[serde(default)]
    pub from_groups: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoMark {
    pub at: String,
    pub undo_id: String,
    #[serde(default)]
    pub reverted: Vec<i64>,
    #[serde(default)]
    pub skipped: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ApplyEntry {
    pub id: String,
    pub at: String,
    /// suggestions（采用写入）| undo（单次撤销）| restore（整体恢复备份）
    pub kind: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub added: i64,
    #[serde(default)]
    pub moved: i64,
    #[serde(default)]
    pub kept: i64,
    #[serde(default)]
    pub groups_touched: Vec<String>,
    #[serde(default)]
    pub created_groups: Vec<String>,
    #[serde(default)]
    pub backup_id: String,
    #[serde(default)]
    pub changes: Vec<Change>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undone: Option<UndoMark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undone_apply_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverted: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_from: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SliceStore {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub applies: Vec<ApplyEntry>,
}

fn default_version() -> u32 {
    1
}

impl Default for SliceStore {
    fn default() -> Self {
        Self {
            version: 1,
            applies: Vec::new(),
        }
    }
}

pub fn store_path(data_dir: &Path) -> PathBuf {
    data_dir.join("rust-slice.json")
}

pub fn load_store(data_dir: &Path) -> Result<SliceStore, SgError> {
    let path = store_path(data_dir);
    if !path.exists() {
        return Ok(SliceStore::default());
    }
    let text = fs::read_to_string(&path)
        .map_err(|e| SgError::new("BAD_STORE", format!("读取本地记录失败：{}", e)))?;
    if text.trim().is_empty() {
        return Ok(SliceStore::default());
    }
    serde_json::from_str(&text)
        .map_err(|e| SgError::new("BAD_STORE", format!("本地记录文件损坏（rust-slice.json）：{}", e)))
}

pub fn save_store(data_dir: &Path, store: &SliceStore) -> Result<(), SgError> {
    fs::create_dir_all(data_dir)
        .map_err(|e| SgError::new("BAD_STORE", format!("创建数据目录失败：{}", e)))?;
    let path = store_path(data_dir);
    let text = serde_json::to_string_pretty(store)
        .map_err(|e| SgError::new("BAD_STORE", format!("序列化本地记录失败：{}", e)))?;
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let tmp = data_dir.join(format!(
        ".rust-slice.{}.{}.tmp",
        std::process::id(),
        millis
    ));
    let res = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        let _ = f.sync_all();
        drop(f);
        fs::rename(&tmp, &path)?;
        Ok(())
    })();
    if let Err(e) = res {
        let _ = fs::remove_file(&tmp);
        return Err(SgError::new("BAD_STORE", format!("保存本地记录失败：{}", e)));
    }
    Ok(())
}

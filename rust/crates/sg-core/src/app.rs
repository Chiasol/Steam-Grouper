//! 运行时路径约定：数据目录（config.json / db.json / backups）与前端静态目录。

use std::path::PathBuf;

/// 程序所在目录（便携版默认数据目录就在可执行文件旁边）。
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

/// 数据目录：SG_DATA_DIR → 可执行文件旁的 data/ → 当前目录的 data/。
pub fn data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("SG_DATA_DIR") {
        let t = v.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    let beside = exe_dir().join("data");
    if beside.exists() {
        return beside;
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("data")
}

/// 前端静态目录：SG_PUBLIC_DIR → 可执行文件旁 public/ → 当前目录 public/。
pub fn public_dir() -> PathBuf {
    if let Ok(v) = std::env::var("SG_PUBLIC_DIR") {
        let t = v.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    let beside = exe_dir().join("public");
    if beside.is_dir() {
        return beside;
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("public")
}

/// 备份根目录（默认 <数据目录>/backups）。
pub fn backup_root() -> PathBuf {
    if let Ok(v) = std::env::var("SG_BACKUP_DIR") {
        let t = v.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    data_dir().join("backups")
}

/// 命令行或测试可临时指定数据目录（写 SG_DATA_DIR）。
pub fn set_data_dir(dir: impl Into<PathBuf>) {
    std::env::set_var("SG_DATA_DIR", dir.into());
}

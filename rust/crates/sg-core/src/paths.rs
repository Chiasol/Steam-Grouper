use std::fs;
use std::path::{Path, PathBuf};

use crate::backups::{MAIN_FILE, MODIFIED_FILE, NAMESPACES_FILE};
use crate::error::SgError;

pub const STEAMID64_BASE: i64 = 76561197960265728;

/// 名称规整：合并连续空白并去掉首尾空白（与 Node 版 normalizeName 一致）。
pub fn normalize_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// SteamID64 → 32 位账户 ID（userdata 目录名）。
pub fn steam_id64_to_account_id(steam_id64: &str) -> String {
    let s = steam_id64.trim();
    if s.len() != 17 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return String::new();
    }
    match s.parse::<i64>() {
        Ok(n) => {
            let v = n - STEAMID64_BASE;
            if v <= 0 || v > 4_294_967_295 {
                String::new()
            } else {
                v.to_string()
            }
        }
        Err(_) => String::new(),
    }
}

pub fn looks_like_steam_dir(p: &Path) -> bool {
    if p.as_os_str().is_empty() {
        return false;
    }
    p.join("steam.exe").exists()
        || p.join("steamapps").exists()
        || p.join("config").join("loginusers.vdf").exists()
}

#[cfg(target_os = "windows")]
fn registry_steam_path() -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let out = std::process::Command::new("reg")
        .args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if let Some(pos) = line.find("REG_SZ") {
            let raw = line[pos + "REG_SZ".len()..].trim();
            if !raw.is_empty() {
                return Some(PathBuf::from(raw.replace('/', "\\")));
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn find_steam_dirs() -> Vec<PathBuf> {
    let rels = [
        r"ProgramFiles\Steam",
        r"Program Files\Steam",
        r"Program Files (x86)\Steam",
        r"Steam",
        r"SteamLibrary",
        r"Games\Steam",
    ];
    let mut found = Vec::new();
    for letter in b'C'..=b'Z' {
        let root = format!("{}:\\", letter as char);
        if !Path::new(&root).exists() {
            continue;
        }
        for rel in rels {
            let p = Path::new(&root).join(rel);
            if looks_like_steam_dir(&p) {
                found.push(p);
            }
        }
        if !found.is_empty() {
            break;
        }
    }
    if found.is_empty() {
        if let Ok(lad) = std::env::var("LOCALAPPDATA") {
            let p = Path::new(&lad).join("Steam");
            if looks_like_steam_dir(&p) {
                found.push(p);
            }
        }
    }
    found
}

/// 定位 Steam 安装目录（与 Node 版顺序一致：环境变量 → 注册表 → 常见目录）。
pub fn get_steam_path() -> Option<PathBuf> {
    if let Ok(env_p) = std::env::var("SG_STEAM_PATH") {
        let p = PathBuf::from(env_p);
        if p.exists() {
            return Some(p);
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(p) = registry_steam_path() {
            if p.exists() {
                return Some(p);
            }
        }
        if let Some(p) = find_steam_dirs().into_iter().next() {
            return Some(p);
        }
        None
    }

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").ok()?;
        let p = PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("Steam");
        if p.exists() {
            return Some(p);
        }
        None
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let home = std::env::var("HOME").ok()?;
        let home = PathBuf::from(home);
        for p in [
            home.join(".steam").join("steam"),
            home.join(".local").join("share").join("Steam"),
        ] {
            if p.exists() {
                return Some(p);
            }
        }
        None
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoragePaths {
    pub steam_path: PathBuf,
    pub account_id: String,
    pub dir: PathBuf,
    pub main_path: PathBuf,
    pub modified_path: PathBuf,
    pub namespaces_path: PathBuf,
}

/// 解析账户 ID：显式 account-id 优先，否则由 SteamID64 推导。
pub fn resolve_account_id(
    steam_id64: Option<&str>,
    account_id: Option<&str>,
) -> Result<String, SgError> {
    if let Some(a) = account_id.map(str::trim).filter(|s| !s.is_empty()) {
        if !a.bytes().all(|b| b.is_ascii_digit()) {
            return Err(SgError::new("BAD_ACCOUNT", "Steam 账户 ID 格式不正确"));
        }
        return Ok(a.to_string());
    }
    let derived = steam_id64
        .map(steam_id64_to_account_id)
        .unwrap_or_default();
    if derived.is_empty() {
        return Err(SgError::new(
            "BAD_STEAMID",
            "SteamID64 格式不正确，无法定位本地分组文件",
        ));
    }
    Ok(derived)
}

/// 定位某个账户的 cloudstorage 文件路径。
pub fn cloud_storage_paths(
    steam_path: Option<&Path>,
    steam_id64: Option<&str>,
    account_id: Option<&str>,
) -> Result<StoragePaths, SgError> {
    let sp = steam_path
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .or_else(get_steam_path)
        .ok_or_else(|| {
            SgError::new(
                "NO_CLOUDSTORAGE",
                "没有找到 Steam 安装目录，无法读取/写入本地分组文件。",
            )
        })?;
    let acct = resolve_account_id(steam_id64, account_id)?;
    let dir = sp
        .join("userdata")
        .join(&acct)
        .join("config")
        .join("cloudstorage");
    let main_path = dir.join(MAIN_FILE);
    if !main_path.exists() {
        return Err(SgError::new(
            "NO_CLOUDSTORAGE",
            format!(
                "没有找到新版 Steam 的分组存储文件（Steam\\userdata\\{}\\config\\cloudstorage\\{}）。自动写入需要新版 Steam 客户端并登录一次该账户；旧版 htmlcache 只支持只读建议。",
                acct, MAIN_FILE
            ),
        ));
    }
    Ok(StoragePaths {
        steam_path: sp,
        account_id: acct,
        main_path,
        modified_path: dir.join(MODIFIED_FILE),
        namespaces_path: dir.join(NAMESPACES_FILE),
        dir,
    })
}

/// 判断路径存在（供外部做状态展示）。
pub fn exists(p: &Path) -> bool {
    fs::metadata(p).is_ok()
}

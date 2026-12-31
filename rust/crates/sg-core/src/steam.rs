//! Steam 数据读取（对应 Node 版 steam.js 的新版客户端部分）：
//! 云存储收藏集、已拥有游戏（Web API）、本地登录账户探测。

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::collection::{extract_editable_collections, parse_namespace_pairs};
use crate::error::SgError;
use crate::net::{fetch_with_retry, get_proxy_info, RetryOpts};
use crate::paths::{get_steam_path, steam_id64_to_account_id};
use crate::planner::{cmp_name, OwnedGame};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SteamCollection {
    pub id: String,
    pub name: String,
    pub appids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SteamCollections {
    /// cloudstorage
    pub source: String,
    pub db_path: String,
    pub chosen_uid: String,
    pub account_id: String,
    pub collections: Vec<SteamCollection>,
}

#[derive(Debug, Clone)]
pub struct CloudCollections {
    pub dir: String,
    pub collections: Vec<SteamCollection>,
}

/// 读取某账户 cloudstorage 目录下的全部分组文件（跳过收藏夹、已隐藏、旧标签、动态分组与空分组）。
pub fn read_cloud_storage_collections(steam_path: &Path, account_id: &str) -> Option<CloudCollections> {
    if steam_path.as_os_str().is_empty() || account_id.is_empty() {
        return None;
    }
    let dir = steam_path
        .join("userdata")
        .join(account_id)
        .join("config")
        .join("cloudstorage");
    let names = fs::read_dir(&dir).ok()?;
    let mut files: Vec<(u64, String)> = Vec::new();
    for entry in names.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let lower = name.to_lowercase();
        if let Some(rest) = lower.strip_prefix("cloud-storage-namespace-") {
            if let Some(num) = rest.strip_suffix(".json") {
                if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
                    files.push((num.parse::<u64>().unwrap_or(0), name));
                }
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    if files.is_empty() {
        return None;
    }
    let mut by_id: Vec<SteamCollection> = Vec::new();
    let mut seen = 0usize;
    for (_, f) in &files {
        let Ok(text) = fs::read_to_string(dir.join(f)) else {
            continue;
        };
        let Ok(pairs) = parse_namespace_pairs(&text) else {
            continue;
        };
        // 与 Node 版一致：按顺序应用 is_deleted 墓碑
        let mut map: HashMap<String, Value> = HashMap::new();
        for pair in &pairs {
            let Some(arr) = pair.as_array() else { continue };
            if arr.len() < 2 {
                continue;
            }
            let Some(k) = arr.first().and_then(|v| v.as_str()) else {
                continue;
            };
            let meta = &arr[1];
            if !meta.is_object() {
                continue;
            }
            let deleted = meta.get("is_deleted").map(|v| v.as_bool().unwrap_or(false)).unwrap_or(false);
            if deleted {
                map.remove(k);
                continue;
            }
            map.insert(k.to_string(), meta.clone());
        }
        if !map.is_empty() {
            seen += map.len();
        }
        // 只取 user-collections.* 且非 favorite/hidden/from-tag- 的静态收藏集
        let mut pairs2: Vec<Value> = Vec::new();
        for (k, meta) in &map {
            if !k.starts_with("user-collections.") {
                continue;
            }
            let cid = &k["user-collections.".len()..];
            if matches!(cid, "favorite" | "hidden") || cid.starts_with("from-tag-") {
                continue;
            }
            let Some(text) = meta.get("value").and_then(|v| v.as_str()) else {
                continue;
            };
            let Ok(parsed) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            if parsed.get("added").map(|v| v.is_array()).unwrap_or(false) {
                pairs2.push(Value::Array(vec![Value::String(k.clone()), meta.clone()]));
            }
        }
        for c in extract_editable_collections(&pairs2) {
            if c.appids.is_empty() {
                continue;
            }
            let item = SteamCollection {
                id: c.id.clone(),
                name: c.name.clone(),
                appids: c.appids.clone(),
            };
            if let Some(pos) = by_id.iter().position(|x| x.id == item.id) {
                by_id[pos] = item;
            } else {
                by_id.push(item);
            }
        }
    }
    if seen == 0 {
        return None;
    }
    Some(CloudCollections {
        dir: dir.to_string_lossy().to_string(),
        collections: by_id,
    })
}

/// 读取当前 Steam 账户的自定义分组（新版云存储文件；旧版 htmlcache LevelDB 不再支持）。
pub async fn read_steam_collections(steam_id64: &str) -> Result<SteamCollections, SgError> {
    let steam_path = get_steam_path();
    let wanted = steam_id64_to_account_id(steam_id64);
    if let (Some(sp), false) = (steam_path.as_ref(), wanted.is_empty()) {
        if let Some(cloud) = read_cloud_storage_collections(sp, &wanted) {
            return Ok(SteamCollections {
                source: "cloudstorage".into(),
                db_path: cloud.dir.clone(),
                chosen_uid: wanted.clone(),
                account_id: wanted,
                collections: cloud.collections,
            });
        }
    }
    Err(SgError::new(
        "NO_CLOUDSTORAGE",
        "没有找到新版 Steam 的分组存储文件（Steam\\userdata\\<账户>\\config\\cloudstorage\\cloud-storage-namespace-1.json）。请确认这台电脑装过新版 Steam 客户端并登录过一次该账户。",
    ))
}

/// 从 Steam 安装目录的 config/loginusers.vdf 里找最近登录的 SteamID64。
pub fn detect_steam_id_from_login_users(file: &Path) -> String {
    let Ok(txt) = fs::read_to_string(file) else {
        return String::new();
    };
    // 简化解析：找 "7656119..." { ... } 块，优先含 "MostRecent" "1" 的块
    let bytes = txt.as_bytes();
    let mut fallback = String::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            // 读取引号内容
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] != b'"' {
                j += 1;
            }
            let token = &txt[i + 1..j.min(txt.len())];
            if token.len() == 17 && token.bytes().all(|b| b.is_ascii_digit()) {
                // 找配对的 { ... }
                let mut k = j + 1;
                while k < bytes.len() && (bytes[k] as char).is_whitespace() {
                    k += 1;
                }
                if k < bytes.len() && bytes[k] == b'{' {
                    let start = k;
                    let mut depth = 0i32;
                    let mut end = k;
                    while end < bytes.len() {
                        if bytes[end] == b'{' {
                            depth += 1;
                        } else if bytes[end] == b'}' {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        end += 1;
                    }
                    let block = &txt[start..end.min(txt.len())];
                    if fallback.is_empty() {
                        fallback = token.to_string();
                    }
                    if block.contains("\"MostRecent\"") {
                        let compact: String = block.chars().filter(|c| !c.is_whitespace()).collect();
                        if compact.contains("\"MostRecent\"\"1\"") {
                            return token.to_string();
                        }
                    }
                }
            }
            i = j + 1;
        } else {
            i += 1;
        }
    }
    fallback
}

pub fn detect_steam_id() -> String {
    match get_steam_path() {
        Some(sp) => detect_steam_id_from_login_users(&sp.join("config").join("loginusers.vdf")),
        None => String::new(),
    }
}

const IGNORED_NON_GAMES: [i64; 1] = [228980]; // Steamworks Common Redistributables

/// 从 Steam Web API 读取已拥有游戏与时长。
pub async fn fetch_owned_games(api_key: &str, steam_id64: &str) -> Result<Vec<OwnedGame>, SgError> {
    let sid = steam_id64.trim();
    if sid.len() != 17 || !sid.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SgError::new(
            "BAD_STEAMID",
            "SteamID64 格式不对：应为 17 位数字（例如 7656119xxxxxxxxxx）。",
        ));
    }
    let key = api_key.trim();
    if key.is_empty() {
        return Err(SgError::new("NO_STEAM_KEY", "还没有填写 Steam Web API Key。"));
    }
    let url = format!(
        "https://api.steampowered.com/IPlayerService/GetOwnedGames/v1/?key={}&steamid={}&include_appinfo=1&include_played_free_games=1&format=json",
        key, sid
    );
    let res = fetch_with_retry(
        &url,
        &[("Accept", "application/json")],
        None,
        RetryOpts {
            attempts: 3,
            timeout_ms: 20_000,
            delay_ms: 800,
        },
        None,
    )
    .await
    .map_err(|e| {
        if e.code == "CANCELLED" {
            return e;
        }
        let p = get_proxy_info();
        let tip = if p.active {
            format!(
                "当前已启用代理 {}，请确认代理软件能正常访问 Steam；也可在「设置 → Steam 连接 → 网络代理」改为 direct 直连。",
                p.proxy_url
            )
        } else {
            "请检查网络后重试；如果本机开着代理软件，可到「设置 → Steam 连接 → 网络代理」手动填代理地址（或留空自动使用系统代理）。".to_string()
        };
        SgError::new(
            "STEAM_NETWORK",
            format!("连接 Steam API 失败（{}，已尝试 3 次）。{}", e.message, tip),
        )
    })?;

    let status = res.status().as_u16();
    if status == 403 {
        return Err(SgError::new(
            "STEAM_AUTH",
            "Steam API Key 无效，或没有访问该账户的权限。请重新到设置里检查 Key。",
        ));
    }
    if !(200..300).contains(&status) {
        return Err(SgError::new("STEAM_HTTP", format!("Steam API 返回错误 {}。", status)));
    }
    let text = res
        .text()
        .await
        .map_err(|_| SgError::new("STEAM_HTTP", "Steam API 返回的不是 JSON。"))?;
    let json: Value = serde_json::from_str(&text)
        .map_err(|_| SgError::new("STEAM_HTTP", "Steam API 返回的不是 JSON。"))?;
    let raw_games = json
        .get("response")
        .and_then(|r| r.get("games"))
        .and_then(|g| g.as_array());
    let Some(raw_games) = raw_games else {
        return Err(SgError::new(
            "STEAM_PRIVATE_OR_EMPTY",
            "Steam 没有返回任何游戏。请检查：① SteamID64 是否正确；② 个人资料 → 隐私设置 → 「游戏详情」设为「公开」；③ 取消勾选「即使用户可以查看我的游戏详情，也始终将总游戏时间设为私密」。",
        ));
    };
    if raw_games.is_empty() {
        return Err(SgError::new(
            "STEAM_PRIVATE_OR_EMPTY",
            "读取到 0 款游戏。请确认 SteamID64 正确、游戏详情已设为公开（包括「总游戏时间」不隐藏），且该账户确实有游戏。",
        ));
    }
    let mut games: Vec<OwnedGame> = Vec::new();
    for g in raw_games {
        let appid = g.get("appid").and_then(|v| v.as_i64()).unwrap_or(0);
        if appid <= 0 || IGNORED_NON_GAMES.contains(&appid) {
            continue;
        }
        let name = g
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("App {}", appid));
        let playtime = g.get("playtime_forever").and_then(|v| v.as_i64()).unwrap_or(0);
        games.push(OwnedGame {
            appid,
            name,
            playtime,
            family: false,
        });
    }
    games.sort_by(|a, b| cmp_name(&a.name, &b.name).then(a.appid.cmp(&b.appid)));
    Ok(games)
}

pub async fn test_steam_connection(api_key: &str, steam_id64: &str) -> Value {
    match fetch_owned_games(api_key, steam_id64).await {
        Ok(games) => {
            let sample: Vec<&str> = games.iter().take(3).map(|g| g.name.as_str()).collect();
            serde_json::json!({
                "ok": true,
                "count": games.len(),
                "message": format!("连接成功，读到 {} 款游戏（例如：{}）", games.len(), sample.join("、")),
            })
        }
        Err(e) => serde_json::json!({ "ok": false, "error": e.message, "code": e.code }),
    }
}

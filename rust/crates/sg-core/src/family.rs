//! Steam 家庭共享库（对应 Node 版 family.js）：网页会话令牌 JWT 解析、共享库读取与扫描接入。

use std::collections::HashSet;

use base64::Engine as _;
use serde::Serialize;
use serde_json::{json, Value};

use crate::config::Config;
use crate::error::SgError;
use crate::net::{fetch_with_retry, RetryOpts};
use crate::planner::OwnedGame;
use crate::steam::fetch_owned_games;
use crate::util::{iso_from_millis, now_ms};

const DEFAULT_API_BASE: &str = "https://api.steampowered.com";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FamilyTokenInfo {
    pub present: bool,
    pub ok: bool,
    pub expired: bool,
    pub exp: i64,
    pub steam_id: String,
    pub error: String,
}

fn b64url_decode(s: &str) -> Option<String> {
    let t: String = s
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            other => other,
        })
        .collect();
    let engine = base64::engine::general_purpose::STANDARD_NO_PAD;
    let bytes = engine.decode(t.trim_end_matches('=')).ok()?;
    Some(String::from_utf8_lossy(&bytes).to_string())
}

/// 解析令牌（JWT）：只读 payload 里的 sub（SteamID64）与 exp，不校验签名。
pub fn family_token_info(token: &str, now: Option<i64>) -> FamilyTokenInfo {
    let now = now.unwrap_or_else(now_ms);
    let t = token.trim();
    if t.is_empty() {
        return FamilyTokenInfo {
            present: false,
            ok: false,
            expired: false,
            exp: 0,
            steam_id: String::new(),
            error: "未填写家庭库令牌".into(),
        };
    }
    let parts: Vec<&str> = t.split('.').collect();
    if parts.len() != 3 {
        return FamilyTokenInfo {
            present: true,
            ok: false,
            expired: false,
            exp: 0,
            steam_id: String::new(),
            error: "令牌格式不对（应为 eyJ 开头的三段式 JWT）".into(),
        };
    }
    let payload: Value = match b64url_decode(parts[1]).and_then(|s| serde_json::from_str(&s).ok()) {
        Some(v) => v,
        None => {
            return FamilyTokenInfo {
                present: true,
                ok: false,
                expired: false,
                exp: 0,
                steam_id: String::new(),
                error: "令牌无法解析".into(),
            }
        }
    };
    let exp = payload.get("exp").and_then(|v| v.as_i64()).unwrap_or(0);
    let steam_id = payload
        .get("sub")
        .map(|v| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .unwrap_or_default();
    if exp != 0 && exp * 1000 <= now {
        return FamilyTokenInfo {
            present: true,
            ok: false,
            expired: true,
            exp,
            steam_id,
            error: "令牌已过期".into(),
        };
    }
    if steam_id.is_empty() {
        return FamilyTokenInfo {
            present: true,
            ok: false,
            expired: false,
            exp,
            steam_id: String::new(),
            error: "令牌里没有账户信息（sub）".into(),
        };
    }
    FamilyTokenInfo {
        present: true,
        ok: true,
        expired: false,
        exp,
        steam_id,
        error: String::new(),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedGame {
    pub appid: i64,
    pub name: String,
    pub playtime: i64,
}

/// 从 GetSharedLibraryApps 的 apps[] 里挑出「家庭共享给我、当前可玩」的游戏。
pub fn pick_shared_games(apps: &[Value], owned_ids: Option<&HashSet<i64>>, my_steam_id: &str) -> Vec<SharedGame> {
    let mut out: Vec<SharedGame> = Vec::new();
    let mut seen: HashSet<i64> = HashSet::new();
    for a in apps {
        let Some(obj) = a.as_object() else { continue };
        let appid = obj.get("appid").and_then(|v| v.as_i64()).unwrap_or(0);
        if appid <= 0 || seen.contains(&appid) {
            continue;
        }
        if let Some(owned) = owned_ids {
            if owned.contains(&appid) {
                continue;
            }
        } else {
            let owners: Vec<String> = obj
                .get("owner_steamids")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|x| match x {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !my_steam_id.is_empty() && owners.iter().any(|o| o == my_steam_id) {
                continue;
            }
        }
        let reason = match obj.get("exclude_reason") {
            None | Some(Value::Null) => 0,
            Some(v) => v.as_i64().unwrap_or(0),
        };
        if reason != 0 {
            continue;
        }
        seen.insert(appid);
        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("App {}", appid));
        let playtime = obj.get("rt_playtime").and_then(|v| v.as_i64()).unwrap_or(0);
        out.push(SharedGame { appid, name, playtime });
    }
    out
}

async fn api_get_json(url: &str) -> Result<Value, SgError> {
    let res = fetch_with_retry(
        url,
        &[("Accept", "application/json"), ("User-Agent", "steam-grouper/2.0")],
        None,
        RetryOpts {
            attempts: 3,
            timeout_ms: 30_000,
            delay_ms: 800,
        },
        None,
    )
    .await
    .map_err(|e| {
        if e.code == "CANCELLED" {
            return e;
        }
        SgError::new(
            "FAMILY_NETWORK",
            format!("连接 Steam 家庭组接口失败（{}，已尝试 3 次）", e.message),
        )
    })?;
    let status = res.status().as_u16();
    if status == 401 || status == 403 {
        return Err(SgError::new(
            "FAMILY_AUTH",
            format!("家庭库令牌无效或已过期（HTTP {}）", status),
        ));
    }
    if !(200..300).contains(&status) {
        return Err(SgError::new(
            "FAMILY_HTTP",
            format!("Steam 家庭组接口返回错误 {}", status),
        ));
    }
    let text = res
        .text()
        .await
        .map_err(|_| SgError::new("FAMILY_HTTP", "Steam 家庭组接口返回的不是 JSON"))?;
    let json: Value = serde_json::from_str(&text)
        .map_err(|_| SgError::new("FAMILY_HTTP", "Steam 家庭组接口返回的不是 JSON"))?;
    Ok(json.get("response").cloned().unwrap_or_else(|| json!({})))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FamilyGroup {
    pub group_id: String,
    pub group_name: String,
    pub members: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FamilyLibrary {
    pub is_member: bool,
    pub group: Option<FamilyGroup>,
    pub apps: Vec<SharedGame>,
    pub total_apps: usize,
}

/// 请求家庭组与共享库。
pub async fn pull_family_library(
    config: &Config,
    owned_ids: Option<&HashSet<i64>>,
    now: Option<i64>,
) -> Result<FamilyLibrary, SgError> {
    let token = config.family_token.trim();
    let info = family_token_info(token, now);
    if !info.present {
        return Err(SgError::new("FAMILY_NO_TOKEN", "未填写家庭库令牌"));
    }
    if !info.ok {
        let code = if info.expired {
            "FAMILY_TOKEN_EXPIRED"
        } else {
            "FAMILY_TOKEN_BAD"
        };
        return Err(SgError::new(code, info.error));
    }
    let configured = config.steam_id64.trim();
    if !configured.is_empty() && !info.steam_id.is_empty() && configured != info.steam_id {
        return Err(SgError::new(
            "FAMILY_ACCOUNT_MISMATCH",
            format!(
                "令牌属于账户 {}，与设置里的 SteamID64（{}）不一致",
                info.steam_id, configured
            ),
        ));
    }
    let my_steam_id = if !info.steam_id.is_empty() {
        info.steam_id.clone()
    } else {
        configured.to_string()
    };
    let base = std::env::var("SG_STEAM_API_BASE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_API_BASE.to_string());
    let base = base.trim_end_matches('/').to_string();

    let u1 = format!(
        "{}/IFamilyGroupsService/GetFamilyGroupForUser/v1/?access_token={}&steamid={}&include_family_group_response=true",
        base,
        url_encode(token),
        url_encode(&my_steam_id)
    );
    let fam = api_get_json(&u1).await?;
    let group_id = fam
        .get("family_groupid")
        .map(|v| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .unwrap_or_default();
    let not_member = fam
        .get("is_not_member_of_any_group")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if group_id.is_empty() || not_member {
        return Ok(FamilyLibrary {
            is_member: false,
            group: None,
            apps: Vec::new(),
            total_apps: 0,
        });
    }
    let fg = fam.get("family_group").cloned().unwrap_or_else(|| json!({}));
    let members: Vec<String> = fg
        .get("members")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let s = match m {
                        Value::Object(o) => o.get("steamid").map(|x| match x {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        }),
                        Value::String(s) => Some(s.clone()),
                        other => Some(other.to_string()),
                    };
                    s.filter(|x| !x.is_empty())
                })
                .collect()
        })
        .unwrap_or_default();
    let group = FamilyGroup {
        group_id: group_id.clone(),
        group_name: fg
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        members,
    };

    let u2 = format!(
        "{}/IFamilyGroupsService/GetSharedLibraryApps/v1/?access_token={}&family_groupid={}&include_own=true&include_excluded=true&include_free=false&include_non_games=false&language=schinese",
        base,
        url_encode(token),
        url_encode(&group_id)
    );
    let lib = api_get_json(&u2).await?;
    let raw_apps: Vec<Value> = lib
        .get("apps")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let apps = pick_shared_games(&raw_apps, owned_ids, &my_steam_id);
    Ok(FamilyLibrary {
        is_member: true,
        group: Some(group),
        apps,
        total_apps: raw_apps.len(),
    })
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct FamilyScan {
    pub apps: Vec<SharedGame>,
    pub source: String,
    pub group: Option<Value>,
    pub notes: Vec<String>,
}

fn cache_group_of(db: &Value) -> Option<(Value, Vec<SharedGame>)> {
    let fam = db.get("family")?.as_object()?;
    let apps: Vec<SharedGame> = fam
        .get("apps")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    let appid = a.get("appid").and_then(|v| v.as_i64())?;
                    Some(SharedGame {
                        appid,
                        name: a
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                        playtime: a.get("playtime").and_then(|v| v.as_i64()).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let group = json!({
        "fetchedAt": fam.get("fetchedAt").cloned().unwrap_or(Value::Null),
        "groupId": fam.get("groupId").cloned().unwrap_or(Value::Null),
        "groupName": fam.get("groupName").cloned().unwrap_or(Value::Null),
        "memberCount": fam.get("memberCount").cloned().unwrap_or(Value::Null),
        "apps": fam.get("apps").cloned().unwrap_or_else(|| json!([])),
    });
    Some((group, apps))
}

/// 扫描时取家庭共享库：成功写 db.family 缓存；没填令牌不启用；失败沿用缓存并给出提示。
pub async fn load_family_for_scan(
    config: &Config,
    db: &mut Value,
    owned_ids: &HashSet<i64>,
) -> FamilyScan {
    let cached = cache_group_of(db);
    if config.family_token.trim().is_empty() {
        return FamilyScan {
            apps: Vec::new(),
            source: "none".into(),
            group: None,
            notes: Vec::new(),
        };
    }
    match pull_family_library(config, Some(owned_ids), None).await {
        Ok(r) => {
            if !r.is_member {
                return FamilyScan {
                    apps: cached.as_ref().map(|(_, a)| a.clone()).unwrap_or_default(),
                    source: if cached.is_some() { "cache".into() } else { "none".into() },
                    group: cached.as_ref().map(|(g, _)| g.clone()),
                    notes: vec!["这个账户不在 Steam 家庭组里，没有家庭共享库可读".into()],
                };
            }
            let group = r.group.unwrap();
            let fetched_at = iso_from_millis(now_ms());
            let apps_json: Vec<Value> = r
                .apps
                .iter()
                .map(|a| json!({ "appid": a.appid, "name": a.name, "playtime": a.playtime }))
                .collect();
            let fam_val = json!({
                "fetchedAt": fetched_at,
                "groupId": group.group_id,
                "groupName": group.group_name,
                "memberCount": group.members.len(),
                "apps": apps_json,
            });
            if let Some(obj) = db.as_object_mut() {
                obj.insert("family".into(), fam_val.clone());
            }
            let mut g2 = fam_val.clone();
            if let Some(o) = g2.as_object_mut() {
                o.insert("apps".into(), Value::Array(apps_json));
            }
            FamilyScan {
                apps: r.apps,
                source: "api".into(),
                group: Some(g2),
                notes: Vec::new(),
            }
        }
        Err(e) => {
            let why = e.message;
            let notes = if cached.is_some() {
                let fetched = db
                    .get("family")
                    .and_then(|f| f.get("fetchedAt"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.chars().take(10).collect::<String>())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "上次".into());
                vec![format!(
                    "家庭库读取失败（{}），本次沿用 {} 的缓存；可到「设置 → 家庭共享库」更新令牌",
                    why, fetched
                )]
            } else {
                vec![format!(
                    "家庭库读取失败（{}），本次未读取家庭共享库；可到「设置 → 家庭共享库」检查令牌",
                    why
                )]
            };
            FamilyScan {
                apps: cached.as_ref().map(|(_, a)| a.clone()).unwrap_or_default(),
                source: if cached.is_some() { "cache".into() } else { "none".into() },
                group: cached.as_ref().map(|(g, _)| g.clone()),
                notes,
            }
        }
    }
}

/// 设置页「测试家庭库令牌」。
pub async fn test_family_connection(family_token: &str, steam_id64: &str, steam_api_key: Option<&str>) -> Value {
    let mut owned_ids: Option<HashSet<i64>> = None;
    if let Some(key) = steam_api_key.filter(|k| !k.trim().is_empty()) {
        if let Ok(games) = fetch_owned_games(key, steam_id64).await {
            owned_ids = Some(games.iter().map(|g| g.appid).collect());
        }
    }
    let cfg = Config {
        family_token: family_token.to_string(),
        steam_id64: steam_id64.to_string(),
        ..Config::default()
    };
    match pull_family_library(&cfg, owned_ids.as_ref(), None).await {
        Ok(r) => {
            if !r.is_member {
                return json!({ "ok": false, "error": "这个账户不在 Steam 家庭组里" });
            }
            let g = r.group.unwrap();
            let name = if g.group_name.is_empty() {
                g.group_id
            } else {
                g.group_name
            };
            json!({
                "ok": true,
                "message": format!(
                    "连接成功：家庭组「{}」{} 人，共享给你 {} 款可玩的游戏",
                    name,
                    g.members.len(),
                    r.apps.len()
                ),
            })
        }
        Err(e) => json!({ "ok": false, "error": e.message }),
    }
}

/// 供扫描把家庭库合并进 library（与 OwnedGame 对齐）。
pub fn shared_to_owned(apps: &[SharedGame]) -> Vec<OwnedGame> {
    apps.iter()
        .map(|a| OwnedGame {
            appid: a.appid,
            name: a.name.clone(),
            playtime: a.playtime,
            family: true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_info_parses_payload() {
        // {"sub":"76561198012345678","exp":4102444800}
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(br#"{"sub":"76561198012345678","exp":4102444800}"#);
        let tok = format!("eyJhbGciOiJub25lIn0.{}.sig", payload);
        let info = family_token_info(&tok, None);
        assert!(info.present && info.ok && !info.expired);
        assert_eq!(info.steam_id, "76561198012345678");
        let expired = family_token_info(&tok, Some(4_102_444_800_000 + 1));
        assert!(expired.expired && !expired.ok);
        assert!(!family_token_info("", None).present);
        assert_eq!(family_token_info("abc", None).error, "令牌格式不对（应为 eyJ 开头的三段式 JWT）");
    }

    #[test]
    fn pick_shared_games_filters_owned_and_excluded() {
        let apps = vec![
            json!({"appid": 10, "name": "Owned", "rt_playtime": 5}),
            json!({"appid": 11, "name": "Shared", "rt_playtime": 7, "exclude_reason": 0, "owner_steamids": ["1", "2"]}),
            json!({"appid": 12, "name": "Excluded", "exclude_reason": 2}),
            json!({"appid": 11, "name": "Dup"}),
        ];
        let owned: HashSet<i64> = [10i64].into_iter().collect();
        let out = pick_shared_games(&apps, Some(&owned), "1");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].appid, 11);
    }
}

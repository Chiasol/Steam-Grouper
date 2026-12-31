//! 游戏商店资料（对应 Node 版 metadata.js）：类型/简介来自 Steam 商店，标签来自 SteamSpy。

use std::collections::HashMap;

use serde_json::{json, Map, Value};
use tokio::time::Duration;

use crate::jobs::JobHandle;
use crate::net::{fetch_with_retry, RetryOpts};
use crate::util::now_ms;

pub const META_TTL_MS: i64 = 45 * 24 * 3600 * 1000;
pub const META_FAIL_TTL_MS: i64 = 12 * 3600 * 1000;

fn clean_text(s: &str, max: usize) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if (c as u32) < 0x20 {
                ' '
            } else {
                c
            }
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(max).collect()
}

#[derive(Debug, Clone, Default)]
pub struct FetchedMeta {
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub desc: String,
    pub kind: String,
}

async fn fetch_store_side(appid: i64) -> Option<(Vec<String>, String, String)> {
    let url = format!(
        "https://store.steampowered.com/api/appdetails?appids={}&l=schinese&cc=cn",
        appid
    );
    let res = fetch_with_retry(
        &url,
        &[("Accept-Language", "zh-CN,zh;q=0.9")],
        None,
        RetryOpts {
            attempts: 2,
            timeout_ms: 10_000,
            delay_ms: 600,
        },
        None,
    )
    .await
    .ok()?;
    if !res.status().is_success() {
        return None;
    }
    let text = res.text().await.ok()?;
    let json: Value = serde_json::from_str(&text).ok()?;
    let d = json.get(appid.to_string())?.get("data")?;
    let genres: Vec<String> = d
        .get("genres")
        .and_then(|g| g.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.get("description").and_then(|s| s.as_str()))
                .filter(|s| !s.is_empty())
                .take(5)
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default();
    let desc = clean_text(
        d.get("short_description").and_then(|s| s.as_str()).unwrap_or(""),
        150,
    );
    let kind = d
        .get("type")
        .and_then(|s| s.as_str())
        .unwrap_or("game")
        .to_string();
    Some((genres, desc, kind))
}

async fn fetch_spy_side(appid: i64) -> Option<Vec<String>> {
    let url = format!("https://steamspy.com/api.php?request=appdetails&appid={}", appid);
    let res = fetch_with_retry(
        &url,
        &[],
        None,
        RetryOpts {
            attempts: 2,
            timeout_ms: 8_000,
            delay_ms: 600,
        },
        None,
    )
    .await
    .ok()?;
    if !res.status().is_success() {
        return None;
    }
    let text = res.text().await.ok()?;
    let json: Value = serde_json::from_str(&text).ok()?;
    let tags = json.get("tags")?.as_object()?;
    let mut entries: Vec<(String, f64)> = tags
        .iter()
        .map(|(k, v)| (k.clone(), v.as_f64().unwrap_or(0.0)))
        .collect();
    entries.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    Some(entries.into_iter().take(10).map(|(k, _)| k).collect())
}

/// 抓一款游戏的商店资料；两个源并行请求，任一成功即返回，全部失败返回 None。
pub async fn fetch_game_meta(appid: i64) -> Option<FetchedMeta> {
    let (store, spy) = tokio::join!(fetch_store_side(appid), fetch_spy_side(appid));
    let mut ok = false;
    let mut out = FetchedMeta::default();
    if let Some((genres, desc, kind)) = store {
        ok = true;
        out.genres = genres;
        out.desc = desc;
        out.kind = kind;
    }
    if let Some(tags) = spy {
        ok = true;
        out.tags = tags;
    }
    if ok {
        if out.kind.is_empty() {
            out.kind = "game".into();
        }
        Some(out)
    } else {
        None
    }
}

pub fn meta_is_fresh(entry: Option<&Value>) -> bool {
    let Some(e) = entry.and_then(|v| v.as_object()) else {
        return false;
    };
    let failed = e.get("failed").and_then(|v| v.as_bool()).unwrap_or(false);
    let ttl = if failed { META_FAIL_TTL_MS } else { META_TTL_MS };
    let fetched_at = e.get("fetchedAt").and_then(|v| v.as_i64()).unwrap_or(0);
    now_ms() - fetched_at < ttl
}

pub struct MetaUse {
    pub used: u32,
    pub truncated: bool,
}

/// 按顺序补全缺失的资料，最多消耗 budget 次网络抓取。直接更新 db.metaCache。
pub async fn ensure_metas<F>(
    appids: &[i64],
    db: &mut Value,
    budget: u32,
    job: Option<&JobHandle>,
    mut on_progress: F,
) -> Result<MetaUse, crate::error::SgError>
where
    F: FnMut(u32, u32),
{
    // 去重保序
    let mut unique: Vec<i64> = Vec::new();
    for id in appids {
        if !unique.contains(id) {
            unique.push(*id);
        }
    }
    let mut used = 0u32;
    let mut truncated = false;
    for appid in unique {
        if let Some(j) = job {
            j.throw_if_cancelled()?;
        }
        let key = appid.to_string();
        let cached = db
            .get("metaCache")
            .and_then(|m| m.get(&key))
            .cloned();
        if meta_is_fresh(cached.as_ref()) {
            continue;
        }
        if used >= budget {
            truncated = true;
            break;
        }
        used += 1;
        on_progress(used, budget);
        let fetched = fetch_game_meta(appid).await;
        if let Some(j) = job {
            j.throw_if_cancelled()?;
        }
        let entry = match fetched {
            Some(m) => {
                let mut obj = Map::new();
                obj.insert("tags".into(), json!(m.tags));
                obj.insert("genres".into(), json!(m.genres));
                obj.insert("desc".into(), json!(m.desc));
                obj.insert("type".into(), json!(m.kind));
                obj.insert("fetchedAt".into(), json!(now_ms()));
                Value::Object(obj)
            }
            None => json!({
                "tags": [], "genres": [], "desc": "", "failed": true, "fetchedAt": now_ms()
            }),
        };
        if let Some(obj) = db.as_object_mut() {
            if !obj.get("metaCache").map(|m| m.is_object()).unwrap_or(false) {
                obj.insert("metaCache".into(), json!({}));
            }
            if let Some(cache) = obj.get_mut("metaCache").and_then(|m| m.as_object_mut()) {
                cache.insert(key, entry);
            }
        }
        if used < budget {
            tokio::time::sleep(Duration::from_millis(950)).await;
        }
    }
    Ok(MetaUse { used, truncated })
}

/// 供其他模块读取缓存里的资料。
pub fn meta_of<'a>(db: &'a Value, appid: i64) -> Option<&'a Map<String, Value>> {
    let m = db.get("metaCache")?.get(appid.to_string())?.as_object()?;
    if m.get("failed").and_then(|v| v.as_bool()).unwrap_or(false) {
        return None;
    }
    Some(m)
}

/// 把缓存条目拷成简单视图（供规则引擎等使用）。
pub fn meta_strings(db: &Value) -> HashMap<i64, (Vec<String>, Vec<String>)> {
    let mut out = HashMap::new();
    let Some(cache) = db.get("metaCache").and_then(|m| m.as_object()) else {
        return out;
    };
    for (k, v) in cache {
        let Ok(id) = k.parse::<i64>() else { continue };
        let Some(m) = v.as_object() else { continue };
        if m.get("failed").and_then(|x| x.as_bool()).unwrap_or(false) {
            continue;
        }
        let arr = |key: &str| -> Vec<String> {
            m.get(key)
                .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|s| s.as_str().map(|s| s.to_string())).collect())
                .unwrap_or_default()
        };
        out.insert(id, (arr("genres"), arr("tags")));
    }
    out
}

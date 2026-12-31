//! 分组里「已不在账户库存」的残留 appid：用商店公开接口补名称（对应 Node 版 appnames.js）。

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::net::get_text;
use crate::util::iso_now;

pub const REMOVED_NAME_FALLBACK: [(i64, &str); 4] = [
    (760080, "Hazardous Space"),
    (760620, "Deiland"),
    (956100, "Lovers ' Smiles"),
    (1368440, "Armor Of Heroes"),
];

pub fn fallback_removed_name(appid: i64) -> &'static str {
    REMOVED_NAME_FALLBACK
        .iter()
        .find(|(id, _)| *id == appid)
        .map(|(_, name)| *name)
        .unwrap_or("")
}

/// 查单个 appid 的商店名称：成功返回名称，确认查不到返回 Some("")，网络/HTTP 失败返回 None。
async fn fetch_store_app_name(appid: i64) -> Option<String> {
    let url = format!(
        "https://store.steampowered.com/api/appdetails?appids={}&l=schinese&cc=cn",
        appid
    );
    for _attempt in 0..2 {
        match get_text(
            &url,
            &[("Accept", "application/json"), ("User-Agent", "steam-grouper/2.0")],
            12_000,
            None,
        )
        .await
        {
            Ok((status, text)) => {
                if !(200..300).contains(&status) {
                    continue;
                }
                let Ok(json) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                let v = json.get(appid.to_string());
                if let Some(name) = v
                    .filter(|x| x.get("success").and_then(|s| s.as_bool()).unwrap_or(false))
                    .and_then(|x| x.get("data"))
                    .and_then(|d| d.get("name"))
                    .and_then(|n| n.as_str())
                {
                    return Some(name.trim().to_string());
                }
                return Some(String::new());
            }
            Err(_) => continue,
        }
    }
    None
}

/// 批量解析残留 appid 的名称；查不到的 appid 不在结果里。
pub async fn resolve_removed_names(appids: &[i64]) -> HashMap<i64, String> {
    let mut out: HashMap<i64, String> = HashMap::new();
    let mut queue: Vec<i64> = Vec::new();
    for id in appids {
        if *id <= 0 {
            continue;
        }
        let fb = fallback_removed_name(*id);
        if !fb.is_empty() {
            out.insert(*id, fb.to_string());
        } else if !queue.contains(id) {
            queue.push(*id);
        }
    }
    // 并发 4 个请求
    let mut idx = 0usize;
    while idx < queue.len() {
        let batch: Vec<i64> = queue.iter().skip(idx).take(4).copied().collect();
        let results = futures_join4(&batch).await;
        for (id, name) in results {
            if let Some(n) = name {
                if !n.is_empty() {
                    out.insert(id, n);
                }
            }
        }
        idx += 4;
    }
    out
}

async fn futures_join4(ids: &[i64]) -> Vec<(i64, Option<String>)> {
    let mut out = Vec::new();
    let futs: Vec<_> = ids.iter().map(|id| fetch_store_app_name(*id)).collect();
    // 手动并发：用 tokio::join! 最多 4 个分支
    match futs.len() {
        0 => {}
        1 => out.push((ids[0], futs.into_iter().next().unwrap().await)),
        2 => {
            let mut it = futs.into_iter();
            let (a, b) = tokio::join!(it.next().unwrap(), it.next().unwrap());
            out.push((ids[0], a));
            out.push((ids[1], b));
        }
        3 => {
            let mut it = futs.into_iter();
            let (a, b, c) = tokio::join!(it.next().unwrap(), it.next().unwrap(), it.next().unwrap());
            out.push((ids[0], a));
            out.push((ids[1], b));
            out.push((ids[2], c));
        }
        _ => {
            let mut it = futs.into_iter();
            let (a, b, c, d) = tokio::join!(
                it.next().unwrap(),
                it.next().unwrap(),
                it.next().unwrap(),
                it.next().unwrap()
            );
            out.push((ids[0], a));
            out.push((ids[1], b));
            out.push((ids[2], c));
            out.push((ids[3], d));
        }
    }
    out
}

/// 扫描时调用：补全残留 appid 名称并写进 db.removedNames；只保留本轮仍是残留条目的缓存键。
pub async fn ensure_removed_names(db: &mut Value, appids: &[i64]) -> usize {
    let now = iso_now();
    let mut all: Vec<i64> = Vec::new();
    let mut need: Vec<i64> = Vec::new();
    for raw in appids {
        let id = *raw;
        if id <= 0 || all.contains(&id) {
            continue;
        }
        all.push(id);
        let cached_has_name = db
            .get("removedNames")
            .and_then(|r| r.get(id.to_string()))
            .and_then(|c| c.get("name"))
            .and_then(|n| n.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        if !cached_has_name {
            need.push(id);
        }
    }
    if !need.is_empty() {
        let found = resolve_removed_names(&need).await;
        if let Some(obj) = db.as_object_mut() {
            if !obj.get("removedNames").map(|v| v.is_object()).unwrap_or(false) {
                obj.insert("removedNames".into(), json!({}));
            }
            if let Some(map) = obj.get_mut("removedNames").and_then(|v| v.as_object_mut()) {
                for (id, name) in found {
                    map.insert(
                        id.to_string(),
                        json!({ "appid": id, "name": name, "at": now }),
                    );
                }
            }
        }
    }
    // 只保留本轮仍是残留条目的缓存键
    if let Some(map) = db.get_mut("removedNames").and_then(|v| v.as_object_mut()) {
        let stale: Vec<String> = map
            .keys()
            .filter(|k| match k.parse::<i64>() {
                Ok(id) => !all.contains(&id),
                Err(_) => true,
            })
            .cloned()
            .collect();
        for k in stale {
            map.remove(&k);
        }
    }
    need.len()
}

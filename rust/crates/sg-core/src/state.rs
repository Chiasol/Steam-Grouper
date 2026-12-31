//! 前端一次性拉取的整体状态（对应 Node 版 state.js 的 buildState）。

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::{json, Map, Value};

use crate::app::backup_root;
use crate::backups::list_backups;
use crate::config::{load_config, load_db, Config};
use crate::family::family_token_info;
use crate::naming::GroupNameAllocator;
use crate::net::get_proxy_info;
use crate::overview::{build_overview, header_url};
use crate::paths::normalize_name;
use crate::planner::{
    cmp_name, compute_pending, ignored_name_set, transient_hint, Group, OwnedGame, PendingGame,
};
use crate::steam::detect_steam_id;
use crate::steam_write::is_steam_running;

fn pick_suggestion(db: &Value, appid: i64, mode: &str, alloc: &mut GroupNameAllocator) -> Value {
    let Some(s) = db.get("suggestions").and_then(|m| m.get(appid.to_string())) else {
        return Value::Null;
    };
    if s.get("mode").and_then(|v| v.as_str()) != Some(mode) {
        return Value::Null;
    }
    let raw = s.get("group").and_then(|v| v.as_str()).unwrap_or("");
    let (group, is_new) = if raw.is_empty() {
        (String::new(), s.get("isNewGroup").and_then(|v| v.as_bool()).unwrap_or(false))
    } else {
        alloc.normalize(raw)
    };
    json!({
        "group": group,
        "isNewGroup": is_new,
        "confidence": s.get("confidence").and_then(|v| v.as_str()).unwrap_or("low"),
        "reason": s.get("reason").and_then(|v| v.as_str()).unwrap_or(""),
        "engine": s.get("engine").and_then(|v| v.as_str()).unwrap_or(""),
        "createdAt": s.get("createdAt").and_then(|v| v.as_str()).unwrap_or(""),
    })
}

fn pending_json(
    g: &PendingGame,
    db: &Value,
    alloc: &mut GroupNameAllocator,
) -> Value {
    let mut obj = Map::new();
    obj.insert("appid".into(), json!(g.appid));
    obj.insert("name".into(), json!(g.name));
    obj.insert("playtime".into(), json!(g.playtime));
    obj.insert("family".into(), json!(g.family));
    obj.insert("mode".into(), json!(g.mode));
    obj.insert("currentGroups".into(), json!(g.current_groups));
    obj.insert("headerUrl".into(), json!(header_url(g.appid)));
    obj.insert("hint".into(), json!(transient_hint(&g.name)));
    obj.insert("suggestion".into(), pick_suggestion(db, g.appid, &g.mode, alloc));
    Value::Object(obj)
}

fn is_undoable(a: &Value) -> bool {
    let Some(obj) = a.as_object() else {
        return false;
    };
    if obj.get("undone").map(|v| !v.is_null() && v != &Value::Bool(false)).unwrap_or(false) {
        return false;
    }
    match obj.get("kind").and_then(|v| v.as_str()).unwrap_or("") {
        "suggestions" => {
            if let Some(changes) = obj.get("changes").and_then(|v| v.as_array()) {
                changes.len() > 0 || obj.get("kept").and_then(|v| v.as_i64()).unwrap_or(0) > 0
            } else {
                obj.get("backupId")
                    .and_then(|v| v.as_str())
                    .map(|s| !s.is_empty())
                    .unwrap_or(false)
            }
        }
        "regroup" => {
            let has_changes = obj
                .get("changes")
                .and_then(|v| v.as_array())
                .map(|c| !c.is_empty())
                .unwrap_or(false);
            let local = obj.get("localUndo").map(|v| !v.is_null()).unwrap_or(false);
            has_changes || local
        }
        _ => false,
    }
}

pub fn build_state(data_dir: &Path) -> Value {
    let config: Config = load_config(data_dir);
    let db = load_db(data_dir);
    let games_obj = db.get("games").and_then(|v| v.as_object());
    let mut owned: Vec<OwnedGame> = Vec::new();
    if let Some(games) = games_obj {
        for (id, g) in games {
            let Ok(appid) = id.parse::<i64>() else { continue };
            owned.push(OwnedGame {
                appid,
                name: g.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                playtime: g.get("playtime").and_then(|v| v.as_i64()).unwrap_or(0),
                family: g.get("family").and_then(|v| v.as_bool()).unwrap_or(false),
            });
        }
    }
    let groups: Vec<Group> = db
        .get("groups")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|g| {
                    let name = g.get("name").and_then(|v| v.as_str())?.to_string();
                    let appids: Vec<i64> = g
                        .get("appids")
                        .and_then(|v| v.as_array())
                        .map(|a| a.iter().filter_map(|x| x.as_i64()).collect())
                        .unwrap_or_default();
                    Some(Group { name, appids })
                })
                .collect()
        })
        .unwrap_or_default();
    let empty_map = Map::new();
    let suggested_once = db.get("suggestedOnce").and_then(|v| v.as_object()).unwrap_or(&empty_map);
    let ignored_games = db.get("ignoredGames").and_then(|v| v.as_object()).unwrap_or(&empty_map);
    let plan = compute_pending(
        &owned,
        &groups,
        suggested_once,
        &config.ignore_collections,
        ignored_games,
        config.scan.grouped_per_run,
    );

    let group_names: Vec<String> = plan.group_views.iter().map(|g| g.name.clone()).collect();
    let mut alloc = GroupNameAllocator::new(&group_names, false);
    let pending_new: Vec<Value> = plan.new_games.iter().map(|g| pending_json(g, &db, &mut alloc)).collect();
    let pending_grouped: Vec<Value> = plan
        .grouped_this_run
        .iter()
        .map(|g| pending_json(g, &db, &mut alloc))
        .collect();

    let ignored_set: HashSet<i64> = ignored_games.keys().filter_map(|k| k.parse::<i64>().ok()).collect();
    let mut own_count = 0usize;
    let mut family_count = 0usize;
    for g in &owned {
        if ignored_set.contains(&g.appid) {
            continue;
        }
        if g.family {
            family_count += 1;
        } else {
            own_count += 1;
        }
    }

    let fam_meta = db.get("family").filter(|v| v.is_object());
    let tok = family_token_info(&config.family_token, None);
    let all_applies: Vec<Value> = db
        .get("applies")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let applies: Vec<Value> = all_applies
        .iter()
        .take(20)
        .map(|a| {
            let mut obj = a.as_object().cloned().unwrap_or_default();
            obj.remove("changes");
            obj.remove("localUndo");
            obj.insert("canUndo".into(), json!(is_undoable(a)));
            Value::Object(obj)
        })
        .collect();
    let backups: Vec<Value> = list_backups(&backup_root())
        .into_iter()
        .map(|b| {
            let linked = all_applies
                .iter()
                .find(|a| {
                    a.get("backupId").and_then(|v| v.as_str()) == Some(b.id.as_str()) && is_undoable(a)
                })
                .cloned();
            let mut v = serde_json::to_value(&b).unwrap_or_else(|_| json!({}));
            if let Some(o) = v.as_object_mut() {
                o.insert(
                    "undoApplyId".into(),
                    json!(linked
                        .as_ref()
                        .and_then(|l| l.get("id"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("")),
                );
                o.insert(
                    "undoApplyKind".into(),
                    json!(linked
                        .as_ref()
                        .and_then(|l| l.get("kind"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("")),
                );
            }
            v
        })
        .collect();

    let mut ignored_list: Vec<Value> = ignored_games
        .values()
        .map(|g| {
            let appid = g.get("appid").and_then(|v| v.as_i64()).unwrap_or(0);
            json!({
                "appid": appid,
                "name": g.get("name").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_else(|| format!("#{}", appid)),
                "playtime": g.get("playtime").and_then(|v| v.as_i64()).unwrap_or(0),
                "at": g.get("at").and_then(|v| v.as_str()).unwrap_or(""),
            })
        })
        .collect();
    ignored_list.sort_by(|a, b| {
        let na = a["name"].as_str().unwrap_or("").to_lowercase();
        let nb = b["name"].as_str().unwrap_or("").to_lowercase();
        na.cmp(&nb).then(
            a["appid"].as_i64().unwrap_or(0).cmp(&b["appid"].as_i64().unwrap_or(0)),
        )
    });

    let history: Vec<Value> = db
        .get("runs")
        .and_then(|v| v.as_array())
        .map(|arr| {
            let start = arr.len().saturating_sub(30);
            arr[start..].iter().rev().cloned().collect()
        })
        .unwrap_or_default();

    // 现有分组：与「分组总览」保持同一排序规则（名称不区分大小写比较），
    // 不沿用 Steam 收藏夹里的原始顺序，避免待处理页的分组标签顺序混乱。
    let mut group_briefs: Vec<(&str, usize)> = plan
        .group_views
        .iter()
        .map(|g| (g.name.as_str(), g.appids.len()))
        .collect();
    group_briefs.sort_by(|a, b| cmp_name(a.0, b.0));
    let groups_json: Vec<Value> = group_briefs
        .iter()
        .map(|(name, count)| json!({ "name": name, "count": count }))
        .collect();
    let mut all_group_names: Vec<String> = db
        .get("groups")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|g| g.get("name").and_then(|n| n.as_str()).map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    // db.groups 也保留着被忽略的分组（用于把其中游戏排除出建议），展示给用户时去掉
    let ignored_names = ignored_name_set(&config.ignore_collections);
    all_group_names.retain(|n| !ignored_names.contains(&normalize_name(n)));
    all_group_names.sort_by(|a, b| cmp_name(a, b));

    let fam = fam_meta.cloned().unwrap_or(Value::Null);
    json!({
        "ok": true,
        "steamRunning": is_steam_running(),
        "lastScanAt": db.get("lastScanAt").cloned().unwrap_or(Value::Null),
        "collectionsUserId": db.get("collectionsUserId").and_then(|v| v.as_str()).unwrap_or(""),
        "collectionsSource": db.get("collectionsSource").and_then(|v| v.as_str()).unwrap_or(""),
        "detectedSteamId": detect_steam_id(),
        "setup": {
            "steamConfigured": !config.steam_id64.is_empty() && !config.steam_api_key.is_empty(),
            "llmConfigured": !config.llm.base_url.is_empty() && !config.llm.model.is_empty(),
            "hasGroups": !group_names.is_empty(),
        },
        "network": get_proxy_info(),
        "stats": {
            "owned": own_count,
            "family": family_count,
            "ignored": plan.ignored_count,
            "groups": group_names.len(),
            "newCount": pending_new.len(),
            "groupedPending": pending_grouped.len(),
            "groupedDeferred": plan.deferred.len(),
            "archived": plan.archived_count,
        },
        "familyInfo": {
            "count": family_count,
            "groupId": fam.get("groupId").and_then(|v| v.as_str()).unwrap_or(""),
            "groupName": fam.get("groupName").and_then(|v| v.as_str()).unwrap_or(""),
            "memberCount": fam.get("memberCount").and_then(|v| v.as_i64()).unwrap_or(0),
            "fetchedAt": fam.get("fetchedAt").and_then(|v| v.as_str()).unwrap_or(""),
        },
        "familyToken": {
            "present": tok.present,
            "ok": tok.ok,
            "expired": tok.expired,
            "expAt": if tok.exp != 0 { crate::util::iso_from_millis(tok.exp * 1000) } else { String::new() },
            "steamId": tok.steam_id,
            "error": tok.error,
        },
        "groups": groups_json,
        "allGroupNames": all_group_names,
        "pendingNew": pending_new,
        "pendingGrouped": pending_grouped,
        "ignoredGames": ignored_list,
        "overview": build_overview(&db, &config),
        "regroupPlan": db.get("regroupPlan").filter(|v| v.is_object()).cloned().unwrap_or(Value::Null),
        "applies": applies,
        "backups": backups,
        "history": history,
        "warnings": db.get("warnings").cloned().unwrap_or_else(|| json!([])),
        "config": config,
    })
}

/// 便捷：给测试或路由用，模拟 Node 的 buildState() 直接返回对象。
pub fn build_state_default() -> Value {
    build_state(&crate::app::data_dir())
}

#[allow(dead_code)]
fn _unused(_: HashMap<i64, i64>) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// 待处理页「现有分组」与分组总览使用同一排序规则：名称升序，不受 Steam 收藏夹原始顺序影响。
    #[test]
    fn state_groups_are_sorted_like_overview() {
        let dir = std::env::temp_dir().join(format!(
            "sg-state-sort-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = json!({
            "games": {
                "10": { "name": "Game A", "playtime": 1 },
                "11": { "name": "Game B", "playtime": 2 },
                "12": { "name": "Game C", "playtime": 3 },
                "13": { "name": "Game D", "playtime": 4 },
            },
            "groups": [
                { "name": "12 | Humble Pile", "appids": [12] },
                { "name": "07 | Metroidvania", "appids": [10] },
                { "name": "02 | Survival", "appids": [11] },
                { "name": "01 | Action", "appids": [13] },
            ],
        });
        std::fs::write(dir.join("db.json"), db.to_string()).unwrap();

        let st = build_state(&dir);
        let _ = std::fs::remove_dir_all(&dir);

        let names: Vec<&str> = st["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["01 | Action", "02 | Survival", "07 | Metroidvania", "12 | Humble Pile"]);

        let all: Vec<&str> = st["allGroupNames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        assert_eq!(all, names);

        // 与分组总览的分组顺序一致
        let ov_names: Vec<&str> = st["overview"]["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["name"].as_str().unwrap())
            .collect();
        assert_eq!(ov_names, names);
    }

    /// 位于「忽略的分组」里的游戏：只属于忽略分组的既不进待处理也不算未分组；
    /// 同时在正常分组里的照常参与已分组待确认；忽略分组本身不出现在分组列表里。
    #[test]
    fn state_ignored_group_games_are_not_pending_or_ungrouped() {
        let dir = std::env::temp_dir().join(format!(
            "sg-state-ignored-group-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        // 显式把「收藏夹」加入忽略名单（默认名单现在只有「已隐藏」）
        std::fs::write(dir.join("config.json"), json!({ "ignoreCollections": ["收藏夹", "已隐藏"] }).to_string()).unwrap();
        let db = json!({
            "games": {
                "10": { "name": "Game A", "playtime": 1 },
                "11": { "name": "Game B", "playtime": 2 },
                "12": { "name": "Game C", "playtime": 3 },
                "13": { "name": "Game D", "playtime": 4 },
            },
            "groups": [
                { "name": "01 | Action", "appids": [10, 12] },
                { "name": "收藏夹", "appids": [11, 12] },
            ],
        });
        std::fs::write(dir.join("db.json"), db.to_string()).unwrap();

        let st = build_state(&dir);
        let _ = std::fs::remove_dir_all(&dir);

        let ids = |v: &Value| -> Vec<i64> {
            v.as_array()
                .unwrap()
                .iter()
                .map(|x| x["appid"].as_i64().unwrap())
                .collect()
        };
        // 11 只在「收藏夹」里：不进待处理、不算未分组
        assert_eq!(ids(&st["pendingNew"]), vec![13]);
        // 12 同时在正常分组与忽略分组：照常出现在已分组待确认（10 同样在正常分组里）
        assert_eq!(ids(&st["pendingGrouped"]), vec![10, 12]);
        // 忽略分组不展示
        let all: Vec<&str> = st["allGroupNames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        assert_eq!(all, ["01 | Action"]);
        // 总览：未分组只列 13；11 既不算未分组也不算已分组
        assert_eq!(ids(&st["overview"]["ungrouped"]), vec![13]);
        assert_eq!(st["overview"]["totalOwned"], 4);
        assert_eq!(st["overview"]["groupedCount"], 2);
        assert_eq!(st["overview"]["ungroupedCount"], 1);
        // 11 单独计入「仅属于忽略分组」，总数对得上：2 已分组 + 1 未分组 + 1 忽略 = 4
        assert_eq!(st["overview"]["ignoredCount"], 1);
        // 待处理统计里的未分组数也不含 11
        assert_eq!(st["stats"]["newCount"], 1);
    }
}

//! 采用建议（写入 Steam）与按次撤销（对应 Node 版 apply.js / undo.js），以 db.json 为本地状态。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::app::data_dir as default_data_dir;
use crate::backups::{backup_root_of, get_backup, list_backups, MAIN_FILE};
use crate::collection::{extract_editable_collections, parse_namespace_pairs, DesiredCollection};
use crate::config::{load_config, load_db, save_db, Config};
use crate::error::SgError;
use crate::jobs::is_job_active;
use crate::naming::GroupNameAllocator;
use crate::paths::{cloud_storage_paths, normalize_name, steam_id64_to_account_id, StoragePaths};
use crate::planner::{compute_pending, Group, OwnedGame, PendingGame, PendingPlan};
use crate::state::build_state;
use crate::steam_write::{
    read_managed_collections, write_steam_collections, WriteOptions, WriteResult,
};
use crate::util::{iso_now, random_bytes};

fn backups_root(data_dir: &Path) -> PathBuf {
    std::env::var("SG_BACKUP_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| backup_root_of(data_dir))
}

fn short_id() -> String {
    random_bytes(4).iter().map(|b| format!("{:02x}", b)).collect::<String>().chars().take(8).collect()
}

fn num_value(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn trim_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 从 db 计算当前待办（与 Node apply.js 的 loadPending 一致）。
pub fn load_pending(db: &Value, config: &Config) -> PendingPlan {
    let mut owned: Vec<OwnedGame> = Vec::new();
    if let Some(games) = db.get("games").and_then(|v| v.as_object()) {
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
    let mut groups: Vec<Group> = Vec::new();
    if let Some(arr) = db.get("groups").and_then(|v| v.as_array()) {
        for g in arr {
            let name = g.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let appids = g
                .get("appids")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(num_value).collect())
                .unwrap_or_default();
            groups.push(Group { name, appids });
        }
    }
    let suggested_once = db.get("suggestedOnce").and_then(|v| v.as_object()).cloned().unwrap_or_default();
    let ignored_games = db.get("ignoredGames").and_then(|v| v.as_object()).cloned().unwrap_or_default();
    compute_pending(
        &owned,
        &groups,
        &suggested_once,
        &config.ignore_collections,
        &ignored_games,
        config.scan.grouped_per_run,
    )
}

#[derive(Debug, Clone)]
pub struct Op {
    pub appid: i64,
    pub name: String,
    /// "add" | "move"
    pub kind: String,
    pub to_group: String,
    pub from_groups: Vec<String>,
    pub live_from_groups: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Keep {
    pub appid: i64,
    pub name: String,
    pub group: String,
}

#[derive(Debug, Default)]
pub struct SuggestionOps {
    pub ops: Vec<Op>,
    pub keeps: Vec<Keep>,
    pub missing: Vec<(i64, String)>,
}

/// 纯函数：根据当前待办与建议，算出需要执行的操作（不读写磁盘）。
pub fn build_suggestion_ops(
    pending_new: &[PendingGame],
    pending_grouped: &[PendingGame],
    suggestions: &Map<String, Value>,
    appids: Option<&[i64]>,
    scope: &str,
) -> Result<SuggestionOps, SgError> {
    let wanted: Option<HashSet<i64>> = appids
        .filter(|a| !a.is_empty())
        .map(|a| a.iter().copied().filter(|n| *n > 0).collect());

    let keeps_only = scope == "grouped-keeps";
    let mut items: Vec<(&PendingGame, &str)> = Vec::new();
    if scope == "new" {
        items.extend(pending_new.iter().map(|it| (it, "new")));
    } else if scope == "grouped" || keeps_only {
        items.extend(pending_grouped.iter().map(|it| (it, "grouped")));
    } else if let Some(wanted) = &wanted {
        for id in wanted {
            if let Some(n) = pending_new.iter().find(|x| x.appid == *id) {
                items.push((n, "new"));
                continue;
            }
            if let Some(g) = pending_grouped.iter().find(|x| x.appid == *id) {
                items.push((g, "grouped"));
            }
        }
    } else {
        return Err(SgError::new("BAD_REQUEST", "没有指定要采用的游戏或范围。"));
    }

    let mut out = SuggestionOps::default();
    for (it, mode) in items {
        let key = it.appid.to_string();
        let s = suggestions.get(&key).filter(|s| {
            let m = s.get("mode").and_then(|v| v.as_str()).unwrap_or("");
            let g = s.get("group").and_then(|v| v.as_str()).unwrap_or("");
            !s.is_null() && m == mode && !g.is_empty()
        });
        let Some(s) = s else {
            out.missing.push((it.appid, it.name.clone()));
            continue;
        };
        let group = s.get("group").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if keeps_only {
            if it.current_groups.iter().any(|c| c == &group) {
                out.keeps.push(Keep {
                    appid: it.appid,
                    name: it.name.clone(),
                    group,
                });
            }
            continue;
        }
        if mode == "new" {
            out.ops.push(Op {
                appid: it.appid,
                name: it.name.clone(),
                kind: "add".into(),
                to_group: group,
                from_groups: Vec::new(),
                live_from_groups: Vec::new(),
            });
            continue;
        }
        if it.current_groups.iter().any(|c| c == &group) {
            out.keeps.push(Keep {
                appid: it.appid,
                name: it.name.clone(),
                group,
            });
        } else {
            out.ops.push(Op {
                appid: it.appid,
                name: it.name.clone(),
                kind: "move".into(),
                to_group: group,
                from_groups: it.current_groups.clone(),
                live_from_groups: Vec::new(),
            });
        }
    }
    Ok(out)
}

struct WorkGroup {
    id: String,
    name: String,
    appids: BTreeSet<i64>,
}

fn suggestions_obj(db: &Value) -> Map<String, Value> {
    db.get("suggestions").and_then(|v| v.as_object()).cloned().unwrap_or_default()
}

fn group_names_of(db: &Value, ignored_names: &[String]) -> Vec<String> {
    let ignored = crate::planner::ignored_name_set(ignored_names);
    db.get("groups")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|g| g.get("name").and_then(|v| v.as_str()).map(String::from))
                .filter(|n| !ignored.contains(&normalize_name(n)))
                .collect()
        })
        .unwrap_or_default()
}

fn collections_to_db_groups(result: &WriteResult) -> Value {
    let arr: Vec<Value> = result
        .collections
        .iter()
        .filter(|c| !c.appids.is_empty())
        .map(|c| json!({ "name": c.name, "appids": c.appids }))
        .collect();
    Value::Array(arr)
}

/// 对当前待处理的建议执行「采用并写入 Steam」。
pub async fn apply_suggestions_with_dir(data_dir: &Path, body: &Value) -> Result<Value, SgError> {
    if is_job_active() {
        return Err(SgError::new(
            "JOB_BUSY",
            "有任务正在进行（扫描/分析/生成方案），请等它完成后再采用建议。",
        ));
    }
    let config = load_config(data_dir);
    let mut db = load_db(data_dir);
    let plan = load_pending(&db, &config);

    let scope = body.get("scope").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let can_scope = matches!(scope.as_str(), "new" | "grouped" | "grouped-keeps");
    let appids: Option<Vec<i64>> = match body.get("appids") {
        Some(Value::Array(arr)) => Some(arr.iter().filter_map(num_value).collect()),
        _ => body.get("appid").and_then(num_value).map(|n| vec![n]),
    };
    if !can_scope && appids.as_ref().map(|a| a.is_empty()).unwrap_or(true) {
        return Err(SgError::new("BAD_REQUEST", "请指定要采用的游戏或范围。"));
    }

    // 页面上手动改过的目标分组（appid -> 组名）
    let mut overrides: HashMap<String, String> = HashMap::new();
    if let Some(ov) = body.get("overrides").and_then(|v| v.as_object()) {
        for (k, v) in ov {
            let Ok(id) = k.parse::<i64>() else { continue };
            if id <= 0 {
                continue;
            }
            let g = trim_name(v.as_str().unwrap_or(""));
            if g.is_empty() {
                return Err(SgError::new("BAD_GROUP_NAME", "建议分组不能为空，请填一个分组名再采用。"));
            }
            if g.chars().count() > 100 {
                return Err(SgError::new("BAD_GROUP_NAME", "分组名过长（最多 100 字）。"));
            }
            overrides.insert(id.to_string(), g);
        }
    }

    // 老建议里可能省略了分组编号前缀：采用前按当前分组统一校正
    let mut name_alloc = GroupNameAllocator::new(&group_names_of(&db, &config.ignore_collections), false);
    let mut suggestions_new = Map::new();
    for (key, s) in suggestions_obj(&db) {
        let group = s.get("group").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if s.is_null() || group.is_empty() {
            suggestions_new.insert(key, s);
            continue;
        }
        let raw = overrides.get(&key).cloned().unwrap_or_else(|| group.clone());
        let (ng, is_new) = name_alloc.normalize(&raw);
        let mut s2 = s.clone();
        if let Some(o) = s2.as_object_mut() {
            o.insert("group".into(), json!(ng));
            o.insert("isNewGroup".into(), json!(is_new));
        }
        suggestions_new.insert(key, s2);
    }

    let found = build_suggestion_ops(
        &plan.new_games,
        &plan.grouped_this_run,
        &suggestions_new,
        if can_scope { None } else { appids.as_deref() },
        if can_scope { scope.as_str() } else { "" },
    )?;
    let SuggestionOps {
        mut ops,
        keeps,
        missing,
    } = found;

    if !can_scope && ops.is_empty() && keeps.is_empty() {
        let id = appids.as_ref().and_then(|a| a.first().copied()).unwrap_or(0);
        let exists = plan.new_games.iter().any(|x| x.appid == id)
            || plan.grouped_this_run.iter().any(|x| x.appid == id);
        if !exists {
            return Err(SgError::new(
                "NOT_PENDING",
                "这款游戏不在当前待处理列表里（可能已经处理过，或分组已变化），请重新扫描后再试。",
            ));
        }
        return Err(SgError::new(
            "NO_SUGGESTION",
            "这款游戏还没有可采用的建议，请先点「生成建议」或「重新生成」。",
        ));
    }
    if ops.is_empty() && keeps.is_empty() {
        if scope == "grouped-keeps" {
            return Err(SgError::new(
                "NO_SUGGESTION",
                "「已分组 · 待确认」里没有可归档的「保留当前分组」建议（可能都已处理，或建议都是换组 / 新分组）。",
            ));
        }
        let scope_label = if scope == "new" { "「未分组」" } else { "「已分组 · 待确认」" };
        let msg = if !missing.is_empty() {
            format!("{}里的游戏还没有生成建议，请先扫描生成建议后再采用。", scope_label)
        } else {
            format!("{}里没有可采用的建议（可能都已处理）。", scope_label)
        };
        return Err(SgError::new("NO_SUGGESTION", msg));
    }

    // 撤销这次采用所需的本地快照
    let local_undo: Vec<Value> = ops
        .iter()
        .map(|o| (o.appid, o.kind.as_str()))
        .chain(keeps.iter().map(|k| (k.appid, "keep")))
        .map(|(appid, kind)| {
            let key = appid.to_string();
            let s = db
                .get("suggestions")
                .and_then(|v| v.get(&key))
                .cloned()
                .unwrap_or(Value::Null);
            let prev = db.get("suggestedOnce").and_then(|v| v.get(&key)).cloned();
            let prev_suggested = match prev {
                Some(Value::Null) | None => Value::Null,
                Some(v) => Value::String(v.as_str().map(String::from).unwrap_or_else(|| v.to_string())),
            };
            json!({
                "appid": appid,
                "kind": kind,
                "prevSuggestedOnce": prev_suggested,
                "suggestion": if s.is_null() { Value::Null } else { s },
            })
        })
        .collect();

    let preserve_names = config.ignore_collections.clone();
    let mut write_result: Option<WriteResult> = None;

    if !ops.is_empty() {
        if config.steam_id64.trim().is_empty() {
            return Err(SgError::new(
                "NEED_STEAM_ID",
                "还没有填写 SteamID64，无法定位并写入 Steam 分组。请先到「设置」填写。",
            ));
        }
        let paths = cloud_storage_paths(None, Some(&config.steam_id64), None)?;
        let (_state, managed) = read_managed_collections(&paths, &preserve_names)?;
        let mut working: Vec<WorkGroup> = managed
            .into_iter()
            .map(|c| WorkGroup {
                id: c.id,
                name: c.name,
                appids: c.appids.into_iter().collect(),
            })
            .collect();
        let mut live_alloc = GroupNameAllocator::new(
            &working.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
            false,
        );
        for op in &mut ops {
            let (ng, _) = live_alloc.normalize(&op.to_group);
            if !ng.is_empty() {
                op.to_group = ng;
            }
        }
        for op in &mut ops {
            op.live_from_groups = working
                .iter()
                .filter(|c| c.name != op.to_group && c.appids.contains(&op.appid))
                .map(|c| c.name.clone())
                .collect();
            let idx = match working.iter().position(|c| c.name == op.to_group) {
                Some(i) => i,
                None => {
                    working.push(WorkGroup {
                        id: String::new(),
                        name: op.to_group.clone(),
                        appids: BTreeSet::new(),
                    });
                    working.len() - 1
                }
            };
            if op.kind == "move" {
                for (i, c) in working.iter_mut().enumerate() {
                    if i != idx {
                        c.appids.remove(&op.appid);
                    }
                }
            }
            working[idx].appids.insert(op.appid);
        }
        let desired: Vec<DesiredCollection> = working
            .iter()
            .map(|c| DesiredCollection {
                id: if c.id.is_empty() { None } else { Some(c.id.clone()) },
                name: c.name.clone(),
                appids: c.appids.iter().copied().collect(),
            })
            .collect();
        let reason = if ops.len() == 1 {
            format!("采用建议：《{}》→「{}」", ops[0].name, ops[0].to_group)
        } else {
            format!("采用 {} 条分组建议", ops.len())
        };
        let wr = write_steam_collections(&WriteOptions {
            paths: paths.clone(),
            desired,
            preserve_names: preserve_names.clone(),
            reason,
            backup_root: backups_root(data_dir),
            require_closed: true,
            now_seconds: None,
        })?;

        if let Some(root) = db.as_object_mut() {
            root.insert("groups".into(), collections_to_db_groups(&wr));
            root.insert("collectionsSource".into(), json!("cloudstorage"));
            let uid = steam_id64_to_account_id(&config.steam_id64);
            if !uid.is_empty() {
                root.insert("collectionsUserId".into(), json!(uid));
            }
        }
        write_result = Some(wr);
    }

    let now = iso_now();
    {
        let root = db.as_object_mut().unwrap();
        if !root.get("suggestedOnce").map(|v| v.is_object()).unwrap_or(false) {
            root.insert("suggestedOnce".into(), json!({}));
        }
        if !root.get("suggestions").map(|v| v.is_object()).unwrap_or(false) {
            root.insert("suggestions".into(), json!({}));
        }
        {
            let sugg = root.get_mut("suggestions").unwrap().as_object_mut().unwrap();
            for op in &ops {
                sugg.remove(&op.appid.to_string());
            }
            for k in &keeps {
                sugg.remove(&k.appid.to_string());
            }
        }
        let once = root.get_mut("suggestedOnce").unwrap().as_object_mut().unwrap();
        for op in &ops {
            once.insert(op.appid.to_string(), json!(now));
        }
        for k in &keeps {
            once.insert(k.appid.to_string(), json!(now));
        }
    }

    let added = ops.iter().filter(|o| o.kind == "add").count();
    let moved = ops.iter().filter(|o| o.kind == "move").count();
    let created_groups: Vec<String> = write_result
        .as_ref()
        .map(|w| w.stats.created.clone())
        .unwrap_or_default();
    let backup_id = write_result
        .as_ref()
        .and_then(|w| w.backup.as_ref())
        .map(|b| b.id.clone())
        .unwrap_or_default();

    let mut parts: Vec<String> = Vec::new();
    if !ops.is_empty() {
        let mut bits: Vec<String> = Vec::new();
        if added > 0 {
            bits.push(format!("{} 款未分组游戏入组", added));
        }
        if moved > 0 {
            bits.push(format!("{} 款换组", moved));
        }
        let created_note = if !created_groups.is_empty() {
            format!("（新建分组：{}）", created_groups.join("、"))
        } else {
            String::new()
        };
        parts.push(format!("已写入 Steam：{}{}", bits.join("、"), created_note));
        let changed = write_result.as_ref().map(|w| w.changed).unwrap_or(false);
        if changed {
            parts.push("原分组已备份，可在「记录与备份」页撤销这次采用".into());
        } else {
            parts.push("分组内容本来一致，无需改动".into());
        }
    }
    if !keeps.is_empty() {
        parts.push(format!("{} 条「保留当前分组」建议已归档", keeps.len()));
    }
    let message = parts.join("；");

    let changes: Vec<Value> = ops
        .iter()
        .map(|op| {
            let from = if !op.live_from_groups.is_empty() {
                op.live_from_groups.clone()
            } else {
                op.from_groups.clone()
            };
            json!({
                "appid": op.appid,
                "name": op.name,
                "type": op.kind,
                "toGroup": op.to_group,
                "fromGroups": from,
            })
        })
        .collect();
    let mut groups_touched: Vec<String> = Vec::new();
    for op in &ops {
        if !groups_touched.contains(&op.to_group) {
            groups_touched.push(op.to_group.clone());
        }
    }
    let entry = json!({
        "id": short_id(),
        "at": now,
        "kind": "suggestions",
        "summary": message,
        "added": added,
        "moved": moved,
        "kept": keeps.len(),
        "groupsTouched": groups_touched,
        "createdGroups": created_groups,
        "backupId": backup_id,
        "changes": changes,
        "localUndo": local_undo,
    });
    {
        let root = db.as_object_mut().unwrap();
        let mut applies = root.get("applies").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        applies.insert(0, entry);
        applies.truncate(30);
        root.insert("applies".into(), Value::Array(applies));
    }
    save_db(data_dir, &db)?;

    Ok(json!({
        "ok": true,
        "state": build_state(data_dir),
        "message": message,
        "summary": {
            "appliedGames": ops.len() + keeps.len(),
            "added": added,
            "moved": moved,
            "kept": keeps.len(),
            "createdGroups": created_groups,
            "backupId": backup_id,
        }
    }))
}

pub async fn apply_suggestions(body: &Value) -> Result<Value, SgError> {
    apply_suggestions_with_dir(&default_data_dir(), body).await
}

/* ---------------- 撤销 ---------------- */

fn touched_appids(entry: &Value) -> HashSet<i64> {
    let mut ids = HashSet::new();
    for c in entry.get("changes").and_then(|v| v.as_array()).into_iter().flatten() {
        if let Some(n) = c.get("appid").and_then(num_value) {
            ids.insert(n);
        }
    }
    for l in entry.get("localUndo").and_then(|v| v.as_array()).into_iter().flatten() {
        if let Some(n) = l.get("appid").and_then(num_value) {
            ids.insert(n);
        }
    }
    ids
}

fn read_backup_managed(backup_root: &Path, backup_id: &str, preserve_names: &[String]) -> Option<Vec<(String, Vec<i64>)>> {
    let b = get_backup(backup_id, backup_root)?;
    let text = fs::read_to_string(b.dir.join(MAIN_FILE)).ok()?;
    let pairs = parse_namespace_pairs(&text).ok()?;
    let preserve: HashSet<String> = preserve_names
        .iter()
        .map(|n| normalize_name(n))
        .filter(|n| !n.is_empty())
        .collect();
    let items = extract_editable_collections(&pairs)
        .into_iter()
        .filter(|c| !preserve.contains(&normalize_name(&c.name)))
        .map(|c| (c.name, c.appids))
        .collect();
    Some(items)
}

fn diff_collections(before: &[(String, Vec<i64>)], after: &[(String, Vec<i64>)]) -> Vec<Value> {
    let membership = |cols: &[(String, Vec<i64>)]| -> HashMap<i64, BTreeSet<String>> {
        let mut m: HashMap<i64, BTreeSet<String>> = HashMap::new();
        for (name, appids) in cols {
            for id in appids {
                m.entry(*id).or_default().insert(name.clone());
            }
        }
        m
    };
    let b_map = membership(before);
    let a_map = membership(after);
    let mut ids: Vec<i64> = b_map.keys().chain(a_map.keys()).copied().collect::<HashSet<_>>().into_iter().collect();
    ids.sort();
    let mut changes = Vec::new();
    for appid in ids {
        let b = b_map.get(&appid).cloned().unwrap_or_default();
        let a = a_map.get(&appid).cloned().unwrap_or_default();
        if b == a {
            continue;
        }
        let added: Vec<String> = a.iter().filter(|n| !b.contains(*n)).cloned().collect();
        let removed: Vec<String> = b.iter().filter(|n| !a.contains(*n)).cloned().collect();
        if added.is_empty() {
            continue;
        }
        for to_group in added {
            changes.push(json!({
                "appid": appid,
                "name": "",
                "type": if removed.is_empty() { "add" } else { "move" },
                "toGroup": to_group,
                "fromGroups": removed.iter().filter(|n| **n != to_group).cloned().collect::<Vec<_>>(),
            }));
        }
    }
    changes
}

fn legacy_changes(
    entry: &Value,
    backup_root: &Path,
    paths: &StoragePaths,
    preserve_names: &[String],
) -> Vec<Value> {
    let backup_id = entry.get("backupId").and_then(|v| v.as_str()).unwrap_or("");
    if backup_id.is_empty() {
        return Vec::new();
    }
    let mut asc: Vec<String> = list_backups(backup_root).into_iter().map(|b| b.id).collect();
    asc.sort();
    let Some(i) = asc.iter().position(|b| b == backup_id) else {
        return Vec::new();
    };
    let Some(before) = read_backup_managed(backup_root, &asc[i], preserve_names) else {
        return Vec::new();
    };
    let after = if i + 1 < asc.len() {
        read_backup_managed(backup_root, &asc[i + 1], preserve_names)
    } else {
        read_managed_collections(paths, preserve_names)
            .ok()
            .map(|(_, m)| m.into_iter().map(|c| (c.name, c.appids)).collect::<Vec<_>>())
    };
    let Some(after) = after else {
        return Vec::new();
    };
    diff_collections(&before, &after)
}

/// 只撤销一次「采用建议」或「按规则重置」。
pub async fn undo_apply_with_dir(data_dir: &Path, body: &Value) -> Result<Value, SgError> {
    if is_job_active() {
        return Err(SgError::new(
            "JOB_BUSY",
            "有任务正在进行（扫描/分析/生成方案），请等它完成后再撤销。",
        ));
    }
    let config = load_config(data_dir);
    if config.steam_id64.trim().is_empty() {
        return Err(SgError::new(
            "NEED_STEAM_ID",
            "还没有填写 SteamID64，无法定位并恢复 Steam 分组。",
        ));
    }
    let preserve_names = config.ignore_collections.clone();
    let mut db = load_db(data_dir);
    let list: Vec<Value> = db.get("applies").and_then(|v| v.as_array()).cloned().unwrap_or_default();

    let apply_id = body.get("applyId").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let backup_id = body.get("backupId").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let hit = if apply_id.is_empty() && backup_id.is_empty() {
        None
    } else {
        list.iter().enumerate().find(|(_, a)| {
            let id_ok = !apply_id.is_empty()
                && a.get("id").and_then(|v| v.as_str()).map(|s| s == apply_id).unwrap_or(false);
            let bid_ok = !backup_id.is_empty()
                && a.get("backupId").and_then(|v| v.as_str()).map(|s| s == backup_id).unwrap_or(false);
            id_ok || bid_ok
        })
    };
    let Some((index, entry_ref)) = hit else {
        return Err(SgError::new(
            "NOT_FOUND",
            "找不到这次写入记录（可能已被清理），请刷新「记录与备份」页后再试。",
        ));
    };
    let mut entry = entry_ref.clone();
    let kind = entry.get("kind").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if kind != "suggestions" && kind != "regroup" {
        return Err(SgError::new(
            "NOT_UNDOABLE",
            "只有「采用建议」与「按规则重置」可以只撤销那一次；「恢复备份」「撤销写入」请用「整体回退到这份备份」。",
        ));
    }
    let already_undone = entry
        .get("undone")
        .map(|v| !v.is_null() && v != &Value::Bool(false))
        .unwrap_or(false);
    if already_undone {
        return Err(SgError::new(
            "ALREADY_UNDONE",
            if kind == "regroup" { "这次重置已经撤销过了。" } else { "这次采用已经撤销过了。" },
        ));
    }

    let newer: Vec<Value> = list.iter().take(index).cloned().collect();
    if kind == "regroup" {
        let newer_steam = newer.iter().any(|a| {
            matches!(
                a.get("kind").and_then(|v| v.as_str()).unwrap_or(""),
                "restore" | "regroup" | "suggestions" | "undo"
            )
        });
        if newer_steam {
            return Err(SgError::new(
                "NOT_UNDOABLE",
                "这次按规则重置之后又做过写入 / 撤销 / 恢复操作，分组已经不是重置后的状态，无法只撤销这一次；请改用「整体回退」。",
            ));
        }
    } else if newer
        .iter()
        .any(|a| matches!(a.get("kind").and_then(|v| v.as_str()).unwrap_or(""), "restore" | "regroup"))
    {
        return Err(SgError::new(
            "NOT_UNDOABLE",
            "这次采用之后又做过「按规则重置」或「恢复备份」，整组已经被重写，无法只撤销那一次；请改用整体回退，或重新生成建议后再处理。",
        ));
    }
    let legacy = kind == "suggestions" && !entry.get("changes").map(|v| v.is_array()).unwrap_or(false);
    if legacy && newer.iter().any(|a| a.get("kind").and_then(|v| v.as_str()).unwrap_or("") != "suggestions") {
        return Err(SgError::new(
            "NOT_UNDOABLE",
            "这条写入记录来自旧版本，且之后还有撤销记录，无法可靠地只撤销这一次；请改用整体回退。",
        ));
    }

    let mut newer_touched: HashSet<i64> = HashSet::new();
    for a in &newer {
        newer_touched.extend(touched_appids(a));
    }

    let paths = cloud_storage_paths(None, Some(&config.steam_id64), None)?;
    let backup_root = backups_root(data_dir);
    let changes: Vec<Value> = if legacy {
        legacy_changes(&entry, &backup_root, &paths, &preserve_names)
    } else {
        entry.get("changes").and_then(|v| v.as_array()).cloned().unwrap_or_default()
    };
    let raw_local_undo = entry.get("localUndo").cloned().unwrap_or(Value::Null);
    let regroup_snapshot: Option<Map<String, Value>> = if kind == "regroup" {
        raw_local_undo.as_object().cloned()
    } else {
        None
    };
    let local_undo: Vec<Value> = raw_local_undo.as_array().cloned().unwrap_or_default();
    if changes.is_empty() && local_undo.is_empty() && regroup_snapshot.is_none() {
        return Err(SgError::new(
            "NOT_UNDOABLE",
            if legacy {
                "这条旧写入记录缺少撤销所需的信息，也没有可用来推断改动的相邻备份；请改用整体回退到这份备份。"
            } else {
                "这次写入没有可撤销的改动。"
            },
        ));
    }

    let (_state, managed) = read_managed_collections(&paths, &preserve_names)?;
    let mut working: Vec<WorkGroup> = managed
        .into_iter()
        .map(|c| WorkGroup {
            id: c.id,
            name: c.name,
            appids: c.appids.into_iter().collect(),
        })
        .collect();
    let mut reverted_ids: Vec<i64> = Vec::new();
    let mut reverted_names: Vec<String> = Vec::new();
    let mut reverted_to_groups: Vec<String> = Vec::new();
    let mut skipped_names: Vec<String> = Vec::new();
    let mut skipped_ids: Vec<i64> = Vec::new();
    let mut restored_groups: Vec<String> = Vec::new();

    for ch in changes.iter().rev() {
        let appid = ch.get("appid").and_then(num_value).unwrap_or(0);
        let name = ch.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if newer_touched.contains(&appid) {
            skipped_ids.push(appid);
            skipped_names.push(name);
            continue;
        }
        let ctype = ch.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let to_group = ch.get("toGroup").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let from_groups: Vec<String> = ch
            .get("fromGroups")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default();
        if ctype == "remove" || to_group.is_empty() {
            let mut touched = false;
            for from in &from_groups {
                if from.is_empty() {
                    continue;
                }
                let idx = match working.iter().position(|c| &c.name == from) {
                    Some(i) => i,
                    None => {
                        working.push(WorkGroup {
                            id: String::new(),
                            name: from.clone(),
                            appids: BTreeSet::new(),
                        });
                        working.len() - 1
                    }
                };
                if working[idx].appids.insert(appid) {
                    if !restored_groups.contains(from) {
                        restored_groups.push(from.clone());
                    }
                    touched = true;
                }
            }
            if touched {
                reverted_ids.push(appid);
                reverted_names.push(name);
                reverted_to_groups.push(String::new());
            }
            continue;
        }
        let Some(tidx) = working.iter().position(|c| c.name == to_group) else {
            skipped_ids.push(appid);
            skipped_names.push(name);
            continue;
        };
        if !working[tidx].appids.contains(&appid) {
            skipped_ids.push(appid);
            skipped_names.push(name);
            continue;
        }
        working[tidx].appids.remove(&appid);
        for from in &from_groups {
            if from.is_empty() || from == &to_group {
                continue;
            }
            let idx = match working.iter().position(|c| &c.name == from) {
                Some(i) => i,
                None => {
                    working.push(WorkGroup {
                        id: String::new(),
                        name: from.clone(),
                        appids: BTreeSet::new(),
                    });
                    working.len() - 1
                }
            };
            working[idx].appids.insert(appid);
            if !restored_groups.contains(from) {
                restored_groups.push(from.clone());
            }
        }
        reverted_ids.push(appid);
        reverted_names.push(name);
        reverted_to_groups.push(to_group);
    }

    let mut removed_groups: Vec<String> = Vec::new();
    for gname in entry
        .get("createdGroups")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
    {
        if let Some(pos) = working.iter().position(|c| c.name == gname && c.appids.is_empty()) {
            working.remove(pos);
            removed_groups.push(gname.to_string());
        }
    }

    let mut write_result: Option<WriteResult> = None;
    if !reverted_ids.is_empty() || !removed_groups.is_empty() {
        let desired: Vec<DesiredCollection> = working
            .iter()
            .map(|c| DesiredCollection {
                id: if c.id.is_empty() { None } else { Some(c.id.clone()) },
                name: c.name.clone(),
                appids: c.appids.iter().copied().collect(),
            })
            .collect();
        let reason = if kind == "regroup" {
            format!("撤销按规则重置：{} 款游戏恢复重置前的分组", reverted_ids.len())
        } else if reverted_ids.len() == 1 && !reverted_names[0].is_empty() {
            format!("撤销采用：《{}》移出「{}」", reverted_names[0], reverted_to_groups[0])
        } else {
            format!("撤销采用：{} 款游戏移回原分组", reverted_ids.len())
        };
        let wr = write_steam_collections(&WriteOptions {
            paths: paths.clone(),
            desired,
            preserve_names: preserve_names.clone(),
            reason,
            backup_root: backup_root.clone(),
            require_closed: true,
            now_seconds: None,
        })?;
        if let Some(root) = db.as_object_mut() {
            root.insert("groups".into(), collections_to_db_groups(&wr));
            root.insert("collectionsSource".into(), json!("cloudstorage"));
            let uid = steam_id64_to_account_id(&config.steam_id64);
            if !uid.is_empty() {
                root.insert("collectionsUserId".into(), json!(uid));
            }
        }
        write_result = Some(wr);
    }

    let now = iso_now();
    let reverted_set: HashSet<i64> = reverted_ids.iter().copied().collect();
    let mut restored_local: Vec<i64> = Vec::new();
    {
        let root = db.as_object_mut().unwrap();
        for key in ["suggestions", "suggestedOnce"] {
            if !root.get(key).map(|v| v.is_object()).unwrap_or(false) {
                root.insert(key.into(), json!({}));
            }
        }
    }
    match kind.as_str() {
        "regroup" => {
            let (sugg, once, profiles) = match &regroup_snapshot {
                Some(s) => (
                    s.get("suggestions").and_then(|v| v.as_object()).cloned().unwrap_or_default(),
                    s.get("suggestedOnce").and_then(|v| v.as_object()).cloned().unwrap_or_default(),
                    s.get("groupProfiles").and_then(|v| v.as_object()).cloned().unwrap_or_default(),
                ),
                None => (Map::new(), Map::new(), Map::new()),
            };
            let root = db.as_object_mut().unwrap();
            root.insert("suggestions".into(), Value::Object(sugg));
            root.insert("suggestedOnce".into(), Value::Object(once));
            root.insert("groupProfiles".into(), Value::Object(profiles));
        }
        _ if legacy => {
            let root = db.as_object_mut().unwrap();
            let once = root.get_mut("suggestedOnce").unwrap().as_object_mut().unwrap();
            for appid in &reverted_ids {
                if newer_touched.contains(appid) {
                    continue;
                }
                once.remove(&appid.to_string());
                restored_local.push(*appid);
            }
        }
        _ => {
            let root = db.as_object_mut().unwrap();
            let mut sugg: Map<String, Value> = root
                .remove("suggestions")
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            let mut once: Map<String, Value> = root
                .remove("suggestedOnce")
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            for lu in &local_undo {
                let Some(appid) = lu.get("appid").and_then(num_value) else { continue };
                if newer_touched.contains(&appid) {
                    continue;
                }
                let lkind = lu.get("kind").and_then(|v| v.as_str()).unwrap_or("keep");
                if lkind != "keep" && !reverted_set.contains(&appid) {
                    continue;
                }
                let key = appid.to_string();
                match lu.get("prevSuggestedOnce") {
                    None | Some(Value::Null) => {
                        once.remove(&key);
                    }
                    Some(v) => {
                        once.insert(key.clone(), v.clone());
                    }
                }
                match lu.get("suggestion") {
                    Some(s) if !s.is_null() => {
                        sugg.insert(key, s.clone());
                    }
                    _ => {
                        sugg.remove(&key);
                    }
                }
                restored_local.push(appid);
            }
            root.insert("suggestions".into(), Value::Object(sugg));
            root.insert("suggestedOnce".into(), Value::Object(once));
        }
    }

    let undo_id = short_id();
    let mut parts: Vec<String> = Vec::new();
    if kind == "regroup" {
        if !reverted_ids.is_empty() {
            parts.push(format!("已撤销这次按规则重置：{} 款游戏恢复重置前的分组", reverted_ids.len()));
            if !removed_groups.is_empty() {
                parts.push(format!("空掉的临时分组已删除：{}", removed_groups.join("、")));
            }
        } else {
            parts.push("已撤销这次按规则重置：Steam 分组无需改动".into());
        }
        if regroup_snapshot.is_some() {
            parts.push("本地建议、待确认记录与分组描述已还原".into());
        }
        if !skipped_ids.is_empty() {
            parts.push(format!(
                "{} 款因之后的操作已改动而跳过：{}",
                skipped_ids.len(),
                skipped_names
                    .iter()
                    .enumerate()
                    .map(|(i, n)| if n.is_empty() { format!("#{}", skipped_ids[i]) } else { n.clone() })
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
    } else if !reverted_ids.is_empty() {
        let mut to_names: Vec<String> = Vec::new();
        for t in &reverted_to_groups {
            if t.is_empty() {
                continue;
            }
            let s = format!("「{}」", t);
            if !to_names.contains(&s) {
                to_names.push(s);
            }
        }
        let join = if to_names.len() > 2 {
            format!("{}等", to_names[..2].join(""))
        } else {
            to_names.concat()
        };
        let restored = if !restored_groups.is_empty() {
            format!("（恢复分组：{}）", restored_groups.join("、"))
        } else {
            String::new()
        };
        parts.push(format!(
            "已撤销这次采用：{} 款移出{}并恢复原分组{}",
            reverted_ids.len(),
            join,
            restored
        ));
        if !removed_groups.is_empty() {
            parts.push(format!("空掉的临时分组已删除：{}", removed_groups.join("、")));
        }
    } else if changes.is_empty() {
        parts.push("已撤销：这次只归档了「保留当前分组」建议，Steam 未改动".into());
    }
    if kind != "regroup" && !skipped_ids.is_empty() {
        parts.push(format!(
            "{} 款因之后的操作已改动而跳过：{}",
            skipped_ids.len(),
            skipped_names
                .iter()
                .enumerate()
                .map(|(i, n)| if n.is_empty() { format!("#{}", skipped_ids[i]) } else { n.clone() })
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if !restored_local.is_empty() {
        parts.push(if legacy {
            format!("{} 款旧记录没有保存原建议文本，已放回待办（可重新生成建议）", restored_local.len())
        } else {
            format!("{} 款对应建议已回到待办", restored_local.len())
        });
    }
    if let Some(w) = &write_result {
        if !w.changed && !reverted_ids.is_empty() {
            parts.push("Steam 分组已经与撤销后的状态一致，无需改动".into());
        } else if let Some(b) = &w.backup {
            parts.push(format!("撤销前的分组已备份（{}）", b.id));
        }
    }
    let summary = if parts.is_empty() {
        if kind == "regroup" { "已撤销这次按规则重置".into() } else { "已撤销这次采用".into() }
    } else {
        parts.join("；")
    };

    let backup_id_new = write_result
        .as_ref()
        .and_then(|w| w.backup.as_ref())
        .map(|b| b.id.clone())
        .unwrap_or_default();
    let entry_id = entry.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    {
        let eo = entry.as_object_mut().unwrap();
        eo.insert(
            "undone".into(),
            json!({
                "at": now,
                "undoId": undo_id,
                "reverted": reverted_ids,
                "skipped": skipped_ids,
            }),
        );
    }
    let mut new_list: Vec<Value> = list.clone();
    if index < new_list.len() {
        new_list[index] = entry;
    }
    let undo_entry = json!({
        "id": undo_id,
        "at": now,
        "kind": "undo",
        "summary": summary,
        "undoneApplyId": entry_id,
        "backupId": backup_id_new,
        "reverted": reverted_ids.len(),
        "skipped": skipped_ids.len(),
    });
    new_list.insert(0, undo_entry);
    new_list.truncate(30);
    {
        let root = db.as_object_mut().unwrap();
        root.insert("applies".into(), Value::Array(new_list));
    }
    save_db(data_dir, &db)?;

    Ok(json!({
        "ok": true,
        "state": build_state(data_dir),
        "message": summary,
        "summary": {
            "applyId": entry_id,
            "undoId": undo_id,
            "reverted": reverted_ids,
            "skipped": skipped_ids,
            "removedGroups": removed_groups,
            "backupId": backup_id_new,
        }
    }))
}

pub async fn undo_apply(body: &Value) -> Result<Value, SgError> {
    undo_apply_with_dir(&default_data_dir(), body).await
}

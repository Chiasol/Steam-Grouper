//! 扫描任务与待办操作（对应 Node 版 scan.js）：读取分组/库存/家庭库 → 补资料 → 生成建议 → 分类描述 → 落盘。

use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

use crate::app::data_dir as default_data_dir;
use crate::appnames::ensure_removed_names;
use crate::config::{
    engine_signature, load_config, load_db, save_db,
};
use crate::error::SgError;
use crate::family::load_family_for_scan;
use crate::jobs::{run_job_result, IfBusy, JobHandle};
use crate::metadata::ensure_metas;
use crate::overview::{analysis_sig, describe_groups_job, member_sig};
use crate::planner::{collection_signature, compute_pending, Group, OwnedGame, PendingGame};
use crate::state::build_state;
use crate::steam::{fetch_owned_games, read_steam_collections};
use crate::steam_write::is_steam_running;
use crate::suggest::{generate_suggestions, meta_order_for};
use crate::llm::GamePrompt;
use crate::util::{iso_now, random_bytes};

pub fn start_scan(force: bool) -> Result<Value, SgError> {
    run_job_result("scan", IfBusy::Reuse, move |job| async move {
        job.update("start", 1.0, "准备扫描…");
        perform_scan(&job, force).await?;
        Ok(Some("扫描完成".to_string()))
    })
}

fn new_run_id() -> String {
    random_bytes(4).iter().map(|b| format!("{:02x}", b)).collect::<String>().chars().take(8).collect()
}

fn game_prompt_from(c: &PendingGame, db: &Value) -> GamePrompt {
    let m = db
        .get("metaCache")
        .and_then(|cache| cache.get(c.appid.to_string()))
        .and_then(|v| v.as_object())
        .filter(|m| !m.get("failed").and_then(|f| f.as_bool()).unwrap_or(false));
    let arr = |key: &str| -> Vec<String> {
        m.and_then(|m| m.get(key))
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|s| s.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default()
    };
    GamePrompt {
        appid: c.appid,
        name: c.name.clone(),
        playtime: c.playtime,
        mode: c.mode.clone(),
        current_groups: c.current_groups.clone(),
        genres: arr("genres"),
        tags: arr("tags"),
        desc: m
            .and_then(|m| m.get("desc"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
    }
}

fn owned_map_of(owned: &[OwnedGame]) -> HashMap<i64, OwnedGame> {
    owned.iter().map(|g| (g.appid, g.clone())).collect()
}

async fn perform_scan(job: &JobHandle, force: bool) -> Result<(), SgError> {
    job.throw_if_cancelled()?;
    let data_dir = default_data_dir();
    let config = load_config(&data_dir);

    job.update("check", 3.0, "检查 Steam 是否正在运行…");
    if std::env::var("SG_ALLOW_STEAM_RUNNING").ok().as_deref() != Some("1") && is_steam_running() {
        return Err(SgError::new(
            "STEAM_RUNNING",
            "Steam 正在运行。请先从系统托盘完全退出 Steam，再点「重新检查」。",
        ));
    }
    if config.steam_id64.is_empty() {
        return Err(SgError::new(
            "NEED_STEAM_ID",
            "还没有填写 SteamID64，请先到「设置」里填写并测试连接。",
        ));
    }
    if config.steam_api_key.is_empty() {
        return Err(SgError::new(
            "NEED_STEAM_KEY",
            "还没有填写 Steam Web API Key，请先到「设置」里填写。",
        ));
    }
    if config.engine == "llm" && (config.llm.base_url.trim().is_empty() || config.llm.model.trim().is_empty()) {
        return Err(SgError::new(
            "NEED_LLM",
            "大模型配置不完整（缺少接口地址或模型名称）。请到「设置」里补全，或把引擎改为「标签规则」。",
        ));
    }

    job.update("leveldb", 10.0, "读取 Steam 本地分组数据（只读）…");
    let restored = read_steam_collections(&config.steam_id64).await?;
    let ignored: HashSet<String> = config.ignore_collections.iter().map(|s| s.trim().to_string()).collect();
    let groups: Vec<Group> = restored
        .collections
        .iter()
        .filter(|c| !ignored.contains(c.name.trim()))
        .map(|c| Group {
            name: c.name.clone(),
            appids: c.appids.clone(),
        })
        .collect();

    job.update("owned", 20.0, "从 Steam 读取拥有的游戏与时长…");
    let owned = fetch_owned_games(&config.steam_api_key, &config.steam_id64).await?;

    job.update("family", 26.0, "读取 Steam 家庭共享库…");
    let mut db = load_db(&data_dir);
    let owned_ids: HashSet<i64> = owned.iter().map(|g| g.appid).collect();
    let fam = load_family_for_scan(&config, &mut db, &owned_ids).await;

    job.throw_if_cancelled()?;
    job.update("plan", 35.0, "比对库存与现有分组…");
    let mut games_map: Map<String, Value> = Map::new();
    for g in &owned {
        games_map.insert(
            g.appid.to_string(),
            json!({ "name": g.name, "playtime": g.playtime }),
        );
    }
    for g in &fam.apps {
        let key = g.appid.to_string();
        if !games_map.contains_key(&key) {
            games_map.insert(
                key,
                json!({ "name": g.name, "playtime": g.playtime, "family": true }),
            );
        }
    }
    if let Some(root) = db.as_object_mut() {
        root.insert("games".into(), Value::Object(games_map.clone()));
        root.insert(
            "groups".into(),
            Value::Array(
                groups
                    .iter()
                    .map(|g| json!({ "name": g.name, "appids": g.appids }))
                    .collect(),
            ),
        );
    }

    // 分组里仍残留、但已不在账户库存的 appid：补名称缓存（不参与建议与统计）
    let mut removed_ids: Vec<i64> = Vec::new();
    let mut seen_removed: HashSet<i64> = HashSet::new();
    for g in &groups {
        for id in &g.appids {
            if seen_removed.insert(*id) && !games_map.contains_key(&id.to_string()) {
                removed_ids.push(*id);
            }
        }
    }
    if !removed_ids.is_empty() {
        job.update("names", 31.0, "解析已移除/失效残留条目的名称…");
        ensure_removed_names(&mut db, &removed_ids).await;
    }

    // 自有 + 家庭共享一起参与分组建议
    let mut library: Vec<OwnedGame> = Vec::new();
    for (id, g) in games_map.iter() {
        let Ok(appid) = id.parse::<i64>() else { continue };
        library.push(OwnedGame {
            appid,
            name: g.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            playtime: g.get("playtime").and_then(|v| v.as_i64()).unwrap_or(0),
            family: g.get("family").and_then(|v| v.as_bool()).unwrap_or(false),
        });
    }
    let family_count = library.iter().filter(|g| g.family).count();
    let owned_map = owned_map_of(&library);
    let empty_map = Map::new();
    let suggested_once = db.get("suggestedOnce").and_then(|v| v.as_object()).unwrap_or(&empty_map).clone();
    let ignored_games = db.get("ignoredGames").and_then(|v| v.as_object()).unwrap_or(&empty_map).clone();
    let plan = compute_pending(
        &library,
        &groups,
        &suggested_once,
        &config.ignore_collections,
        &ignored_games,
        config.scan.grouped_per_run,
    );

    // 分组画像：清理已不存在的组；成员/预期变化后旧分析作废
    let view_appids: HashMap<String, Vec<i64>> = plan
        .group_views
        .iter()
        .map(|g| (g.name.clone(), g.appids.clone()))
        .collect();
    if let Some(profiles) = db.get_mut("groupProfiles").and_then(|v| v.as_object_mut()) {
        let keys: Vec<String> = profiles.keys().cloned().collect();
        for key in keys {
            let Some(ids) = view_appids.get(&key) else {
                profiles.remove(&key);
                continue;
            };
            if let Some(prof) = profiles.get_mut(&key).and_then(|p| p.as_object_mut()) {
                let has_analysis = prof.get("analysis").map(|a| a.is_object()).unwrap_or(false);
                if has_analysis {
                    let expectation = prof.get("expectation").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let sig_now = analysis_sig(&member_sig(ids), &expectation);
                    let old = prof
                        .get("analysis")
                        .and_then(|a| a.get("sig"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if old != sig_now {
                        prof.remove("analysis");
                    }
                }
            }
        }
    }

    job.throw_if_cancelled()?;
    let engine_sig = engine_signature(&config);
    let group_names: Vec<String> = plan.group_views.iter().map(|g| g.name.clone()).collect();
    let sig = collection_signature(&group_names, &engine_sig);
    let mut candidates: Vec<PendingGame> = plan.new_games.clone();
    candidates.extend(plan.grouped_this_run.iter().cloned());

    let suggestions_map = db.get("suggestions").and_then(|v| v.as_object()).cloned().unwrap_or_default();
    let mut to_generate: Vec<PendingGame> = Vec::new();
    let mut reused = 0usize;
    for c in &candidates {
        let existing = suggestions_map.get(&c.appid.to_string());
        let valid = !force
            && existing
                .map(|e| {
                    e.get("mode").and_then(|v| v.as_str()) == Some(c.mode.as_str())
                        && e.get("sig").and_then(|v| v.as_str()) == Some(sig.as_str())
                        && e.get("group").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false)
                })
                .unwrap_or(false);
        if valid {
            reused += 1;
        } else {
            to_generate.push(c.clone());
        }
    }

    let mut meta_used = 0u32;
    let mut meta_truncated = false;
    let prompts: Vec<GamePrompt> = to_generate.iter().map(|c| game_prompt_from(c, &db)).collect();
    let meta_order = meta_order_for(&prompts, &config, &plan.group_views, &owned_map);
    if !meta_order.is_empty() {
        job.update("meta", 42.0, "补全游戏资料（商店类型/标签）…");
        let budget = config.scan.meta_per_run;
        let j2 = job.clone();
        let r = ensure_metas(&meta_order, &mut db, budget, Some(job), move |used, total| {
            let pct = 42.0 + (used as f64 / total.max(1) as f64) * 28.0;
            j2.update(
                "meta",
                pct,
                &format!("补全游戏资料（本轮 {}/{}，已缓存的不计）…", used, total),
            );
        })
        .await?;
        meta_used = r.used;
        meta_truncated = r.truncated;
    }

    job.throw_if_cancelled()?;
    job.update("suggest", 72.0, "生成分组建议…");
    let prompts: Vec<GamePrompt> = to_generate.iter().map(|c| game_prompt_from(c, &db)).collect();
    let engine_label = if config.engine == "llm" { "大模型" } else { "标签规则" };
    let j3 = job.clone();
    let (results, errors) = generate_suggestions(
        &config,
        &db,
        &prompts,
        &plan.group_views,
        &owned_map,
        Some(job.cancel_receiver()),
        move |i, n, _batch_len| {
            let total = n.max(1);
            let pct = 72.0 + ((i + 1).min(total) as f64 / total as f64) * 22.0;
            j3.update(
                "suggest",
                pct,
                &format!(
                    "正在用{}生成建议（第 {}/{} 批）…",
                    engine_label,
                    (i + 1).min(total),
                    total
                ),
            );
        },
    )
    .await?;

    job.throw_if_cancelled()?;
    let now = iso_now();
    let mut generated = 0usize;
    let mut failed = 0usize;
    let mut suggestions_new = db.get("suggestions").and_then(|v| v.as_object()).cloned().unwrap_or_default();
    let mut suggested_once_new = db.get("suggestedOnce").and_then(|v| v.as_object()).cloned().unwrap_or_default();
    for c in &to_generate {
        let Some(r) = results.get(&c.appid) else {
            failed += 1;
            continue;
        };
        suggestions_new.insert(
            c.appid.to_string(),
            json!({
                "appid": c.appid,
                "name": c.name,
                "mode": c.mode,
                "group": r.group,
                "isNewGroup": r.is_new_group,
                "confidence": if r.confidence.is_empty() { "low" } else { &r.confidence },
                "reason": r.reason,
                "engine": if r.engine.is_empty() { &config.engine } else { &r.engine },
                "sig": sig,
                "createdAt": now,
                "source": "generated",
            }),
        );
        if !r.group.is_empty() && c.mode == "new" {
            suggested_once_new.insert(c.appid.to_string(), json!(now));
        }
        generated += 1;
    }

    // 清理已不在库存 / 已忽略的记录
    let in_games = |k: &String| games_map.contains_key(k);
    let ignored_keys: HashSet<String> = ignored_games.keys().cloned().collect();
    for k in suggestions_new.keys().cloned().collect::<Vec<_>>() {
        if !in_games(&k) || ignored_keys.contains(&k) {
            suggestions_new.remove(&k);
        }
    }
    for k in suggested_once_new.keys().cloned().collect::<Vec<_>>() {
        if !in_games(&k) || ignored_keys.contains(&k) {
            suggested_once_new.remove(&k);
        }
    }

    // 先落盘本轮扫描结果（检查点）
    let mut notes: Vec<String> = Vec::new();
    notes.extend(errors.iter().cloned());
    notes.extend(fam.notes.iter().cloned());
    if failed > 0 {
        notes.push(format!(
            "{} 款游戏没有拿到建议（引擎未返回对应 appid），下次扫描会重试",
            failed
        ));
    }
    if meta_truncated {
        notes.push(format!(
            "本轮资料补全额度（{}）已用完，剩余游戏下次扫描继续补全",
            config.scan.meta_per_run
        ));
    }
    let run = json!({
        "id": new_run_id(),
        "at": now,
        "engine": config.engine,
        "owned": library.len(),
        "familyCount": family_count,
        "newCount": plan.new_games.len(),
        "groupedSuggested": plan.grouped_this_run.len(),
        "groupedDeferred": plan.deferred.len(),
        "generated": generated,
        "reused": reused,
        "failed": failed,
        "metaUsed": meta_used,
        "notes": notes,
    });
    if let Some(root) = db.as_object_mut() {
        root.insert("suggestions".into(), Value::Object(suggestions_new));
        root.insert("suggestedOnce".into(), Value::Object(suggested_once_new));
        root.insert("warnings".into(), json!(notes));
        root.insert("lastScanAt".into(), json!(now));
        root.insert("collectionsUserId".into(), json!(restored.chosen_uid));
        root.insert("collectionsSource".into(), json!(restored.source));
        let mut runs = root.get("runs").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        runs.push(run);
        let start = runs.len().saturating_sub(40);
        root.insert("runs".into(), Value::Array(runs[start..].to_vec()));
    }
    save_db(&data_dir, &db)?;

    // 分类描述：随扫描补齐缺失或成员变动的分组描述；复用剩余资料抓取额度
    job.throw_if_cancelled()?;
    let remaining_budget = config.scan.meta_per_run.saturating_sub(meta_used);
    let mut desc_msg = String::new();
    let mut desc_error = String::new();
    let mut desc_meta_used = 0u32;
    let mut desc_meta_truncated = false;
    match describe_groups_job(
        job,
        &data_dir,
        &mut db,
        &config,
        None,
        false,
        false,
        Some(remaining_budget),
    )
    .await
    {
        Ok(out) => {
            desc_msg = out.message;
            desc_meta_used = out.meta_used;
            desc_meta_truncated = out.meta_truncated;
        }
        Err(e) => {
            if e.code == "CANCELLED" || job.is_cancelled() {
                return Err(e);
            }
            desc_error = e.message;
        }
    }
    job.throw_if_cancelled()?;

    if desc_meta_used > 0 {
        meta_used += desc_meta_used;
        if let Some(last_run) = db
            .get_mut("runs")
            .and_then(|v| v.as_array_mut())
            .and_then(|arr| arr.last_mut())
            .and_then(|r| r.as_object_mut())
        {
            last_run.insert("metaUsed".into(), json!(meta_used));
        }
    }
    if desc_meta_truncated && !meta_truncated {
        notes.push(format!(
            "本轮资料补全额度（{}）已用完，剩余游戏下次扫描继续补全",
            config.scan.meta_per_run
        ));
    }
    if !desc_error.is_empty() {
        notes.push(format!("分组分类描述生成失败：{}", desc_error));
    } else if !desc_msg.is_empty() && !desc_msg.contains("都是最新") {
        notes.push(desc_msg);
    }
    if let Some(root) = db.as_object_mut() {
        root.insert("warnings".into(), json!(notes));
    }
    save_db(&data_dir, &db)?;
    job.set_state(build_state(&data_dir));
    Ok(())
}

/// 对单款游戏重新生成建议。
pub async fn resuggest_appid(appid: i64) -> Result<Value, SgError> {
    if appid <= 0 {
        return Err(SgError::new("USER_ERROR", "appid 不正确"));
    }
    let data_dir = default_data_dir();
    let config = load_config(&data_dir);
    let mut db = load_db(&data_dir);
    let Some(game) = db.get("games").and_then(|g| g.get(appid.to_string())).cloned() else {
        return Err(SgError::new("USER_ERROR", "库存里没有这款游戏，请先完整扫描一次。"));
    };
    if db
        .get("ignoredGames")
        .and_then(|g| g.get(appid.to_string()))
        .map(|v| !v.is_null())
        .unwrap_or(false)
    {
        return Err(SgError::new(
            "IGNORED",
            "这款游戏已被忽略，不再生成建议；如需重新生成，请先到「设置 → 已忽略的游戏」取消忽略。",
        ));
    }
    let empty_map = Map::new();
    let mut owned: Vec<OwnedGame> = Vec::new();
    if let Some(games) = db.get("games").and_then(|v| v.as_object()) {
        for (id, g) in games {
            let Ok(aid) = id.parse::<i64>() else { continue };
            owned.push(OwnedGame {
                appid: aid,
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
                    Some(Group {
                        name: g.get("name").and_then(|v| v.as_str())?.to_string(),
                        appids: g
                            .get("appids")
                            .and_then(|v| v.as_array())
                            .map(|a| a.iter().filter_map(|x| x.as_i64()).collect())
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let ignored_games = db.get("ignoredGames").and_then(|v| v.as_object()).unwrap_or(&empty_map).clone();
    let plan = compute_pending(
        &owned,
        &groups,
        &empty_map,
        &config.ignore_collections,
        &ignored_games,
        1_000_000,
    );
    let owned_map = owned_map_of(&owned);
    let current_groups = plan.membership.get(&appid).cloned().unwrap_or_default();
    let mode = if current_groups.is_empty() { "new" } else { "grouped" };
    let candidate = GamePrompt {
        appid,
        name: game.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        playtime: game.get("playtime").and_then(|v| v.as_i64()).unwrap_or(0),
        mode: mode.into(),
        current_groups: current_groups.clone(),
        genres: Vec::new(),
        tags: Vec::new(),
        desc: String::new(),
    };

    let order = meta_order_for(&[candidate.clone()], &config, &plan.group_views, &owned_map);
    if let Some(cache) = db.get_mut("metaCache").and_then(|v| v.as_object_mut()) {
        for id in &order {
            let failed = cache
                .get(&id.to_string())
                .and_then(|m| m.get("failed"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if failed {
                cache.remove(&id.to_string());
            }
        }
    }
    let need: usize = order
        .iter()
        .filter(|id| {
            let cached = db.get("metaCache").and_then(|c| c.get(id.to_string())).cloned();
            !crate::metadata::meta_is_fresh(cached.as_ref())
        })
        .count();
    if need > 0 {
        let budget = (need as u32).max(12);
        ensure_metas(&order, &mut db, budget, None, |_, _| {}).await?;
    }

    let prompt = game_prompt_from(
        &PendingGame {
            appid,
            name: candidate.name.clone(),
            playtime: candidate.playtime,
            family: game.get("family").and_then(|v| v.as_bool()).unwrap_or(false),
            mode: candidate.mode.clone(),
            current_groups: candidate.current_groups.clone(),
        },
        &db,
    );
    let (results, errors) = generate_suggestions(
        &config,
        &db,
        &[prompt],
        &plan.group_views,
        &owned_map,
        None,
        |_, _, _| {},
    )
    .await?;
    let Some(r) = results.get(&appid) else {
        return Err(SgError::new(
            "NO_RESULT",
            errors
                .first()
                .cloned()
                .unwrap_or_else(|| "没有拿到建议，请检查大模型设置后重试。".into()),
        ));
    };
    let now = iso_now();
    let sig = collection_signature(
        &plan.group_views.iter().map(|g| g.name.clone()).collect::<Vec<_>>(),
        &engine_signature(&config),
    );
    if let Some(root) = db.as_object_mut() {
        if !root.get("suggestions").map(|v| v.is_object()).unwrap_or(false) {
            root.insert("suggestions".into(), json!({}));
        }
        if let Some(map) = root.get_mut("suggestions").and_then(|v| v.as_object_mut()) {
            map.insert(
                appid.to_string(),
                json!({
                    "appid": appid,
                    "name": candidate.name,
                    "mode": mode,
                    "group": r.group,
                    "isNewGroup": r.is_new_group,
                    "confidence": if r.confidence.is_empty() { "low" } else { &r.confidence },
                    "reason": r.reason,
                    "engine": if r.engine.is_empty() { &config.engine } else { &r.engine },
                    "sig": sig,
                    "createdAt": now,
                    "source": "generated",
                }),
            );
        }
        if !r.group.is_empty() && mode == "new" {
            if !root.get("suggestedOnce").map(|v| v.is_object()).unwrap_or(false) {
                root.insert("suggestedOnce".into(), json!({}));
            }
            if let Some(map) = root.get_mut("suggestedOnce").and_then(|v| v.as_object_mut()) {
                map.insert(appid.to_string(), json!(now));
            }
        }
    }
    save_db(&data_dir, &db)?;
    Ok(build_state(&data_dir))
}

/// 「待确认」里点「归档」。
pub fn ack_appid(appid: i64) -> Result<Value, SgError> {
    if appid <= 0 {
        return Err(SgError::new("USER_ERROR", "appid 不正确"));
    }
    let data_dir = default_data_dir();
    let mut db = load_db(&data_dir);
    if db.get("games").and_then(|g| g.get(appid.to_string())).is_none() {
        return Err(SgError::new("USER_ERROR", "库存里没有这款游戏，请先完整扫描一次。"));
    }
    if let Some(map) = db.get_mut("suggestedOnce").and_then(|v| v.as_object_mut()) {
        map.insert(appid.to_string(), json!(iso_now()));
    }
    save_db(&data_dir, &db)?;
    Ok(build_state(&data_dir))
}

/// 忽略一款游戏。
pub fn ignore_appid(appid: i64) -> Result<Value, SgError> {
    if appid <= 0 {
        return Err(SgError::new("USER_ERROR", "appid 不正确"));
    }
    let data_dir = default_data_dir();
    let mut db = load_db(&data_dir);
    let Some(game) = db.get("games").and_then(|g| g.get(appid.to_string())).cloned() else {
        return Err(SgError::new("USER_ERROR", "库存里没有这款游戏，请先完整扫描一次。"));
    };
    let entry = json!({
        "appid": appid,
        "name": game.get("name").and_then(|v| v.as_str()).unwrap_or(""),
        "playtime": game.get("playtime").and_then(|v| v.as_i64()).unwrap_or(0),
        "at": iso_now(),
    });
    let root = db.as_object_mut().unwrap();
    if !root.get("ignoredGames").map(|v| v.is_object()).unwrap_or(false) {
        root.insert("ignoredGames".into(), json!({}));
    }
    root.get_mut("ignoredGames")
        .and_then(|v| v.as_object_mut())
        .unwrap()
        .insert(appid.to_string(), entry);
    if let Some(map) = root.get_mut("suggestions").and_then(|v| v.as_object_mut()) {
        map.remove(&appid.to_string());
    }
    if let Some(map) = root.get_mut("suggestedOnce").and_then(|v| v.as_object_mut()) {
        map.remove(&appid.to_string());
    }
    save_db(&data_dir, &db)?;
    Ok(build_state(&data_dir))
}

/// 取消忽略。
pub fn unignore_appid(appid: i64) -> Result<Value, SgError> {
    if appid <= 0 {
        return Err(SgError::new("USER_ERROR", "appid 不正确"));
    }
    let data_dir = default_data_dir();
    let mut db = load_db(&data_dir);
    let mut changed = false;
    if let Some(map) = db.get_mut("ignoredGames").and_then(|v| v.as_object_mut()) {
        changed = map.remove(&appid.to_string()).is_some();
    }
    if changed {
        save_db(&data_dir, &db)?;
    }
    Ok(build_state(&data_dir))
}

/// 重置待办（对应 /api/reset：scope = grouped | all）。
pub fn reset_db(scope: &str) -> Result<Value, SgError> {
    let data_dir = default_data_dir();
    let mut db = load_db(&data_dir);
    let root = db.as_object_mut().unwrap();
    match scope {
        "grouped" => {
            root.insert("suggestedOnce".into(), json!({}));
            if let Some(sugg) = root.get_mut("suggestions").and_then(|v| v.as_object_mut()) {
                let doomed: Vec<String> = sugg
                    .iter()
                    .filter(|(_, s)| s.get("mode").and_then(|m| m.as_str()) == Some("grouped"))
                    .map(|(k, _)| k.clone())
                    .collect();
                for k in doomed {
                    sugg.remove(&k);
                }
            }
        }
        "all" => {
            for k in ["suggestions", "suggestedOnce"] {
                root.insert(k.into(), json!({}));
            }
            root.insert("runs".into(), json!([]));
            root.insert("warnings".into(), json!([]));
        }
        _ => return Err(SgError::new("USER_ERROR", "未知的重置范围")),
    }
    save_db(&data_dir, &db)?;
    Ok(build_state(&data_dir))
}

/// 供 main 启动任务时构造 closure 使用。
pub fn spawn_scan(force: bool) -> Result<Value, SgError> {
    start_scan(force)
}

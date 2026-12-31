//! 批量生成分组建议（对应 Node 版 suggest-runner.js）：分批调用大模型、复核懒保留、修正新组名。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::Value;
use tokio::sync::watch;

use crate::config::Config;
use crate::error::SgError;
use crate::llm::{
    call_llm, is_lazy_keep, parse_suggestion_payload, rules_suggest, GamePrompt, GroupExample,
    GroupPrompt, RuleGroup, RuleMeta, Suggestion,
};
use crate::metadata::meta_of;
use crate::naming::{analyze_naming_style, naming_issue, GroupNameAllocator};
use crate::planner::{cmp_name, GroupView, OwnedGame};

pub const CORRECTION_NOTE: &str = "上一轮把下列游戏以「与现有分组都不贴合 / 没有更合适」之类的理由留在了它们的当前分组，这不符合要求。请重新判断这些游戏：
- 当前分组只是现状，不是默认答案；只有它确实贴合该游戏的核心玩法与题材时才保留。
- 若不贴合：从现有分组中选最接近的一个（group 填该组名，new_group=false，confidence 用 medium 或 low，理由说明贴近在哪）；或提出一个贴切的新分组（group 填新组名，new_group=true）。
- 不得再以「没有更贴合 / 都不合适」之类的理由把 group 写成当前分组。
- 新建分组时，组名必须沿用【现有分组命名规律】（同样的语言、大小写、词数与连接符习惯），不要另创风格。
只输出这些游戏的 JSON。";

fn ordered_members(group: &GroupView, owned_map: &HashMap<i64, OwnedGame>) -> Vec<i64> {
    let mut ids = group.appids.clone();
    ids.sort_by(|a, b| {
        let ga = owned_map.get(a);
        let gb = owned_map.get(b);
        let pa = ga.map(|g| g.playtime).unwrap_or(0);
        let pb = gb.map(|g| g.playtime).unwrap_or(0);
        let na = ga.map(|g| g.name.as_str()).unwrap_or("");
        let nb = gb.map(|g| g.name.as_str()).unwrap_or("");
        pb.cmp(&pa).then(cmp_name(na, nb)).then(a.cmp(b))
    });
    ids
}

/// 每组按时长取前 6 款作为样本（规则引擎与兜底判断用）。
pub fn top_members(group_views: &[GroupView], owned_map: &HashMap<i64, OwnedGame>) -> Vec<RuleGroup> {
    group_views
        .iter()
        .map(|g| RuleGroup {
            name: g.name.clone(),
            members: ordered_members(g, owned_map).into_iter().take(6).collect(),
        })
        .collect()
}

fn meta_from_prompt(c: &GamePrompt) -> Option<RuleMeta> {
    if c.genres.is_empty() && c.tags.is_empty() {
        None
    } else {
        Some(RuleMeta {
            genres: c.genres.clone(),
            tags: c.tags.clone(),
        })
    }
}

fn meta_from_db(db: &Value, id: i64) -> Option<RuleMeta> {
    let m = meta_of(db, id)?;
    let arr = |key: &str| -> Vec<String> {
        m.get(key)
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|s| s.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default()
    };
    Some(RuleMeta {
        genres: arr("genres"),
        tags: arr("tags"),
    })
}

async fn repair_lazy_keeps(
    config: &Config,
    db: &Value,
    batch: &[GamePrompt],
    parsed: &mut HashMap<i64, Suggestion>,
    groups_for_prompt: &[GroupPrompt],
    group_views: &[GroupView],
    owned_map: &HashMap<i64, OwnedGame>,
    cancel: Option<watch::Receiver<bool>>,
) -> Result<(), SgError> {
    let by_id: HashMap<i64, &GamePrompt> = batch.iter().map(|c| (c.appid, c)).collect();
    let mut violators: Vec<&GamePrompt> = Vec::new();
    for (appid, r) in parsed.iter() {
        if let Some(c) = by_id.get(appid) {
            if c.mode == "grouped" && is_lazy_keep(&r.group, &r.reason, &c.current_groups) {
                violators.push(c);
            }
        }
    }
    if violators.is_empty() {
        return Ok(());
    }
    violators.sort_by_key(|c| c.appid);

    let mut corrected: Option<HashMap<i64, Suggestion>> = None;
    let appids: Vec<i64> = violators.iter().map(|c| c.appid).collect();
    let names: Vec<String> = group_views.iter().map(|g| g.name.clone()).collect();
    match call_llm(&config.llm, groups_for_prompt, &violators.iter().map(|c| (*c).clone()).collect::<Vec<_>>(), Some(CORRECTION_NOTE), cancel.clone()).await {
        Ok(content) => {
            corrected = parse_suggestion_payload(&content, &appids, &names).ok();
        }
        Err(e) => {
            if e.code == "CANCELLED" {
                return Err(e);
            }
        }
    }

    let mut still: Vec<&GamePrompt> = Vec::new();
    for c in &violators {
        let fixed = corrected.as_ref().and_then(|m| m.get(&c.appid)).filter(|r| {
            !is_lazy_keep(&r.group, &r.reason, &c.current_groups)
        });
        if let Some(r) = fixed {
            let mut r2 = r.clone();
            r2.engine = "llm".into();
            parsed.insert(c.appid, r2);
        } else {
            still.push(c);
        }
    }
    if still.is_empty() {
        return Ok(());
    }

    let min_score = config.rules.min_score;
    let groups_arg = top_members(group_views, owned_map);
    let mut metas: HashMap<i64, RuleMeta> = HashMap::new();
    for c in &still {
        if let Some(m) = meta_from_prompt(c) {
            metas.insert(c.appid, m);
        }
    }
    for g in &groups_arg {
        for id in &g.members {
            if !metas.contains_key(id) {
                if let Some(m) = meta_from_db(db, *id) {
                    metas.insert(*id, m);
                }
            }
        }
    }
    let still_owned: Vec<GamePrompt> = still.iter().map(|c| (*c).clone()).collect();
    let res = rules_suggest(&still_owned, &groups_arg, &metas, min_score);
    for c in &still {
        let cur = c.current_groups.first().cloned().unwrap_or_default();
        let old = parsed.get(&c.appid).cloned().unwrap_or(Suggestion {
            appid: c.appid,
            group: cur.clone(),
            is_new_group: false,
            confidence: "low".into(),
            reason: String::new(),
            engine: String::new(),
        });
        let rr = res.get(&c.appid);
        let uses_rule = rr
            .map(|r| !r.group.is_empty() && !c.current_groups.iter().any(|g| g == &r.group))
            .unwrap_or(false);
        if uses_rule {
            let r = rr.unwrap();
            parsed.insert(
                c.appid,
                Suggestion {
                    appid: c.appid,
                    group: r.group.clone(),
                    is_new_group: r.is_new_group,
                    confidence: "low".into(),
                    reason: format!("当前分组「{}」未必贴合；{}", cur, r.reason)
                        .chars()
                        .take(160)
                        .collect(),
                    engine: "llm".into(),
                },
            );
        } else {
            let tail = match rr {
                Some(r) if !r.group.is_empty() => r.reason.clone(),
                _ => {
                    "暂时没有足够资料判断更合适的分组，请手动确认或新建分组".to_string()
                }
            };
            parsed.insert(
                c.appid,
                Suggestion {
                    confidence: "low".into(),
                    reason: format!("当前分组「{}」未必贴合；{}", cur, tail)
                        .chars()
                        .take(160)
                        .collect(),
                    engine: "llm".into(),
                    ..old
                },
            );
        }
    }
    Ok(())
}

/// 校验「建议新分组」的组名是否沿用现有命名规律；不合规的单独重问一次。
pub async fn repair_new_group_names(
    config: &Config,
    batch: &[GamePrompt],
    parsed: &mut HashMap<i64, Suggestion>,
    groups_for_prompt: &[GroupPrompt],
    group_views: &[GroupView],
    cancel: Option<watch::Receiver<bool>>,
) -> Result<(), SgError> {
    let names: Vec<String> = group_views.iter().map(|g| g.name.clone()).collect();
    let style = analyze_naming_style(&names);
    let mut bad: Vec<(i64, String, String)> = Vec::new();
    for (appid, r) in parsed.iter() {
        if !r.is_new_group {
            continue;
        }
        if let Some(issue) = naming_issue(&r.group, &style) {
            bad.push((*appid, r.group.clone(), issue));
        }
    }
    if bad.is_empty() {
        return Ok(());
    }
    bad.sort_by_key(|b| b.0);
    let bad_set: HashSet<i64> = bad.iter().map(|b| b.0).collect();
    let games: Vec<GamePrompt> = batch.iter().filter(|c| bad_set.contains(&c.appid)).cloned().collect();
    let mut note = String::from("上一轮这些游戏的「新分组」组名不符合【现有分组命名规律】，请只为这些游戏重新给出建议：\n");
    for (appid, name, issue) in &bad {
        note.push_str(&format!("- appid={}：你给的新组名「{}」不合规——{}\n", appid, name, issue));
    }
    note.push_str("新组名必须与现有分组同一语言、同一大小写与连接符习惯，只写简短主题词且不与现有分组重名；如果现有分组里本来就有贴切的，也可以改为现有分组（new_group=false）。只输出这些游戏的 JSON。");

    let appids: Vec<i64> = games.iter().map(|c| c.appid).collect();
    let corrected = match call_llm(&config.llm, groups_for_prompt, &games, Some(&note), cancel).await {
        Ok(content) => parse_suggestion_payload(&content, &appids, &names).ok(),
        Err(e) => {
            if e.code == "CANCELLED" {
                return Err(e);
            }
            None
        }
    };
    let Some(corrected) = corrected else {
        return Ok(());
    };
    for (appid, _, _) in &bad {
        let Some(r) = corrected.get(appid) else { continue };
        if !parsed.contains_key(appid) {
            continue;
        }
        if r.is_new_group && naming_issue(&r.group, &style).is_some() {
            continue;
        }
        let mut r2 = r.clone();
        r2.engine = "llm".into();
        parsed.insert(*appid, r2);
    }
    Ok(())
}

/// 给大模型的「现有分组」摘要：每组取时长最高的几款当示例；exclude_ids 为本批待判游戏。
pub fn build_groups_for_prompt(
    group_views: &[GroupView],
    owned_map: &HashMap<i64, OwnedGame>,
    exclude_ids: Option<&HashSet<i64>>,
) -> Vec<GroupPrompt> {
    group_views
        .iter()
        .map(|g| {
            let examples: Vec<GroupExample> = ordered_members(g, owned_map)
                .into_iter()
                .filter(|id| exclude_ids.map(|ex| !ex.contains(id)).unwrap_or(true))
                .take(6)
                .filter_map(|id| owned_map.get(&id))
                .map(|x| GroupExample { name: x.name.clone() })
                .collect();
            GroupPrompt {
                name: g.name.clone(),
                total: g.appids.len(),
                examples,
            }
        })
        .collect()
}

/// 规则引擎需要每组代表性游戏的标签，也排进资料补全队列。
pub fn meta_order_for(
    candidates: &[GamePrompt],
    config: &Config,
    group_views: &[GroupView],
    owned_map: &HashMap<i64, OwnedGame>,
) -> Vec<i64> {
    let mut order: Vec<i64> = Vec::new();
    for c in candidates {
        if !order.contains(&c.appid) {
            order.push(c.appid);
        }
    }
    if config.engine != "llm" {
        for g in group_views {
            for m in ordered_members(g, owned_map).into_iter().take(6) {
                if !order.contains(&m) {
                    order.push(m);
                }
            }
        }
    }
    order
}

/// 对 candidates 生成建议（元数据应已由 ensure_metas 补全到 db.metaCache）。
pub async fn generate_suggestions<F>(
    config: &Config,
    db: &Value,
    candidates: &[GamePrompt],
    group_views: &[GroupView],
    owned_map: &HashMap<i64, OwnedGame>,
    cancel: Option<watch::Receiver<bool>>,
    mut on_progress: F,
) -> Result<(HashMap<i64, Suggestion>, Vec<String>), SgError>
where
    F: FnMut(usize, usize, usize),
{
    let mut results: HashMap<i64, Suggestion> = HashMap::new();
    let mut errors: Vec<String> = Vec::new();
    if candidates.is_empty() {
        return Ok((results, errors));
    }

    let enriched: Vec<GamePrompt> = candidates
        .iter()
        .map(|c| {
            let m = meta_of(db, c.appid);
            let arr = |key: &str| -> Vec<String> {
                m.and_then(|m| m.get(key))
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|s| s.as_str().map(|s| s.to_string())).collect())
                    .unwrap_or_default()
            };
            GamePrompt {
                genres: arr("genres"),
                tags: arr("tags"),
                desc: m
                    .and_then(|m| m.get("desc"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                ..c.clone()
            }
        })
        .collect();

    let group_names: Vec<String> = group_views.iter().map(|g| g.name.clone()).collect();

    if config.engine == "llm" {
        let batch_size = config.scan.batch_size.clamp(5, 40) as usize;
        let batches: Vec<&[GamePrompt]> = enriched.chunks(batch_size).collect();
        let mut alloc = GroupNameAllocator::new(&group_names, false);
        let aborted = Arc::new(AtomicBool::new(false));
        for (i, batch) in batches.iter().enumerate() {
            if aborted.load(Ordering::Relaxed) {
                return Err(SgError::new("CANCELLED", "任务已取消"));
            }
            let exclude: HashSet<i64> = batch.iter().map(|c| c.appid).collect();
            let groups_for_prompt = build_groups_for_prompt(group_views, owned_map, Some(&exclude));
            on_progress(i, batches.len(), batch.len());
            let batch_appids: Vec<i64> = batch.iter().map(|c| c.appid).collect();
            let mut parsed: Option<HashMap<i64, Suggestion>> = None;
            let mut last_err: Option<SgError> = None;
            for _attempt in 0..2 {
                let call = call_llm(&config.llm, &groups_for_prompt, batch, None, cancel.clone()).await;
                match call {
                    Ok(content) => match parse_suggestion_payload(&content, &batch_appids, &group_names) {
                        Ok(mut m) => {
                            repair_lazy_keeps(
                                config,
                                db,
                                batch,
                                &mut m,
                                &groups_for_prompt,
                                group_views,
                                owned_map,
                                cancel.clone(),
                            )
                            .await?;
                            repair_new_group_names(config, batch, &mut m, &groups_for_prompt, group_views, cancel.clone()).await?;
                            parsed = Some(m);
                            break;
                        }
                        Err(e) => {
                            if e.code == "CANCELLED" {
                                return Err(e);
                            }
                            last_err = Some(e);
                        }
                    },
                    Err(e) => {
                        if e.code == "CANCELLED" {
                            return Err(e);
                        }
                        last_err = Some(e);
                    }
                }
            }
            let Some(parsed) = parsed else {
                errors.push(format!(
                    "第 {}/{} 批生成失败：{}",
                    i + 1,
                    batches.len(),
                    last_err.map(|e| e.message).unwrap_or_else(|| "未知错误".into())
                ));
                continue;
            };
            for c in batch.iter() {
                let Some(r) = parsed.get(&c.appid) else { continue };
                let (group, is_new) = alloc.normalize(&r.group);
                results.insert(
                    c.appid,
                    Suggestion {
                        appid: c.appid,
                        group,
                        is_new_group: is_new,
                        confidence: r.confidence.clone(),
                        reason: r.reason.clone(),
                        engine: "llm".into(),
                    },
                );
            }
        }
    } else {
        let min_score = config.rules.min_score;
        let groups_arg = top_members(group_views, owned_map);
        let mut metas: HashMap<i64, RuleMeta> = HashMap::new();
        let mut need: Vec<i64> = enriched.iter().map(|c| c.appid).collect();
        for g in &groups_arg {
            need.extend(g.members.iter().copied());
        }
        for id in need {
            if let Some(m) = meta_from_db(db, id) {
                metas.insert(id, m);
            }
        }
        let res = rules_suggest(&enriched, &groups_arg, &metas, min_score);
        let mut alloc = GroupNameAllocator::new(&group_names, false);
        for (appid, r) in res {
            if r.group.is_empty() {
                results.insert(appid, r);
                continue;
            }
            let (group, is_new) = alloc.normalize(&r.group);
            results.insert(
                appid,
                Suggestion {
                    group,
                    is_new_group: is_new,
                    ..r
                },
            );
        }
    }
    Ok((results, errors))
}

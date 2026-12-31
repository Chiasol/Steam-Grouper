//! 分组总览、分类描述与「按预期重新分类」分析（对应 Node 版 overview.js）。

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::{json, Map, Value};

use crate::config::{load_config, load_db, save_db, sha1_hex, Config};
use crate::error::SgError;
use crate::jobs::{run_job_result, IfBusy, JobHandle};
use crate::llm::{call_chat, parse_json_loose};
use crate::metadata::{ensure_metas, meta_is_fresh};
use crate::naming::{
    describe_naming_convention, parse_series_prefix, strip_series_prefix, GroupNameAllocator,
};
use crate::paths::normalize_name;
use crate::planner::{cmp_name, OwnedGame};
use crate::state::build_state;
use crate::util::{iso_now, now_ms};

pub fn header_url(appid: i64) -> String {
    format!(
        "https://cdn.cloudflare.steamstatic.com/steam/apps/{}/header.jpg",
        appid
    )
}

pub fn member_sig(appids: &[i64]) -> String {
    let mut ids: Vec<i64> = appids.to_vec();
    ids.sort_unstable();
    let s = ids.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    sha1_hex(&s).chars().take(12).collect()
}

pub fn analysis_sig(members_sig: &str, expectation: &str) -> String {
    let s = format!("{}#{}", members_sig, expectation.trim());
    sha1_hex(&s).chars().take(12).collect()
}

pub fn games_map_of(db: &Value) -> HashMap<i64, OwnedGame> {
    let mut map = HashMap::new();
    let ignored = db.get("ignoredGames").and_then(|v| v.as_object());
    if let Some(games) = db.get("games").and_then(|v| v.as_object()) {
        for (id, g) in games {
            if ignored.map(|ig| ig.contains_key(id)).unwrap_or(false) {
                continue;
            }
            let Ok(appid) = id.parse::<i64>() else { continue };
            map.insert(
                appid,
                OwnedGame {
                    appid,
                    name: g.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    playtime: g.get("playtime").and_then(|v| v.as_i64()).unwrap_or(0),
                    family: g.get("family").and_then(|v| v.as_bool()).unwrap_or(false),
                },
            );
        }
    }
    map
}

#[derive(Debug, Clone)]
pub struct OverviewGroup {
    pub name: String,
    pub appids: Vec<i64>,
    pub removed: Vec<i64>,
    pub total: usize,
}

pub fn group_views_of(db: &Value, config: &Config) -> Vec<OverviewGroup> {
    let owned_ids: HashSet<i64> = games_map_of(db).keys().copied().collect();
    let ignored: HashSet<String> = config
        .ignore_collections
        .iter()
        .map(|s| normalize_name(s))
        .collect();
    let mut out = Vec::new();
    if let Some(groups) = db.get("groups").and_then(|v| v.as_array()) {
        for g in groups {
            let name = g.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if name.is_empty() || ignored.contains(&normalize_name(name)) {
                continue;
            }
            let mut all: Vec<i64> = Vec::new();
            if let Some(arr) = g.get("appids").and_then(|v| v.as_array()) {
                for a in arr {
                    if let Some(id) = a.as_i64() {
                        if !all.contains(&id) {
                            all.push(id);
                        }
                    }
                }
            }
            let owned: Vec<i64> = all.iter().copied().filter(|id| owned_ids.contains(id)).collect();
            let removed: Vec<i64> = all.iter().copied().filter(|id| !owned_ids.contains(id)).collect();
            if owned.is_empty() {
                continue;
            }
            out.push(OverviewGroup {
                name: name.to_string(),
                appids: owned,
                removed,
                total: all.len(),
            });
        }
    }
    out
}

pub fn sort_by_playtime(appids: &[i64], games_map: &HashMap<i64, OwnedGame>) -> Vec<i64> {
    let mut v = appids.to_vec();
    v.sort_by(|a, b| {
        let ga = games_map.get(a);
        let gb = games_map.get(b);
        let pa = ga.map(|g| g.playtime).unwrap_or(0);
        let pb = gb.map(|g| g.playtime).unwrap_or(0);
        let na = ga.map(|g| g.name.as_str()).unwrap_or("");
        let nb = gb.map(|g| g.name.as_str()).unwrap_or("");
        pb.cmp(&pa).then(cmp_name(na, nb)).then(a.cmp(b))
    });
    v
}

fn game_detail_line(appid: i64, game: Option<&OwnedGame>, meta: Option<&Map<String, Value>>) -> String {
    let name = game.map(|g| g.name.clone()).unwrap_or_else(|| format!("#{}", appid));
    let mut parts = vec![format!("appid={}", appid), format!("名称={}", name)];
    if let Some(g) = game {
        parts.push(format!("时长={:.1}h", g.playtime as f64 / 60.0));
    }
    if let Some(m) = meta {
        let arr = |k: &str| -> Vec<String> {
            m.get(k)
                .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|s| s.as_str().map(|s| s.to_string())).collect())
                .unwrap_or_default()
        };
        let genres = arr("genres");
        let tags = arr("tags");
        if !genres.is_empty() {
            parts.push(format!("类型={}", genres.join("/")));
        }
        if !tags.is_empty() {
            parts.push(format!("标签={}", tags.iter().take(10).cloned().collect::<Vec<_>>().join("/")));
        }
        if let Some(d) = m.get("desc").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
            parts.push(format!("简介={}", d));
        }
    }
    format!("- {}", parts.join(" | "))
}

fn shape_analysis(raw: &Value, games_map: &HashMap<i64, OwnedGame>, members_sig: &str, expectation: &str) -> Value {
    let name_of = |id: i64| -> String {
        games_map
            .get(&id)
            .map(|g| g.name.clone())
            .unwrap_or_else(|| format!("#{}", id))
    };
    let members = raw.get("members").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let new_games = raw.get("newGames").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut moves = Vec::new();
    for m in &members {
        if m.get("action").and_then(|v| v.as_str()) == Some("move") {
            if let Some(to) = m.get("toGroup").and_then(|v| v.as_str()) {
                let appid = m.get("appid").and_then(|v| v.as_i64()).unwrap_or(0);
                moves.push(json!({
                    "appid": appid,
                    "name": name_of(appid),
                    "toGroup": to,
                    "isNewGroup": m.get("isNewGroup").and_then(|v| v.as_bool()).unwrap_or(false),
                    "reason": m.get("reason").and_then(|v| v.as_str()).unwrap_or(""),
                }));
            }
        }
    }
    let mut adds = Vec::new();
    let mut skips = Vec::new();
    for m in &new_games {
        let appid = m.get("appid").and_then(|v| v.as_i64()).unwrap_or(0);
        if m.get("action").and_then(|v| v.as_str()) == Some("add") {
            adds.push(json!({
                "appid": appid, "name": name_of(appid),
                "reason": m.get("reason").and_then(|v| v.as_str()).unwrap_or(""),
            }));
        } else {
            skips.push(json!({
                "appid": appid, "name": name_of(appid),
                "reason": m.get("reason").and_then(|v| v.as_str()).unwrap_or(""),
                "missing": m.get("missing").and_then(|v| v.as_bool()).unwrap_or(false),
            }));
        }
    }
    let sig = raw.get("sig").and_then(|v| v.as_str()).unwrap_or("");
    json!({
        "suggestedName": raw.get("suggestedName").and_then(|v| v.as_str()).unwrap_or(""),
        "nameReason": raw.get("nameReason").and_then(|v| v.as_str()).unwrap_or(""),
        "description": raw.get("description").and_then(|v| v.as_str()).unwrap_or(""),
        "at": raw.get("at").and_then(|v| v.as_str()).unwrap_or(""),
        "engine": raw.get("engine").and_then(|v| v.as_str()).unwrap_or("llm"),
        "stale": !sig.is_empty() && sig != analysis_sig(members_sig, expectation),
        "keepCount": members.iter().filter(|m| m.get("action").and_then(|v| v.as_str()) != Some("move")).count(),
        "moveCount": moves.len(),
        "addCount": adds.len(),
        "skipCount": skips.len(),
        "moves": moves,
        "adds": adds,
        "skips": skips,
    })
}

pub fn build_overview(db: &Value, config: &Config) -> Value {
    let games_map = games_map_of(db);
    let views = group_views_of(db, config);
    let mut member_of: HashSet<i64> = HashSet::new();
    for g in &views {
        for id in &g.appids {
            member_of.insert(*id);
        }
    }
    let profiles = db.get("groupProfiles").and_then(|v| v.as_object());
    let removed_names = db.get("removedNames").and_then(|v| v.as_object());
    let mut all_removed: HashSet<i64> = HashSet::new();
    let mut groups: Vec<Value> = Vec::new();
    for g in &views {
        let prof = profiles.and_then(|p| p.get(&g.name)).and_then(|v| v.as_object());
        let m_sig = member_sig(&g.appids);
        let games: Vec<Value> = sort_by_playtime(&g.appids, &games_map)
            .iter()
            .filter_map(|id| games_map.get(id))
            .map(|x| {
                json!({
                    "appid": x.appid, "name": x.name, "playtime": x.playtime,
                    "family": x.family, "headerUrl": header_url(x.appid),
                })
            })
            .collect();
        let mut removed: Vec<(i64, String)> = g
            .removed
            .iter()
            .map(|id| {
                all_removed.insert(*id);
                let name = removed_names
                    .and_then(|r| r.get(&id.to_string()))
                    .and_then(|c| c.get("name"))
                    .and_then(|n| n.as_str())
                    .unwrap_or("")
                    .to_string();
                (*id, name)
            })
            .collect();
        removed.sort_by(|a, b| {
            let ae = a.1.is_empty();
            let be = b.1.is_empty();
            if ae != be {
                return if ae { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Less };
            }
            cmp_name(&a.1, &b.1).then(a.0.cmp(&b.0))
        });
        let removed_json: Vec<Value> = removed
            .iter()
            .map(|(id, name)| json!({ "appid": id, "name": name }))
            .collect();
        let expectation = prof.and_then(|p| p.get("expectation")).and_then(|v| v.as_str()).unwrap_or("");
        let analysis = prof
            .and_then(|p| p.get("analysis"))
            .filter(|a| a.is_object())
            .map(|a| shape_analysis(a, &games_map, &m_sig, expectation))
            .unwrap_or(Value::Null);
        let description = prof.and_then(|p| p.get("description")).and_then(|v| v.as_str()).unwrap_or("");
        let desc_sig = prof.and_then(|p| p.get("descSig")).and_then(|v| v.as_str()).unwrap_or("");
        groups.push(json!({
            "name": g.name,
            "count": g.appids.len(),
            "removedCount": removed.len(),
            "notOwnedCount": removed.len(),
            "removed": removed_json,
            "games": games,
            "description": description,
            "descriptionStale": !description.is_empty() && !desc_sig.is_empty() && desc_sig != m_sig,
            "descSource": prof.and_then(|p| p.get("descSource")).and_then(|v| v.as_str()).unwrap_or(""),
            "descAt": prof.and_then(|p| p.get("descAt")).and_then(|v| v.as_str()).unwrap_or(""),
            "expectation": expectation,
            "expectationAt": prof.and_then(|p| p.get("expectationAt")).and_then(|v| v.as_str()).unwrap_or(""),
            "analysis": analysis,
        }));
    }
    groups.sort_by(|a, b| cmp_name(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")));

    let mut ungrouped: Vec<&OwnedGame> = games_map.values().filter(|g| !member_of.contains(&g.appid)).collect();
    ungrouped.sort_by(|a, b| cmp_name(&a.name, &b.name).then(a.appid.cmp(&b.appid)));
    let ungrouped_json: Vec<Value> = ungrouped
        .iter()
        .map(|x| {
            json!({
                "appid": x.appid, "name": x.name, "playtime": x.playtime,
                "family": x.family, "headerUrl": header_url(x.appid),
            })
        })
        .collect();
    json!({
        "totalOwned": games_map.len(),
        "groupedCount": games_map.len() - ungrouped_json.len(),
        "ungroupedCount": ungrouped_json.len(),
        "removedTotal": all_removed.len(),
        "ungrouped": ungrouped_json,
        "groups": groups,
    })
}

pub fn stats_description(db: &Value, appids: &[i64]) -> String {
    let mut genre_count: HashMap<String, usize> = HashMap::new();
    let mut tag_count: HashMap<String, usize> = HashMap::new();
    let mut with_meta = 0usize;
    for id in appids {
        let Some(m) = db
            .get("metaCache")
            .and_then(|c| c.get(id.to_string()))
            .and_then(|v| v.as_object())
        else {
            continue;
        };
        if m.get("failed").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        with_meta += 1;
        if let Some(arr) = m.get("genres").and_then(|v| v.as_array()) {
            for g in arr {
                if let Some(s) = g.as_str() {
                    *genre_count.entry(s.to_string()).or_insert(0) += 1;
                }
            }
        }
        if let Some(arr) = m.get("tags").and_then(|v| v.as_array()) {
            for t in arr.iter().take(8) {
                if let Some(s) = t.as_str() {
                    *tag_count.entry(s.to_string()).or_insert(0) += 1;
                }
            }
        }
    }
    if with_meta == 0 {
        return format!(
            "共 {} 款游戏；暂时没有足够的类型/标签资料来自动概括。",
            appids.len()
        );
    }
    let top = |map: &HashMap<String, usize>, n: usize| -> Vec<String> {
        let mut v: Vec<(&String, &usize)> = map.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        v.into_iter().take(n).map(|(k, _)| k.clone()).collect()
    };
    let mut parts = Vec::new();
    let genres = top(&genre_count, 3);
    let tags = top(&tag_count, 5);
    if !genres.is_empty() {
        parts.push(format!("主要类型：{}", genres.join("、")));
    }
    if !tags.is_empty() {
        parts.push(format!("常见标签：{}", tags.join("、")));
    }
    format!(
        "共 {} 款游戏（{} 款有标签资料），{}。",
        appids.len(),
        with_meta,
        parts.join("；")
    )
}

pub const DESCRIBE_SYSTEM_PROMPT: &str = r#"你是 Steam 游戏库整理助手。用户会给出他现有的自定义分组，以及每个分组里已拥有的游戏名单（含商店类型、标签、简介）。
请为每个分组写一段「分类描述」，帮用户核对这个组实际收的是什么游戏。
要求：
1. 每个分组用 1–2 句中文（不超过 140 字）：先概括这个组共同的核心类型/玩法/题材，或它明显是按什么标准在分（系列、来源、人数、类型等）；再点出边界——什么样的游戏适合放进来、什么样的不适合。
2. 必须基于给出的游戏实际特征，不要臆测没有的成员；分组名有个人含义时（如 ~Humble Pile、2-Player Adventure）要结合成员解释它实际在收什么。
3. 每个给出的分组都必须输出且只输出一次，name 用分组原名。
4. 只输出 JSON，不要 Markdown 或解释文字。
输出格式：{"groups":[{"name":"分组原名","description":"分类描述"}]}"#;

pub const ANALYZE_SYSTEM_PROMPT: &str = r#"你是 Steam 游戏库整理助手。用户觉得某个现有分组的实际分类与他的预期不一致，给出了他对这个分组的新预期。
请按新预期完成：
1. 组名建议：给出一个简短、贴切的组名（2–10 个字/词），必须沿用下方【现有分组命名规律】的语言、大小写与连接符风格，与用户其它分组协调；若现名已经贴切可给原名。
2. 分类描述：按新预期重新写 1–2 句该组的分类描述（适合收什么、不适合收什么，不超过 140 字）。
3. 重新分类组内游戏：逐款判断是否符合新预期。符合 → action 填 keep；不符合 → action 填 move，并在 to_group 给出去处：优先从现有分组中选最合适的一个；现有分组都不合适时给出一个新分组名并把 new_group 设为 true，新分组名同样必须符合【现有分组命名规律】（同一语言、大小写与连接符习惯，不用占位名，不与现有分组重名）。不要因为「现有分组都不贴合」就勉强留在本组。
4. 重新判断未分组的新游戏：符合这个组新定位的 → action 填 add（加入本组）；不符合的 → action 填 skip。
要求：
- 列出的每款组内游戏都必须出现在 members 里、每款未分组新游戏都必须出现在 new_games 里，各自只出现一次。
- 理由写一句具体、可核对的中文（不超过 60 字）。
- 只输出 JSON，不要 Markdown 或解释文字。
输出格式：
{"suggested_name":"组名","name_reason":"一句话","description":"分类描述","members":[{"appid":123,"action":"keep","reason":"..."},{"appid":124,"action":"move","to_group":"目标组名","new_group":false,"reason":"..."}],"new_games":[{"appid":200,"action":"add","reason":"..."}]}"#;

fn meta_extra(m: Option<&Map<String, Value>>) -> (Vec<String>, Vec<String>, String) {
    let Some(m) = m else {
        return (Vec::new(), Vec::new(), String::new());
    };
    let arr = |key: &str| -> Vec<String> {
        m.get(key)
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|s| s.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default()
    };
    (
        arr("genres"),
        arr("tags"),
        m.get("desc").and_then(|v| v.as_str()).unwrap_or("").to_string(),
    )
}

pub fn build_describe_user_prompt(db: &Value, targets: &[OverviewGroup], games_map: &HashMap<i64, OwnedGame>) -> String {
    let mut lines: Vec<String> = vec!["【分组与成员】".into()];
    for g in targets {
        let list = sort_by_playtime(&g.appids, games_map)
            .iter()
            .map(|id| {
                let game = games_map.get(id);
                let gname = game.map(|x| x.name.clone()).unwrap_or_else(|| format!("#{}", id));
                let m = db
                    .get("metaCache")
                    .and_then(|c| c.get(id.to_string()))
                    .and_then(|v| v.as_object())
                    .filter(|m| !m.get("failed").and_then(|f| f.as_bool()).unwrap_or(false));
                let (genres, tags, desc) = meta_extra(m);
                let mut extra: Vec<String> = Vec::new();
                if !genres.is_empty() {
                    extra.push(format!("类型：{}", genres.join("/")));
                }
                if !tags.is_empty() {
                    extra.push(format!(
                        "标签：{}",
                        tags.iter().take(10).cloned().collect::<Vec<_>>().join("/")
                    ));
                }
                if !desc.is_empty() {
                    extra.push(desc.chars().take(60).collect::<String>());
                }
                format!("{}（{}）", gname, if extra.is_empty() { "暂无资料".into() } else { extra.join("；") })
            })
            .collect::<Vec<_>>()
            .join("、");
        lines.push(format!("- {}（{} 款）：{}", g.name, g.appids.len(), list));
    }
    lines.push(String::new());
    lines.push("请按系统要求为每个分组输出分类描述，只输出 JSON。".into());
    lines.join("\n")
}

pub fn parse_describe_payload(text: &str, names: &[String]) -> Result<HashMap<String, String>, SgError> {
    let data = parse_json_loose(text)?;
    let arr: Option<&Vec<Value>> = if let Some(a) = data.as_array() {
        Some(a)
    } else {
        ["groups", "results", "items", "data"]
            .iter()
            .find_map(|k| data.get(*k).and_then(|v| v.as_array()))
    };
    let Some(arr) = arr else {
        return Err(SgError::new("LLM_PARSE", "大模型输出的 JSON 里没有 groups 数组"));
    };
    let wanted: HashSet<&str> = names.iter().map(|s| s.as_str()).collect();
    let mut out: HashMap<String, String> = HashMap::new();
    for raw in arr {
        if !raw.is_object() {
            continue;
        }
        let name = raw
            .get("name")
            .or_else(|| raw.get("group"))
            .or_else(|| raw.get("title"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let description: String = raw
            .get("description")
            .or_else(|| raw.get("desc"))
            .or_else(|| raw.get("summary"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(240)
            .collect();
        if name.is_empty() || description.is_empty() {
            continue;
        }
        if !wanted.is_empty() && !wanted.contains(name.as_str()) {
            continue;
        }
        if out.contains_key(&name) {
            continue;
        }
        out.insert(name, description);
    }
    Ok(out)
}

pub async fn request_group_descriptions(
    config: &Config,
    db: &Value,
    targets: &[OverviewGroup],
    cancel: Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<HashMap<String, String>, SgError> {
    let games_map = games_map_of(db);
    let user = build_describe_user_prompt(db, targets, &games_map);
    let content = call_chat(
        &config.llm,
        DESCRIBE_SYSTEM_PROMPT,
        &user,
        Some(0.2),
        None,
        cancel,
    )
    .await?;
    let names: Vec<String> = targets.iter().map(|t| t.name.clone()).collect();
    parse_describe_payload(&content, &names)
}

pub fn build_analyze_user_prompt(
    db: &Value,
    target: &OverviewGroup,
    target_desc: &str,
    other_groups: &[OverviewGroup],
    new_games: &[i64],
    expectation: &str,
) -> String {
    let games_map = games_map_of(db);
    let meta_of = |id: i64| -> Option<&Map<String, Value>> {
        db.get("metaCache")
            .and_then(|c| c.get(id.to_string()))
            .and_then(|v| v.as_object())
            .filter(|m| !m.get("failed").and_then(|f| f.as_bool()).unwrap_or(false))
    };
    let mut lines: Vec<String> = Vec::new();
    lines.push("【这个分组的现状】".into());
    lines.push(format!("名称：{}（共 {} 款已拥有游戏）", target.name, target.appids.len()));
    lines.push(format!(
        "现有分类描述：{}",
        if target_desc.is_empty() { "（暂无）" } else { target_desc }
    ));
    lines.push("组内游戏：".into());
    for id in sort_by_playtime(&target.appids, &games_map) {
        lines.push(game_detail_line(id, games_map.get(&id), meta_of(id)));
    }
    lines.push(String::new());
    lines.push("【其他现有分组】（不合适的组内游戏可移到这里；也可新建分组）".into());
    for g in other_groups {
        let ex = sort_by_playtime(&g.appids, &games_map)
            .iter()
            .take(4)
            .filter_map(|id| games_map.get(id).map(|x| x.name.clone()))
            .collect::<Vec<_>>()
            .join("、");
        lines.push(format!(
            "- {}（{} 款{}）",
            g.name,
            g.appids.len(),
            if ex.is_empty() { String::new() } else { format!("；示例：{}", ex) }
        ));
    }
    let mut names = vec![target.name.clone()];
    for g in other_groups {
        names.push(g.name.clone());
    }
    let naming_block = describe_naming_convention(&names);
    if !naming_block.is_empty() {
        lines.push(String::new());
        lines.push(naming_block);
    }
    lines.push(String::new());
    lines.push("【未分组的新游戏】".into());
    if new_games.is_empty() {
        lines.push("（没有未分组的新游戏）".into());
    } else {
        for id in new_games {
            lines.push(game_detail_line(*id, games_map.get(id), meta_of(*id)));
        }
    }
    lines.push(String::new());
    lines.push("【玩家的预期】".into());
    lines.push(expectation.to_string());
    lines.push(String::new());
    lines.push("请按系统要求输出 JSON。".into());
    lines.join("\n")
}

fn clean_text_value(v: Option<&Value>, max: usize) -> String {
    let s = match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    };
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

fn clean_text_str(s: &str, max: usize) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

fn get_any<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| v.get(*k))
}

pub fn parse_analyze_payload(text: &str, name: &str, member_ids: &[i64], new_ids: &[i64], existing_names: &[String]) -> Result<Value, SgError> {
    let data = parse_json_loose(text)?;
    let d = if data.is_object() { data } else { json!({}) };
    let mut alloc = GroupNameAllocator::new(existing_names, false);
    let mut suggested_name = clean_text_value(
        get_any(&d, &["suggested_name", "suggestedName", "group_name", "name"]),
        40,
    );
    if suggested_name.is_empty() {
        suggested_name = name.to_string();
    }
    if let Some(tp) = parse_series_prefix(name) {
        let core = {
            let s = strip_series_prefix(&suggested_name);
            if s.is_empty() {
                clean_text_str(name, 40)
            } else {
                s
            }
        };
        let raw_name = name.trim();
        let prefix_len = raw_name.chars().count().saturating_sub(tp.rest.chars().count());
        let prefix_text: String = raw_name.chars().take(prefix_len).collect();
        suggested_name = format!("{}{}", prefix_text, core).chars().take(60).collect();
    }
    let name_reason = clean_text_value(get_any(&d, &["name_reason", "nameReason"]), 160);

    let raw_members: Vec<Value> = d
        .get("members")
        .and_then(|v| v.as_array())
        .or_else(|| d.get("games").and_then(|v| v.as_array()))
        .cloned()
        .unwrap_or_default();
    let mut member_map: HashMap<i64, &Value> = HashMap::new();
    for r in &raw_members {
        if let Some(appid) = get_any(r, &["appid", "appId", "id"]).and_then(|v| v.as_i64()) {
            member_map.entry(appid).or_insert(r);
        }
    }
    let mut members: Vec<Value> = Vec::new();
    for id in member_ids {
        let Some(r) = member_map.get(id) else {
            members.push(json!({
                "appid": id, "action": "keep", "toGroup": "", "isNewGroup": false,
                "reason": "模型未判断，暂按保留显示，请手动确认", "missing": true,
            }));
            continue;
        };
        let action_raw = get_any(r, &["action", "verdict"]).and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
        let reason = clean_text_value(get_any(r, &["reason", "why"]), 120);
        if action_raw == "move" || action_raw == "remove" || action_raw == "移出" {
            let raw_to = clean_text_value(get_any(r, &["to_group", "toGroup", "target", "group"]), 60);
            let (to_group, is_new) = if raw_to.is_empty() {
                (String::new(), false)
            } else {
                alloc.normalize(&raw_to)
            };
            if !to_group.is_empty() && to_group != name {
                members.push(json!({
                    "appid": id, "action": "move", "toGroup": to_group, "isNewGroup": is_new,
                    "reason": if reason.is_empty() { format!("建议移到「{}」", to_group) } else { reason },
                }));
                continue;
            }
            members.push(json!({
                "appid": id, "action": "keep", "toGroup": "", "isNewGroup": false,
                "reason": if reason.is_empty() { "模型未给出有效目标分组，暂按保留显示".into() } else { reason },
                "missing": true,
            }));
            continue;
        }
        members.push(json!({
            "appid": id, "action": "keep", "toGroup": "", "isNewGroup": false,
            "reason": if reason.is_empty() { "符合新预期，保留".into() } else { reason },
        }));
    }

    let raw_new: Vec<Value> = d
        .get("new_games")
        .and_then(|v| v.as_array())
        .or_else(|| d.get("newGames").and_then(|v| v.as_array()))
        .or_else(|| d.get("ungrouped").and_then(|v| v.as_array()))
        .cloned()
        .unwrap_or_default();
    let mut new_map: HashMap<i64, &Value> = HashMap::new();
    for r in &raw_new {
        if let Some(appid) = get_any(r, &["appid", "appId", "id"]).and_then(|v| v.as_i64()) {
            new_map.entry(appid).or_insert(r);
        }
    }
    let mut new_games: Vec<Value> = Vec::new();
    for id in new_ids {
        let Some(r) = new_map.get(id) else {
            new_games.push(json!({ "appid": id, "action": "skip", "reason": "模型未判断，暂不加入", "missing": true }));
            continue;
        };
        let action_raw = get_any(r, &["action", "verdict"]).and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
        let add = matches!(action_raw.as_str(), "add" | "join" | "include" | "yes" | "加入" | "keep")
            || r.get("add").and_then(|v| v.as_bool()).unwrap_or(false);
        new_games.push(json!({
            "appid": id,
            "action": if add { "add" } else { "skip" },
            "reason": clean_text_value(get_any(r, &["reason", "why"]), 120),
        }));
    }

    Ok(json!({
        "suggestedName": suggested_name,
        "nameReason": name_reason,
        "description": clean_text_value(get_any(&d, &["description", "desc"]), 240),
        "members": members,
        "newGames": new_games,
    }))
}

/* ---------------- 后台任务可复用的作业函数 ---------------- */

fn llm_ready(config: &Config) -> bool {
    !config.llm.base_url.trim().is_empty() && !config.llm.model.trim().is_empty()
}

async fn refresh_metas(
    job: &JobHandle,
    db: &mut Value,
    data_dir: &Path,
    ids: &[i64],
    from_pct: f64,
    to_pct: f64,
    label: &str,
    persist: bool,
    budget_limit: Option<u32>,
) -> Result<(u32, bool), SgError> {
    let mut need: Vec<i64> = Vec::new();
    for id in ids {
        if need.contains(id) {
            continue;
        }
        let cached = db.get("metaCache").and_then(|c| c.get(id.to_string())).cloned();
        if !meta_is_fresh(cached.as_ref()) {
            need.push(*id);
        }
    }
    if need.is_empty() {
        return Ok((0, false));
    }
    // 手动触发时允许重试此前失败的条目
    if let Some(cache) = db.get_mut("metaCache").and_then(|c| c.as_object_mut()) {
        for id in &need {
            let key = id.to_string();
            let failed = cache.get(&key).and_then(|m| m.get("failed")).and_then(|v| v.as_bool()).unwrap_or(false);
            if failed {
                cache.remove(&key);
            }
        }
    }
    let budget = match budget_limit {
        Some(limit) => limit.min(60).min(need.len() as u32),
        None => 60u32.min(need.len() as u32),
    };
    if budget == 0 {
        return Ok((0, true));
    }
    job.update("meta", from_pct, &format!("{}（需要补 {} 款资料）…", label, need.len()));
    let j2 = job.clone();
    let r = ensure_metas(&need, db, budget, Some(job), move |used, total| {
        let pct = from_pct + (used as f64 / total.max(1) as f64) * (to_pct - from_pct);
        j2.update("meta", pct, &format!("{}（补资料 {}/{}）…", label, used, total));
    })
    .await?;
    if persist {
        save_db(data_dir, db)?;
    }
    Ok((r.used, r.truncated))
}

pub struct DescribeOutcome {
    pub message: String,
    pub meta_used: u32,
    pub meta_truncated: bool,
}

/// 生成分组分类描述（独立调用时 persist=true；扫描任务传 persist=false 并自行保存 db）。
#[allow(clippy::too_many_arguments)]
pub async fn describe_groups_job(
    job: &JobHandle,
    data_dir: &Path,
    db: &mut Value,
    config: &Config,
    names: Option<Vec<String>>,
    force: bool,
    persist: bool,
    meta_budget: Option<u32>,
) -> Result<DescribeOutcome, SgError> {
    let views = group_views_of(db, config);
    let wanted: Option<HashSet<String>> = names.map(|n| n.into_iter().collect());

    let mut targets: Vec<OverviewGroup> = Vec::new();
    for g in views {
        if let Some(w) = &wanted {
            if !w.contains(&g.name) {
                continue;
            }
        }
        let prof = db.get("groupProfiles").and_then(|p| p.get(&g.name)).and_then(|v| v.as_object());
        let has_desc = prof
            .and_then(|p| p.get("description"))
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        let desc_sig = prof.and_then(|p| p.get("descSig")).and_then(|v| v.as_str()).unwrap_or("");
        let stale = !has_desc || desc_sig != member_sig(&g.appids);
        if wanted.is_some() || force || stale {
            targets.push(g);
        }
    }
    if targets.is_empty() {
        if wanted.is_some() {
            return Err(SgError::new(
                "BAD_GROUP",
                "没有找到这个分组，或组内没有已拥有的游戏（若刚在 Steam 里改动过，请先重新扫描）。",
            ));
        }
        return Ok(DescribeOutcome {
            message: "所有分组的分类描述都是最新的".into(),
            meta_used: 0,
            meta_truncated: false,
        });
    }

    let mut meta_used = 0u32;
    let mut meta_truncated = false;
    let now = iso_now();

    if config.engine != "llm" {
        job.update("desc", 55.0, "按标签统计生成分类描述…");
        for g in &targets {
            let desc = stats_description(db, &g.appids);
            set_profile(db, &g.name, |p| {
                p.insert("description".into(), json!(desc));
                p.insert("descSource".into(), json!("stats"));
                p.insert("descAt".into(), json!(now));
                p.insert("descSig".into(), json!(member_sig(&g.appids)));
            });
        }
        if persist {
            save_db(data_dir, db)?;
        }
        return Ok(DescribeOutcome {
            message: format!("已为 {} 个分组生成分类描述（标签统计）", targets.len()),
            meta_used,
            meta_truncated,
        });
    }

    if !llm_ready(config) {
        return Err(SgError::new(
            "NEED_LLM",
            "大模型配置不完整（缺少接口地址或模型名称），请先到「设置」补全。",
        ));
    }

    let mut ids: Vec<i64> = Vec::new();
    for g in &targets {
        ids.extend_from_slice(&g.appids);
    }
    let (used, truncated) = refresh_metas(
        job,
        db,
        data_dir,
        &ids,
        8.0,
        48.0,
        "补全游戏资料",
        persist,
        meta_budget,
    )
    .await?;
    meta_used = used;
    meta_truncated = truncated;

    // 分组多时分批请求
    const DESCRIBE_BATCH_SIZE: usize = 8;
    let batches: Vec<&[OverviewGroup]> = targets.chunks(DESCRIBE_BATCH_SIZE).collect();
    let mut map: HashMap<String, String> = HashMap::new();
    let mut batch_errors: Vec<String> = Vec::new();
    for (i, batch) in batches.iter().enumerate() {
        job.throw_if_cancelled()?;
        let pct = 52.0 + (i as f64 / batches.len() as f64) * 38.0;
        job.update(
            "desc",
            pct,
            &format!(
                "正在生成分类描述（第 {}/{} 批，共 {} 个分组）…",
                i + 1,
                batches.len(),
                targets.len()
            ),
        );
        match request_group_descriptions(config, db, batch, Some(job.cancel_receiver())).await {
            Ok(part) => {
                for (name, desc) in part {
                    map.entry(name).or_insert(desc);
                }
            }
            Err(e) => {
                if e.code == "CANCELLED" || job.is_cancelled() {
                    return Err(e);
                }
                batch_errors.push(e.message);
            }
        }
    }
    if map.is_empty() {
        let msg = if let Some(first) = batch_errors.first() {
            format!("大模型没有返回可用的分类描述（{}），请重试。", first)
        } else {
            "大模型没有返回可用的分类描述，请重试。".into()
        };
        return Err(SgError::new("NO_RESULT", msg));
    }
    job.update("desc", 92.0, "保存分类描述…");
    let now = iso_now();
    for g in &targets {
        if let Some(desc) = map.get(&g.name) {
            let sig = member_sig(&g.appids);
            set_profile(db, &g.name, |p| {
                p.insert("description".into(), json!(desc));
                p.insert("descSource".into(), json!("llm"));
                p.insert("descAt".into(), json!(now));
                p.insert("descSig".into(), json!(sig));
            });
        }
    }
    if persist {
        save_db(data_dir, db)?;
    }
    let missing: Vec<String> = targets
        .iter()
        .filter(|g| !map.contains_key(&g.name))
        .map(|g| g.name.clone())
        .collect();
    let message = format!(
        "已生成 {} 个分组的分类描述{}",
        map.len(),
        if missing.is_empty() {
            String::new()
        } else {
            format!(
                "；{} 个分组模型未返回（{}），可在分组总览里对该组点「重新生成描述」",
                missing.len(),
                missing.join("、")
            )
        }
    );
    Ok(DescribeOutcome {
        message,
        meta_used,
        meta_truncated,
    })
}

fn set_profile(db: &mut Value, group: &str, f: impl FnOnce(&mut Map<String, Value>)) {
    let Some(root) = db.as_object_mut() else { return };
    let profiles = root
        .entry("groupProfiles".to_string())
        .or_insert_with(|| json!({}));
    if !profiles.is_object() {
        *profiles = json!({});
    }
    let map = profiles.as_object_mut().unwrap();
    let entry = map
        .entry(group.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    f(entry.as_object_mut().unwrap());
}

/// 按玩家预期分析并重新分类某个分组（独立调用：读写 db.json）。
pub async fn analyze_group_job(job: &JobHandle, name: &str, expectation: &str) -> Result<String, SgError> {
    let group_name = name.trim().to_string();
    let exp = clean_text_str(expectation, 300);
    if group_name.is_empty() {
        return Err(SgError::new("BAD_GROUP", "缺少分组名。"));
    }
    if exp.is_empty() {
        return Err(SgError::new(
            "NEED_EXPECTATION",
            "请先写下你对这个分组的预期（例如：这个组只收能双人同屏的合作游戏）。",
        ));
    }
    let data_dir = crate::app::data_dir();
    let config = load_config(&data_dir);
    if config.engine != "llm" {
        return Err(SgError::new(
            "NEED_LLM",
            "「按预期重新分类」需要大模型：请到「设置」把引擎切到「大模型」并填写接口地址、模型名与 API Key。",
        ));
    }
    if !llm_ready(&config) {
        return Err(SgError::new(
            "NEED_LLM",
            "大模型配置不完整（缺少接口地址或模型名称），请先到「设置」补全。",
        ));
    }
    let mut db = load_db(&data_dir);
    let games_map = games_map_of(&db);
    let views = group_views_of(&db, &config);
    let target = views.iter().find(|g| g.name == group_name).cloned();
    let Some(target) = target else {
        return Err(SgError::new(
            "BAD_GROUP",
            "没有找到这个分组，或组内没有已拥有的游戏（若刚在 Steam 里改动过，请先重新扫描）。",
        ));
    };
    let mut grouped_any: HashSet<i64> = HashSet::new();
    for g in &views {
        for id in &g.appids {
            grouped_any.insert(*id);
        }
    }
    let mut ungrouped_ids: Vec<i64> = games_map.keys().copied().filter(|id| !grouped_any.contains(id)).collect();
    ungrouped_ids.sort_by(|a, b| {
        let na = games_map.get(a).map(|g| g.name.as_str()).unwrap_or("");
        let nb = games_map.get(b).map(|g| g.name.as_str()).unwrap_or("");
        cmp_name(na, nb).then(a.cmp(b))
    });

    let mut ids: Vec<i64> = target.appids.clone();
    ids.extend_from_slice(&ungrouped_ids);
    refresh_metas(job, &mut db, &data_dir, &ids, 8.0, 40.0, "补全游戏资料", false, None).await?;

    let profile = db
        .get("groupProfiles")
        .and_then(|p| p.get(&group_name))
        .cloned()
        .unwrap_or_else(|| json!({}));
    job.update(
        "analyze",
        46.0,
        "正在让大模型按预期给组名建议并重新分类（组内游戏 + 未分组游戏）…",
    );
    let other_groups: Vec<OverviewGroup> = views.iter().filter(|g| g.name != group_name).cloned().collect();
    let target_desc = profile.get("description").and_then(|v| v.as_str()).unwrap_or("");
    let user = build_analyze_user_prompt(&db, &target, target_desc, &other_groups, &ungrouped_ids, &exp);
    let content = call_chat(
        &config.llm,
        ANALYZE_SYSTEM_PROMPT,
        &user,
        Some(0.2),
        None,
        Some(job.cancel_receiver()),
    )
    .await?;
    let existing_names: Vec<String> = views.iter().map(|g| g.name.clone()).collect();
    let parsed = parse_analyze_payload(&content, &group_name, &target.appids, &ungrouped_ids, &existing_names)?;

    job.update("save", 92.0, "保存分析结果…");
    let now = iso_now();
    let m_sig = member_sig(&target.appids);
    let parsed_desc = parsed.get("description").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let suggested = parsed.get("suggestedName").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let moved = parsed
        .get("members")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter(|m| m.get("action").and_then(|x| x.as_str()) == Some("move")).count())
        .unwrap_or(0);
    let added = parsed
        .get("newGames")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter(|m| m.get("action").and_then(|x| x.as_str()) == Some("add")).count())
        .unwrap_or(0);
    let analysis_desc = if parsed_desc.is_empty() {
        target_desc.to_string()
    } else {
        parsed_desc.clone()
    };
    set_profile(&mut db, &group_name, |p| {
        let prof_desc = p.get("description").and_then(|v| v.as_str()).unwrap_or("").to_string();
        p.insert("expectation".into(), json!(exp));
        p.insert("expectationAt".into(), json!(now));
        if !parsed_desc.is_empty() {
            p.insert("description".into(), json!(parsed_desc));
            p.insert("descSource".into(), json!("llm"));
            p.insert("descAt".into(), json!(now));
            p.insert("descSig".into(), json!(m_sig));
        }
        p.insert(
            "analysis".into(),
            json!({
                "suggestedName": suggested,
                "nameReason": parsed.get("nameReason").cloned().unwrap_or(json!("")),
                "description": if analysis_desc.is_empty() { prof_desc } else { analysis_desc },
                "members": parsed.get("members").cloned().unwrap_or(json!([])),
                "newGames": parsed.get("newGames").cloned().unwrap_or(json!([])),
                "at": now,
                "engine": "llm",
                "sig": analysis_sig(&m_sig, &exp),
            }),
        );
    });
    save_db(&data_dir, &db)?;
    Ok(format!(
        "「{}」已按预期重新分析：组名建议「{}」，建议移出 {} 款、未分组加入 {} 款",
        group_name, suggested, moved, added
    ))
}

/// 便于测试：now_ms 暴露给外部校验 TTL。
pub fn current_ms() -> i64 {
    now_ms()
}

/// 启动「生成分类描述」后台任务（对应 Node overview.js 的 startDescribeGroups）。
pub fn start_describe_groups(data_dir: &Path, body: &Value) -> Result<Value, SgError> {
    let names: Option<Vec<String>> = body
        .get("names")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect());
    let force = body.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
    let dir = data_dir.to_path_buf();
    run_job_result("overview-describe", IfBusy::Reject, move |job| {
        let dir = dir.clone();
        async move {
            job.update("start", 2.0, "准备生成分类描述…");
            let config = load_config(&dir);
            let mut db = load_db(&dir);
            let out = describe_groups_job(&job, &dir, &mut db, &config, names, force, true, None).await?;
            job.set_state(build_state(&dir));
            Ok(Some(out.message))
        }
    })
}

/// 启动「按预期分析」后台任务（对应 Node overview.js 的 startAnalyzeGroup）。
pub fn start_analyze_group(data_dir: &Path, body: &Value) -> Result<Value, SgError> {
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let expectation = body.get("expectation").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let dir = data_dir.to_path_buf();
    run_job_result("overview-analyze", IfBusy::Reject, move |job| {
        let dir = dir.clone();
        async move {
            job.update("start", 2.0, "准备按预期分析…");
            let msg = analyze_group_job(&job, &name, &expectation).await?;
            job.set_state(build_state(&dir));
            Ok(Some(msg))
        }
    })
}

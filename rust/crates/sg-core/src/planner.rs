//! 待办计算：未分组新游戏、已分组待确认、归档/忽略统计（对应 Node 版 planner.js）。

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::sha1_hex;
use crate::paths::normalize_name;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OwnedGame {
    pub appid: i64,
    pub name: String,
    #[serde(default)]
    pub playtime: i64,
    #[serde(default)]
    pub family: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    #[serde(default)]
    pub appids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupView {
    pub name: String,
    pub appids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingGame {
    pub appid: i64,
    pub name: String,
    pub playtime: i64,
    pub family: bool,
    /// new | grouped
    pub mode: String,
    pub current_groups: Vec<String>,
}

pub struct PendingPlan {
    pub group_views: Vec<GroupView>,
    pub membership: HashMap<i64, Vec<String>>,
    pub new_games: Vec<PendingGame>,
    pub grouped_this_run: Vec<PendingGame>,
    pub deferred: Vec<PendingGame>,
    pub archived_count: usize,
    pub ungrouped_count: usize,
    pub ignored_count: usize,
}

fn suggested_flag(suggested_once: &Map<String, Value>, appid: i64) -> bool {
    suggested_once
        .get(&appid.to_string())
        .map(|v| !v.is_null() && v != &Value::Bool(false))
        .unwrap_or(false)
}

/// 名称排序：近似 Node 的 localeCompare('zh')（中文按码位），再按 appid。
pub fn cmp_name(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then(a.cmp(b))
}

/// 把「忽略的分组名」规范成可比较的集合（去多余空白）。
pub fn ignored_name_set(ignored_names: &[String]) -> HashSet<String> {
    ignored_names
        .iter()
        .map(|s| normalize_name(s))
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn compute_pending(
    owned: &[OwnedGame],
    groups: &[Group],
    suggested_once: &Map<String, Value>,
    ignored_names: &[String],
    ignored_games: &Map<String, Value>,
    grouped_per_run: u32,
) -> PendingPlan {
    let owned_ids: HashSet<i64> = owned.iter().map(|g| g.appid).collect();
    let ignored: HashSet<String> = ignored_name_set(ignored_names);
    let skip_ids: HashSet<i64> = ignored_games
        .keys()
        .filter_map(|k| k.parse::<i64>().ok())
        .collect();

    let mut membership: HashMap<i64, Vec<String>> = HashMap::new();
    let mut group_views: Vec<GroupView> = Vec::new();
    // 忽略的分组只记录成员、不当成普通分组：只属于这些分组的游戏既不参与建议，也不算未分组
    let mut ignored_group_ids: HashSet<i64> = HashSet::new();
    for g in groups {
        if g.name.is_empty() {
            continue;
        }
        if ignored.contains(&normalize_name(&g.name)) {
            ignored_group_ids.extend(g.appids.iter().copied().filter(|id| owned_ids.contains(id)));
            continue;
        }
        let ids: Vec<i64> = g.appids.iter().copied().filter(|id| owned_ids.contains(id)).collect();
        if ids.is_empty() {
            continue;
        }
        for id in &ids {
            membership.entry(*id).or_default().push(g.name.clone());
        }
        group_views.push(GroupView {
            name: g.name.clone(),
            appids: ids,
        });
    }

    let mut new_games: Vec<PendingGame> = Vec::new();
    let mut grouped_candidates: Vec<PendingGame> = Vec::new();
    for game in owned {
        if skip_ids.contains(&game.appid) {
            continue;
        }
        let grps = membership.get(&game.appid).cloned().unwrap_or_default();
        if grps.is_empty() {
            if ignored_group_ids.contains(&game.appid) {
                continue;
            }
            new_games.push(PendingGame {
                appid: game.appid,
                name: game.name.clone(),
                playtime: game.playtime,
                family: game.family,
                mode: "new".into(),
                current_groups: Vec::new(),
            });
        } else if !suggested_flag(suggested_once, game.appid) {
            grouped_candidates.push(PendingGame {
                appid: game.appid,
                name: game.name.clone(),
                playtime: game.playtime,
                family: game.family,
                mode: "grouped".into(),
                current_groups: grps,
            });
        }
    }

    let by_name = |a: &PendingGame, b: &PendingGame| cmp_name(&a.name, &b.name).then(a.appid.cmp(&b.appid));
    new_games.sort_by(by_name);
    grouped_candidates.sort_by(by_name);

    let cap = grouped_per_run as usize;
    let grouped_this_run: Vec<PendingGame> = grouped_candidates.iter().take(cap).cloned().collect();
    let deferred: Vec<PendingGame> = grouped_candidates.iter().skip(cap).cloned().collect();

    let mut archived_count = 0usize;
    let mut ungrouped_count = 0usize;
    let mut ignored_count = 0usize;
    for game in owned {
        if skip_ids.contains(&game.appid) {
            ignored_count += 1;
            continue;
        }
        let has_group = membership.get(&game.appid).map(|v| !v.is_empty()).unwrap_or(false);
        if !has_group {
            if !ignored_group_ids.contains(&game.appid) {
                ungrouped_count += 1;
            }
        } else if suggested_flag(suggested_once, game.appid) {
            archived_count += 1;
        }
    }

    PendingPlan {
        group_views,
        membership,
        new_games,
        grouped_this_run,
        deferred,
        archived_count,
        ungrouped_count,
        ignored_count,
    }
}

fn transient_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(?i)(\bbeta\b|\bplaytest\b|\bplay\s?test\b|\btest\s+(build|server|version)\b|\bdemo\b|\btrial\b|测试版|测试服|公开测试|封闭测试|删档测试|技术测试|试玩版)").unwrap()
    })
}

pub fn transient_hint(name: &str) -> String {
    if transient_re().is_match(name) {
        "名称像测试版 / 试玩版".to_string()
    } else {
        String::new()
    }
}

/// 只由现有分组「名字」和引擎配置决定：分组结构没变时，新游戏的旧建议继续复用。
pub fn collection_signature(group_names: &[String], engine_sig: &str) -> String {
    let mut names: Vec<&String> = group_names.iter().collect();
    names.sort();
    let joined: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    let s = format!("{}#{}", joined.join("|"), engine_sig);
    sha1_hex(&s).chars().take(16).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn game(appid: i64, name: &str, playtime: i64) -> OwnedGame {
        OwnedGame {
            appid,
            name: name.into(),
            playtime,
            family: false,
        }
    }

    #[test]
    fn pending_splits_new_grouped_deferred_and_skips() {
        let owned = vec![
            game(1, "Alpha", 10),
            game(2, "Beta", 20),
            game(3, "Gamma", 30),
            game(4, "Delta", 40),
            game(5, "Epsilon", 50),
            game(6, "Zeta", 60),
            game(7, "Eta", 70),
        ];
        let groups = vec![
            Group { name: "G1".into(), appids: vec![1, 2, 6] },
            Group { name: "收藏夹".into(), appids: vec![3, 6, 7] },
        ];
        let suggested: Map<String, Value> = serde_json::from_value(json!({"1": "2026-01-01"})).unwrap();
        let ignored: Map<String, Value> = serde_json::from_value(json!({"4": {"appid": 4}})).unwrap();
        let plan = compute_pending(&owned, &groups, &suggested, &["收藏夹".into()], &ignored, 0);
        // 忽略的分组（收藏夹）不进分组列表与统计
        assert_eq!(plan.group_views.len(), 1);
        assert_eq!(plan.group_views[0].name, "G1");
        // 3 只属于「收藏夹」：既不进待处理，也不算未分组
        // 5 不在任何分组：照常作为未分组新游戏
        assert_eq!(plan.new_games.iter().map(|g| g.appid).collect::<Vec<_>>(), vec![5]);
        assert_eq!(plan.ungrouped_count, 1);
        // 6 同时在 G1 与「收藏夹」：有正常分组，照常参与已分组待确认
        assert_eq!(plan.grouped_this_run.len(), 0);
        assert_eq!(plan.deferred.iter().map(|g| g.appid).collect::<Vec<_>>(), vec![2, 6]);
        assert_eq!(plan.archived_count, 1);
        assert_eq!(plan.ignored_count, 1);
        assert_eq!(plan.new_games[0].mode, "new");
    }

    #[test]
    fn ignored_group_name_matching_ignores_extra_whitespace() {
        let owned = vec![game(1, "Alpha", 10), game(2, "Beta", 20)];
        let groups = vec![Group { name: "12 |  Freebie   Pile ".into(), appids: vec![1] }];
        let empty = Map::new();
        let plan = compute_pending(&owned, &groups, &empty, &["12 | Freebie Pile".into()], &empty, 10);
        assert!(plan.group_views.is_empty());
        assert_eq!(plan.new_games.iter().map(|g| g.appid).collect::<Vec<_>>(), vec![2]);
        assert_eq!(plan.ungrouped_count, 1);
    }

    #[test]
    fn hint_and_signature() {
        assert_eq!(transient_hint("Game Demo"), "名称像测试版 / 试玩版");
        assert_eq!(transient_hint("Stardew Valley"), "");
        let a = collection_signature(&["B".into(), "A".into()], "sig");
        let b = collection_signature(&["A".into(), "B".into()], "sig");
        assert_eq!(a, b);
        assert_eq!(a.len(), 16);
    }
}

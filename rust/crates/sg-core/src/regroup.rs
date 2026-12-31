//! 「按规则重置并重新分组」：方案生成（对应 Node 版 regroup-plan.js）与
//! 后台任务 / 规则保存 / 应用方案 / 备份恢复（对应 Node 版 regroup.js）。

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::{json, Map, Value};
use tokio::sync::watch;

use crate::app::data_dir as default_data_dir;
use crate::backups::backup_root_of;
use crate::collection::{CollectionSummary, DesiredCollection};
use crate::config::{load_config, load_db, save_config, save_db, Config, LlmConfig};
use crate::error::SgError;
use crate::jobs::{is_job_active, run_job_result, IfBusy, JobHandle};
use crate::llm::{call_chat, parse_json_loose};
use crate::metadata::{ensure_metas, meta_is_fresh};
use crate::naming::{
    analyze_naming_style, describe_naming_convention, format_series_prefix, naming_issue,
    parse_series_prefix, resolve_existing_group_name, strip_series_prefix,
};
use crate::overview::{ignored_group_members, member_sig};
use crate::paths::{cloud_storage_paths, normalize_name, steam_id64_to_account_id};
use crate::planner::{cmp_name, ignored_name_set, OwnedGame};
use crate::state::build_state;
use crate::steam_write::{
    is_steam_running, read_managed_collections, restore_steam_backup, write_steam_collections,
    ManagedCollection, RestoreOptions, WriteOptions,
};
use crate::util::{iso_now, random_bytes};

pub const MAX_RULES_LENGTH: usize = 6000;
pub const MAX_GROUPS: usize = 30;

fn clean_text(v: &str, max: usize) -> String {
    let collapsed = v.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(max).collect()
}

fn clean_group_name(v: &str) -> String {
    let t = clean_text(v, 40);
    t.trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | '“' | '”' | '‘' | '’' | '「' | '」' | '『' | '』'
        )
    })
    .trim()
    .to_string()
}

pub fn now_iso() -> String {
    iso_now()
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

/* ---------------- 库存与统计 ---------------- */

/// 参与自动分组的游戏：库存里已拥有（含家庭共享）、未手动忽略，
/// 且不是「只存在于忽略的分组里」的游戏（这些游戏不参与重排，原样留在忽略分组中）。
pub fn library_for_regroup(db: &Value, config: &Config) -> Vec<OwnedGame> {
    let ignored = db.get("ignoredGames").and_then(|v| v.as_object());
    let ignored_members = ignored_group_members(db, config);
    let only_ignored: HashSet<i64> = if ignored_members.is_empty() {
        HashSet::new()
    } else {
        let ignored_names = ignored_name_set(&config.ignore_collections);
        let mut managed_members: HashSet<i64> = HashSet::new();
        if let Some(arr) = db.get("groups").and_then(|v| v.as_array()) {
            for g in arr {
                let name = g.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if name.is_empty() || ignored_names.contains(&normalize_name(name)) {
                    continue;
                }
                if let Some(ids) = g.get("appids").and_then(|v| v.as_array()) {
                    managed_members.extend(ids.iter().filter_map(|x| x.as_i64()));
                }
            }
        }
        ignored_members.difference(&managed_members).copied().collect()
    };
    let mut out: Vec<OwnedGame> = Vec::new();
    if let Some(games) = db.get("games").and_then(|v| v.as_object()) {
        for (id, g) in games {
            if g.is_null() {
                continue;
            }
            if ignored.map(|m| m.get(id).map(|v| !v.is_null()).unwrap_or(false)).unwrap_or(false) {
                continue;
            }
            let Ok(appid) = id.parse::<i64>() else { continue };
            if only_ignored.contains(&appid) {
                continue;
            }
            let name = g
                .get("name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("#{}", id));
            out.push(OwnedGame {
                appid,
                name,
                playtime: g.get("playtime").and_then(|v| v.as_i64()).unwrap_or(0),
                family: g.get("family").and_then(|v| v.as_bool()).unwrap_or(false),
            });
        }
    }
    out.sort_by(|a, b| cmp_name(&a.name, &b.name).then(a.appid.cmp(&b.appid)));
    out
}

pub fn library_signature(db: &Value, config: &Config) -> String {
    let mut ids: Vec<i64> = library_for_regroup(db, config).into_iter().map(|g| g.appid).collect();
    ids.sort();
    let joined = ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    crate::config::sha1_hex(&joined).chars().take(12).collect()
}

/// 收藏集签名：对应 Node collection-format.js 的 collectionsSignature（sha1 前 16 位）。
pub fn collections_signature(collections: &[ManagedCollection]) -> String {
    let mut norm: Vec<(String, String, Vec<i64>)> = collections
        .iter()
        .map(|c| {
            let mut appids = c.appids.clone();
            appids.sort();
            appids.dedup();
            (c.id.clone(), normalize_name(&c.name), appids)
        })
        .collect();
    norm.sort_by(|a, b| {
        let ka = if a.0.is_empty() { &a.1 } else { &a.0 };
        let kb = if b.0.is_empty() { &b.1 } else { &b.0 };
        cmp_name(ka, kb)
    });
    let arr: Vec<Value> = norm
        .iter()
        .map(|(id, name, appids)| json!({"id": id, "name": name, "appids": appids}))
        .collect();
    let text = Value::Array(arr).to_string();
    crate::config::sha1_hex(&text).chars().take(16).collect()
}

pub struct MetaStats {
    pub with_meta: usize,
    pub missing: usize,
    pub genres: Vec<(String, usize)>,
    pub tags: Vec<(String, usize)>,
}

pub fn collect_meta_stats(db: &Value, library: &[OwnedGame]) -> MetaStats {
    let cache = db.get("metaCache").and_then(|v| v.as_object());
    let mut genre_count: HashMap<String, usize> = HashMap::new();
    let mut tag_count: HashMap<String, usize> = HashMap::new();
    let mut with_meta = 0usize;
    let mut missing = 0usize;
    for g in library {
        let m = cache.and_then(|c| c.get(&g.appid.to_string())).and_then(|v| v.as_object());
        let m = match m {
            Some(m) if !m.get("failed").and_then(|v| v.as_bool()).unwrap_or(false) => m,
            _ => {
                missing += 1;
                continue;
            }
        };
        with_meta += 1;
        if let Some(arr) = m.get("genres").and_then(|v| v.as_array()) {
            for genre in arr {
                let k = genre.as_str().unwrap_or("").trim().to_string();
                if !k.is_empty() {
                    *genre_count.entry(k).or_insert(0) += 1;
                }
            }
        }
        if let Some(arr) = m.get("tags").and_then(|v| v.as_array()) {
            for tag in arr.iter().take(10) {
                let k = tag.as_str().unwrap_or("").trim().to_string();
                if k.is_empty() || crate::naming::is_generic_tag(&k.to_lowercase()) {
                    continue;
                }
                *tag_count.entry(k).or_insert(0) += 1;
            }
        }
    }
    let top = |map: HashMap<String, usize>, n: usize| -> Vec<(String, usize)> {
        let mut v: Vec<(String, usize)> = map.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| cmp_name(&a.0, &b.0)));
        v.truncate(n);
        v
    };
    MetaStats {
        with_meta,
        missing,
        genres: top(genre_count, 18),
        tags: top(tag_count, 45),
    }
}

/* ---------------- 提示词 ---------------- */

pub const REGROUP_DESIGN_SYSTEM_PROMPT: &str = r#"你是 Steam 游戏库整理助手。用户要按他自己写的【分组规则】把整个库存重新分组：重置现有分组，再让每款游戏归入一个组。
你会看到：用户的分组规则、现有分组的命名规律、库存概览（类型/标签统计、代表游戏）和游戏名单。现有分组只用来参考命名风格，不要照搬它的成员划分（除非规则要求）。
请先设计一套完整的分组方案（每个组一个名字 + 一句分类描述）：
1. 严格遵循【用户的分组规则】：规则里写明的分组名、分组数量、粒度、必须单列/合并/禁止的主题，全部照做；规则优先于下面的默认建议。
2. 组名：除非规则明确指定组名，否则沿用【现有分组命名规律】的语言、大小写、词数与连接符风格；只写简短的主题词，不用「其他 / 杂项 / 未分类 / 新分组 / Group 1」这类占位名，不重名、不为同一主题起近义名。
3. 分组要能覆盖库存里的主要玩法/题材/模式/系列；避免为只有 1 款且无特殊含义的游戏单独建组；组数通常控制在 5–15 个（规则另有要求时以规则为准），最多不超过 30 个。
4. 只输出 JSON，不要 Markdown 或解释文字。
输出格式：
{"groups":[{"name":"组名","description":"一句话：这个组收什么、不收什么（不超过 80 字）"}]}"#;

pub const REGROUP_ASSIGN_SYSTEM_PROMPT: &str = r#"你是 Steam 游戏库整理助手。已经按用户规则设计好了【分组方案】，现在请把给定的一批游戏逐款分到方案中的一个组。
要求：
1. 每款游戏必须给出且只输出一个 group，值必须是【分组方案】里的组名之一（照抄组名，不要改写、翻译或另造新组名）。
2. 按核心玩法、游戏模式、题材判断；游玩时长只作辅助，不要因为时长高就放错组。
3. 只有当确实没有任何组适合这款游戏时，group 才填空字符串 ""，并在 reason 说明它缺什么样的组；能合理归入某个组就不要留空。
4. reason 写一句中文（不超过 40 字），具体、可核对（例如：双人同屏合作闯关，属于「Co-op」组）。
5. 只输出 JSON，不要 Markdown 或解释文字。
输出格式：
{"assignments":[{"appid":123,"group":"组名","reason":"一句话理由"}]}"#;

pub const REGROUP_EXTRA_GROUPS_SYSTEM_PROMPT: &str = r#"你是 Steam 游戏库整理助手。下面这批游戏按现有分组方案没有合适归属。请判断是否需要为它们补充 1–4 个新分组：
1. 只有确实代表一种成类主题、且现有分组都装不下时才新建；如果这些游戏可以合理并入现有组，或数量太少不值得单独建组，请返回空数组。
2. 新组名沿用【现有分组命名规律】的语言、大小写、词数与连接符风格（规则明确指定组名的除外）；不用「其他 / 杂项 / 未分类 / 新分组 / Group 1」这类占位名，不与现有组名重名。
3. 只输出 JSON，不要 Markdown 或解释文字。
输出格式：
{"groups":[{"name":"组名","description":"一句话：这个组收什么（不超过 80 字）"}]}"#;

fn game_line(g: &OwnedGame, db: &Value, with_desc: bool) -> String {
    let mut parts: Vec<String> = vec![format!("appid={}", g.appid), format!("名称={}", g.name)];
    if g.family {
        parts.push("家庭共享库".into());
    }
    if let Some(m) = db
        .get("metaCache")
        .and_then(|c| c.get(g.appid.to_string()))
        .and_then(|v| v.as_object())
    {
        if !m.get("failed").and_then(|v| v.as_bool()).unwrap_or(false) {
            if let Some(genres) = m.get("genres").and_then(|v| v.as_array()) {
                if !genres.is_empty() {
                    let s: Vec<&str> = genres.iter().filter_map(|x| x.as_str()).collect();
                    parts.push(format!("类型={}", s.join("/")));
                }
            }
            if let Some(tags) = m.get("tags").and_then(|v| v.as_array()) {
                if !tags.is_empty() {
                    let s: Vec<&str> = tags.iter().take(8).filter_map(|x| x.as_str()).collect();
                    parts.push(format!("标签={}", s.join("/")));
                }
            }
            if with_desc {
                if let Some(desc) = m.get("desc").and_then(|v| v.as_str()) {
                    if !desc.is_empty() {
                        let d = clean_text(desc, 90);
                        parts.push(format!("简介={}", d));
                    }
                }
            }
        }
    }
    parts.push(format!("时长={:.1}h", (g.playtime as f64) / 60.0));
    format!("- {}", parts.join(" | "))
}

/// 设计阶段用户提示词：规则 + 命名规律 + 库存概览 + 代表游戏 + 游戏名单。
pub fn build_regroup_design_prompt(
    db: &Value,
    config: Option<&Config>,
    rules: &str,
    library: &[OwnedGame],
    naming_names: &[String],
) -> String {
    let stats = collect_meta_stats(db, library);
    let ignored_count = db
        .get("ignoredGames")
        .and_then(|v| v.as_object())
        .map(|m| m.len())
        .unwrap_or(0);
    let family_count = library.iter().filter(|g| g.family).count();
    let mut lines: Vec<String> = Vec::new();
    lines.push("【用户的分组规则】".into());
    let rt = rules.trim();
    lines.push(if rt.is_empty() { "（未填写）".into() } else { rt.to_string() });
    lines.push(String::new());
    lines.push(describe_naming_convention(naming_names));
    lines.push(String::new());
    lines.push("【库存概览】".into());
    lines.push(format!(
        "- 共 {} 款游戏（其中家庭共享库 {} 款；另有 {} 款已忽略游戏不参与分组）。",
        library.len(),
        family_count,
        ignored_count
    ));
    let missing_note = if stats.missing > 0 {
        format!("，缺少资料 {} 款（名字可判断）", stats.missing)
    } else {
        String::new()
    };
    lines.push(format!("- 已有商店资料 {} 款{}。", stats.with_meta, missing_note));
    if !stats.genres.is_empty() {
        lines.push(format!(
            "- 类型统计：{}",
            stats
                .genres
                .iter()
                .map(|(k, n)| format!("{} {}", k, n))
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if !stats.tags.is_empty() {
        lines.push(format!(
            "- 标签统计：{}",
            stats
                .tags
                .iter()
                .map(|(k, n)| format!("{} {}", k, n))
                .collect::<Vec<_>>()
                .join("、")
        ));
    }

    let mut by_playtime: Vec<&OwnedGame> = library.iter().collect();
    by_playtime.sort_by(|a, b| {
        b.playtime
            .cmp(&a.playtime)
            .then_with(|| cmp_name(&a.name, &b.name))
            .then(a.appid.cmp(&b.appid))
    });
    let detail_n = by_playtime.len().min(160);
    lines.push(String::new());
    lines.push(format!(
        "【代表游戏】（按时长取前 {} 款，共 {} 款）",
        detail_n,
        library.len()
    ));
    for g in by_playtime.iter().take(detail_n) {
        lines.push(game_line(g, db, false));
    }

    let names: Vec<&str> = library.iter().map(|g| g.name.as_str()).collect();
    let show_n = names.len().min(800);
    lines.push(String::new());
    lines.push(format!(
        "【全部游戏名称】（共 {} 款{}）",
        names.len(),
        if show_n < names.len() {
            format!("，先列前 {} 款", show_n)
        } else {
            String::new()
        }
    ));
    let mut names_line = names[..show_n].join("、");
    if show_n < names.len() {
        names_line.push_str(" …");
    }
    lines.push(names_line);

    if let Some(c) = config {
        let extra = c.llm.extra_rules.trim();
        if !extra.is_empty() {
            lines.push(String::new());
            lines.push("【补充偏好】".into());
            lines.push(extra.to_string());
        }
    }
    lines.push(String::new());
    lines.push("请按系统要求设计分组方案，只输出 JSON。".into());
    lines.join("\n")
}

pub fn build_regroup_assign_prompt(
    groups: &[DesignGroup],
    rules: &str,
    games: &[OwnedGame],
    db: &Value,
    allow_blank: bool,
    note: &str,
) -> String {
    let mut lines: Vec<String> = vec!["【分组方案】（每款游戏必须从这些组里选一个，组名照抄）".into()];
    for g in groups {
        if g.description.is_empty() {
            lines.push(format!("- {}", g.name));
        } else {
            lines.push(format!("- {}：{}", g.name, g.description));
        }
    }
    lines.push(String::new());
    lines.push("【用户的分组规则】".into());
    let rt = rules.trim();
    lines.push(if rt.is_empty() { "（未填写）".into() } else { rt.to_string() });
    lines.push(String::new());
    lines.push("【待归类游戏】".into());
    for g in games {
        lines.push(game_line(g, db, true));
    }
    if !allow_blank {
        lines.push(String::new());
        lines.push("注意：这次不允许留空——必须为每款游戏选择一个最接近的组名，不要输出 \"\"。".into());
    }
    if !note.is_empty() {
        lines.push(String::new());
        lines.push("【补充要求】".into());
        lines.push(note.to_string());
    }
    lines.push(String::new());
    lines.push("请输出 JSON（只包含 assignments 数组）。".into());
    lines.join("\n")
}

pub fn build_regroup_extra_groups_prompt(
    existing_groups: &[DesignGroup],
    leftovers: &[OwnedGame],
    rules: &str,
    db: &Value,
    naming_names: &[String],
    note: &str,
) -> String {
    let mut lines: Vec<String> = vec!["【现有分组方案】（新组名不能与这些重名）".into()];
    for g in existing_groups {
        if g.description.is_empty() {
            lines.push(format!("- {}", g.name));
        } else {
            lines.push(format!("- {}：{}", g.name, g.description));
        }
    }
    lines.push(String::new());
    lines.push("【没有合适归组的游戏】".into());
    for g in leftovers {
        lines.push(game_line(g, db, true));
    }
    lines.push(String::new());
    lines.push("【用户的分组规则】".into());
    let rt = rules.trim();
    lines.push(if rt.is_empty() { "（未填写）".into() } else { rt.to_string() });
    lines.push(String::new());
    lines.push(describe_naming_convention(naming_names));
    lines.push(String::new());
    if !note.is_empty() {
        lines.push("【补充要求】".into());
        lines.push(note.to_string());
        lines.push(String::new());
    }
    lines.push("请判断是否需要补充新分组，按系统要求只输出 JSON。".into());
    lines.join("\n")
}

/* ---------------- 解析与校验 ---------------- */

#[derive(Debug, Clone)]
pub struct DesignGroup {
    pub name: String,
    pub description: String,
}

pub fn parse_design_payload(text: &str) -> Result<Vec<DesignGroup>, SgError> {
    let data = parse_json_loose(text)?;
    let arr: Option<&Vec<Value>> = if let Some(a) = data.as_array() {
        Some(a)
    } else {
        ["groups", "collections", "categories", "results", "items"]
            .iter()
            .find_map(|k| data.get(*k).and_then(|v| v.as_array()))
    };
    let Some(arr) = arr else {
        return Err(SgError::new("LLM_PARSE", "大模型输出的 JSON 里没有 groups 数组"));
    };
    let mut out: Vec<DesignGroup> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for raw in arr {
        if !raw.is_object() {
            continue;
        }
        let name_raw = raw
            .get("name")
            .or_else(|| raw.get("group"))
            .or_else(|| raw.get("title"))
            .or_else(|| raw.get("collection"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let name = clean_group_name(name_raw);
        if name.is_empty() {
            continue;
        }
        let key = name.to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.insert(key);
        let desc_raw = raw
            .get("description")
            .or_else(|| raw.get("desc"))
            .or_else(|| raw.get("summary"))
            .or_else(|| raw.get("rule"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        out.push(DesignGroup {
            name,
            description: clean_text(desc_raw, 180),
        });
    }
    Ok(out)
}

pub struct ValidateDesignOpts<'a> {
    pub naming_names: &'a [String],
    pub rules: &'a str,
    pub preserve_names: &'a [String],
    pub min_groups: usize,
    pub max_groups: usize,
}

/// 校验整套方案：组数、命名规律（规则里明确给出的组名不受命名规律约束）。
pub fn validate_design(groups: &[DesignGroup], opts: &ValidateDesignOpts) -> Vec<String> {
    let mut issues: Vec<String> = Vec::new();
    let style = analyze_naming_style(opts.naming_names);
    let preserve: HashSet<String> = opts
        .preserve_names
        .iter()
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .collect();
    if groups.is_empty() {
        if opts.min_groups > 0 {
            issues.push("没有给出任何分组".into());
        }
        return issues;
    }
    if groups.len() < opts.min_groups {
        issues.push(format!("分组太少（只有 {} 组，至少需要 {} 组）", groups.len(), opts.min_groups));
    }
    if groups.len() > opts.max_groups {
        issues.push(format!("分组太多（{} 组，最多 {} 组）", groups.len(), opts.max_groups));
    }
    for g in groups {
        if preserve.contains(&g.name) {
            issues.push(format!("组名「{}」与忽略名单里的分组重名，请换一个名字", g.name));
            continue;
        }
        let explicit = opts.rules.contains(&g.name);
        if !explicit {
            if let Some(issue) = naming_issue(&g.name, &style) {
                issues.push(issue);
            }
        }
    }
    issues
}

fn number_design_groups(
    groups: &[DesignGroup],
    naming_names: &[String],
    rules: &str,
    start_at: i64,
) -> Vec<DesignGroup> {
    let st = analyze_naming_style(naming_names);
    let Some(series) = &st.series else {
        return groups.to_vec();
    };
    let mut serial = start_at;
    groups
        .iter()
        .map(|g| {
            if rules.contains(&g.name) {
                return g.clone();
            }
            let core = strip_series_prefix(&g.name);
            if core.is_empty() {
                return g.clone();
            }
            let name: String = format!("{}{}", format_series_prefix(series, serial), core)
                .chars()
                .take(60)
                .collect();
            serial += 1;
            DesignGroup {
                name,
                description: g.description.clone(),
            }
        })
        .collect()
}

fn next_series_serial(groups: &[DesignGroup]) -> i64 {
    let mut max = 0i64;
    for g in groups {
        if let Some(sp) = parse_series_prefix(&g.name) {
            max = max.max(sp.num);
        }
    }
    max + 1
}

pub struct Assignments {
    pub assignments: HashMap<i64, (String, String)>,
    pub missing: Vec<i64>,
    pub invalid_groups: Vec<(i64, String)>,
}

/// 解析分配结果；未知组名按“未归类”处理，并单列以便重问。
pub fn parse_assignments_payload(
    text: &str,
    appids: &[i64],
    group_names: &[String],
) -> Result<Assignments, SgError> {
    let data = parse_json_loose(text)?;
    let arr: Option<&Vec<Value>> = if let Some(a) = data.as_array() {
        Some(a)
    } else {
        ["assignments", "results", "items", "games", "suggestions"]
            .iter()
            .find_map(|k| data.get(*k).and_then(|v| v.as_array()))
    };
    let Some(arr) = arr else {
        return Err(SgError::new("LLM_PARSE", "大模型输出的 JSON 里没有 assignments 数组"));
    };
    let allowed_ids: HashSet<i64> = appids.iter().copied().collect();
    let allowed_groups: HashSet<&str> = group_names.iter().map(|s| s.as_str()).collect();
    let mut assignments: HashMap<i64, (String, String)> = HashMap::new();
    let mut invalid_groups: Vec<(i64, String)> = Vec::new();
    for raw in arr {
        if !raw.is_object() {
            continue;
        }
        let Some(id) = raw
            .get("appid")
            .or_else(|| raw.get("appId"))
            .or_else(|| raw.get("id"))
            .and_then(num_value)
        else {
            continue;
        };
        if !allowed_ids.contains(&id) || assignments.contains_key(&id) {
            continue;
        }
        let mut group = clean_text(
            raw.get("group")
                .or_else(|| raw.get("collection"))
                .or_else(|| raw.get("category"))
                .and_then(|v| v.as_str())
                .unwrap_or(""),
            60,
        );
        let reason = clean_text(
            raw.get("reason")
                .or_else(|| raw.get("why"))
                .and_then(|v| v.as_str())
                .unwrap_or(""),
            120,
        );
        if !group.is_empty() && !allowed_groups.contains(group.as_str()) {
            let canon = resolve_existing_group_name(&group, group_names);
            if !canon.is_empty() {
                group = canon;
            } else {
                invalid_groups.push((id, group));
                group = String::new();
            }
        }
        assignments.insert(id, (group, reason));
    }
    let missing: Vec<i64> = appids.iter().copied().filter(|id| !assignments.contains_key(id)).collect();
    Ok(Assignments {
        assignments,
        missing,
        invalid_groups,
    })
}

/* ---------------- 大模型两阶段生成 ---------------- */

fn check_abort(cancel: &Option<watch::Receiver<bool>>) -> Result<(), SgError> {
    if let Some(rx) = cancel {
        if *rx.borrow() {
            return Err(SgError::new("CANCELLED", "任务已取消"));
        }
    }
    Ok(())
}

#[derive(Clone)]
pub struct LiveState {
    pub managed: Vec<ManagedCollection>,
    pub base_sig: String,
}

#[allow(clippy::too_many_arguments)]
async fn assign_games(
    games: &[OwnedGame],
    allow_blank: bool,
    phase_from: f64,
    phase_to: f64,
    label: &str,
    batch_size: usize,
    groups: &[DesignGroup],
    rules: &str,
    db: &Value,
    llm: &LlmConfig,
    cancel: &Option<watch::Receiver<bool>>,
    assignments: &mut HashMap<i64, (String, String)>,
    warnings: &mut Vec<String>,
    on_progress: &(dyn Fn(f64, &str) + Send + Sync),
) -> Result<(), SgError> {
    let batches: Vec<&[OwnedGame]> = if games.is_empty() {
        Vec::new()
    } else {
        games.chunks(batch_size.max(1)).collect()
    };
    let total = batches.len();
    for (i, batch) in batches.iter().enumerate() {
        check_abort(cancel)?;
        if !label.is_empty() {
            let frac = phase_from + (phase_to - phase_from) * (if total > 0 { i as f64 / total as f64 } else { 0.0 });
            on_progress(
                frac,
                &format!("{}（第 {}/{} 批，{} 款）…", label, i + 1, total, batch.len()),
            );
        }
        let mut pending: Vec<OwnedGame> = batch.to_vec();
        let mut last_batch_err: Option<SgError> = None;
        let mut ask_note = String::new();
        for _attempt in 0..2 {
            if pending.is_empty() {
                break;
            }
            check_abort(cancel)?;
            let names: Vec<String> = groups.iter().map(|g| g.name.clone()).collect();
            let user = build_regroup_assign_prompt(groups, rules, &pending, db, allow_blank, &ask_note);
            let content = match call_chat(llm, REGROUP_ASSIGN_SYSTEM_PROMPT, &user, Some(0.2), None, cancel.clone()).await {
                Ok(c) => c,
                Err(e) => {
                    if e.code == "CANCELLED" {
                        return Err(e);
                    }
                    last_batch_err = Some(e.clone());
                    ask_note = format!("上一次请求失败（{}），请重试本批游戏。", e.message);
                    continue;
                }
            };
            let parsed = match parse_assignments_payload(&content, &pending.iter().map(|g| g.appid).collect::<Vec<_>>(), &names) {
                Ok(p) => p,
                Err(e) => {
                    last_batch_err = Some(e.clone());
                    ask_note = format!("上一次输出无法解析（{}）。请只输出 {{\"assignments\":[...]}}。", e.message);
                    continue;
                }
            };
            for (id, a) in &parsed.assignments {
                assignments.insert(*id, (a.0.clone(), a.1.clone()));
            }
            let mut bad: HashSet<i64> = HashSet::new();
            bad.extend(parsed.missing.iter().copied());
            bad.extend(parsed.invalid_groups.iter().map(|x| x.0));
            if !allow_blank {
                for (id, a) in &parsed.assignments {
                    if a.0.is_empty() {
                        bad.insert(*id);
                    }
                }
            }
            pending.retain(|g| bad.contains(&g.appid));
            if !pending.is_empty() {
                ask_note = format!(
                    "上一轮这些游戏没有给出有效的方案内组名：{}。请补上，group 必须照抄方案里的组名{}。",
                    pending
                        .iter()
                        .map(|g| format!("appid={}（{}）", g.appid, g.name))
                        .collect::<Vec<_>>()
                        .join("、"),
                    if allow_blank { "；确实都不合适才写 \"\"" } else { "，不得留空" }
                );
            }
            last_batch_err = None;
        }
        if let Some(e) = last_batch_err {
            if !pending.is_empty() {
                warnings.push(format!(
                    "{} 款游戏在归类时请求失败（{}），已按未归类处理",
                    pending.len(),
                    e.message
                ));
            }
        }
    }
    Ok(())
}

/// 生成完整方案（纯数据层，不修改 Steam）。
#[allow(clippy::too_many_arguments)]
pub async fn generate_regroup_plan_data(
    config: &Config,
    db: &Value,
    rules: &str,
    live_state: Option<LiveState>,
    cancel: Option<watch::Receiver<bool>>,
    on_progress: &(dyn Fn(f64, &str) + Send + Sync),
) -> Result<Value, SgError> {
    check_abort(&cancel)?;
    let library = library_for_regroup(db, config);
    if library.is_empty() {
        return Err(SgError::new(
            "EMPTY_LIBRARY",
            "库存里没有可分组的游戏。请先扫描一次，并确认 Steam 连接正常。",
        ));
    }
    let preserve_names: Vec<String> = config.ignore_collections.clone();
    let live = match live_state {
        Some(l) => l,
        None => {
            let paths = cloud_storage_paths(None, Some(&config.steam_id64), None)?;
            let (_state, managed) = read_managed_collections(&paths, &preserve_names)?;
            let base_sig = collections_signature(&managed);
            LiveState { managed, base_sig }
        }
    };
    let managed = live.managed.clone();
    let mut old_names: Vec<String> = Vec::new();
    for c in &managed {
        if !old_names.contains(&c.name) {
            old_names.push(c.name.clone());
        }
    }
    let mut naming_names: Vec<String> = Vec::new();
    if let Some(arr) = db.get("groups").and_then(|v| v.as_array()) {
        for g in arr {
            let name = g.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if !name.is_empty() && !preserve_names.iter().any(|p| p == name) && !naming_names.contains(&name.to_string()) {
                naming_names.push(name.to_string());
            }
        }
    }
    for n in &old_names {
        if !naming_names.contains(n) {
            naming_names.push(n.clone());
        }
    }
    let mut warnings: Vec<String> = Vec::new();
    let llm = config.llm.clone();
    let base_prompt = build_regroup_design_prompt(db, Some(config), rules, &library, &naming_names);

    // 1) 设计分组
    on_progress(0.04, "正在让大模型设计分组方案…");
    let mut groups: Option<Vec<DesignGroup>> = None;
    let mut note = String::new();
    let mut last_err: Option<SgError> = None;
    let min_groups = if library.len() >= 8 { 2 } else { 1 };
    for attempt in 0..2 {
        if groups.is_some() {
            break;
        }
        check_abort(&cancel)?;
        let user = if note.is_empty() {
            base_prompt.clone()
        } else {
            format!("{}\n\n【上一轮的问题，请修正】\n{}", base_prompt, note)
        };
        let content = match call_chat(&llm, REGROUP_DESIGN_SYSTEM_PROMPT, &user, Some(0.3), None, cancel.clone()).await {
            Ok(c) => c,
            Err(e) => {
                if e.code == "CANCELLED" {
                    return Err(e);
                }
                note = format!("上一次请求失败：{}", e.message);
                last_err = Some(e);
                continue;
            }
        };
        let parsed = match parse_design_payload(&content) {
            Ok(p) => p,
            Err(e) => {
                note = format!("上一次输出无法解析：{}。请只输出符合格式的 JSON。", e.message);
                last_err = Some(e);
                continue;
            }
        };
        let opts = ValidateDesignOpts {
            naming_names: &naming_names,
            rules,
            preserve_names: &preserve_names,
            min_groups,
            max_groups: MAX_GROUPS,
        };
        let issues = validate_design(&parsed, &opts);
        if issues.is_empty() {
            groups = Some(number_design_groups(&parsed, &naming_names, rules, 1));
            break;
        }
        last_err = Some(SgError::new("BAD_DESIGN", issues.join("；")));
        if attempt == 1 && !parsed.is_empty() {
            let fatal = issues
                .iter()
                .any(|x| x.contains("忽略名单") || x.contains("分组太多") || x.contains("分组太少"));
            if fatal {
                break;
            }
            groups = Some(number_design_groups(&parsed, &naming_names, rules, 1));
            for x in &issues {
                warnings.push(format!("方案命名提醒：{}", x));
            }
            break;
        }
        note = issues.join("；");
    }
    let mut groups: Vec<DesignGroup> = match groups {
        Some(g) if !g.is_empty() => g,
        _ => {
            return Err(SgError::new(
                "NO_RESULT",
                format!(
                    "大模型没有返回可用的分组方案{}。可以调整规则后重试。",
                    last_err.map(|e| format!("：{}", e.message)).unwrap_or_default()
                ),
            ));
        }
    };

    // 2) 分批归类
    let mut assignments: HashMap<i64, (String, String)> = HashMap::new();
    let raw_bs = config.regroup.batch_size as i64;
    let batch_size = raw_bs.clamp(8, 40).max(8) as usize;
    on_progress(
        0.28,
        &format!("分组方案已设计（{} 组），开始逐批归类…", groups.len()),
    );
    assign_games(
        &library,
        true,
        0.28,
        0.82,
        "正在归类游戏",
        batch_size,
        &groups,
        rules,
        db,
        &llm,
        &cancel,
        &mut assignments,
        &mut warnings,
        on_progress,
    )
    .await?;

    // 3) 未归类游戏：先尝试补充新组，再强制就近归类
    let unassigned = |assignments: &HashMap<i64, (String, String)>, list: &[OwnedGame]| -> Vec<OwnedGame> {
        list.iter()
            .filter(|g| {
                assignments
                    .get(&g.appid)
                    .map(|a| a.0.is_empty())
                    .unwrap_or(true)
            })
            .cloned()
            .collect()
    };
    let mut leftovers = unassigned(&assignments, &library);
    let mut extra_group_names: Vec<String> = Vec::new();
    if !leftovers.is_empty() {
        on_progress(0.84, &format!("{} 款游戏暂未归类，尝试补充新分组…", leftovers.len()));
        let mut extra: Vec<DesignGroup> = Vec::new();
        let mut extra_note = String::new();
        for attempt in 0..2 {
            check_abort(&cancel)?;
            let user = build_regroup_extra_groups_prompt(&groups, &leftovers, rules, db, &naming_names, &extra_note);
            let content_res = call_chat(
                &llm,
                REGROUP_EXTRA_GROUPS_SYSTEM_PROMPT,
                &user,
                Some(0.3),
                None,
                cancel.clone(),
            )
            .await;
            let step: Result<Vec<DesignGroup>, SgError> = match content_res {
                Err(e) => Err(e),
                Ok(content) => (|| -> Result<Vec<DesignGroup>, SgError> {
                let parsed = parse_design_payload(&content)?;
                let current_names: Vec<String> = groups.iter().map(|g| g.name.clone()).collect();
                let candidates: Vec<DesignGroup> = parsed
                    .into_iter()
                    .filter(|g| resolve_existing_group_name(&g.name, &current_names).is_empty())
                    .filter(|g| !preserve_names.iter().any(|p| p.trim() == g.name))
                    .take(4)
                    .collect();
                let opts = ValidateDesignOpts {
                    naming_names: &naming_names,
                    rules,
                    preserve_names: &preserve_names,
                    min_groups: 0,
                    max_groups: 4,
                };
                let issues = validate_design(&candidates, &opts);
                if !issues.is_empty() && attempt == 0 {
                    return Err(SgError::new("RETRY_DESIGN", format!("上一轮补充的分组有问题：{}。请修正后重新输出。", issues.join("；"))));
                }
                for x in &issues {
                    warnings.push(format!("补充分组提醒：{}", x));
                }
                Ok(number_design_groups(&candidates, &naming_names, rules, next_series_serial(&groups)))
                })(),
            };
            match step {
                Ok(list) => {
                    extra = list;
                    break;
                }
                Err(e) => {
                    if e.code == "CANCELLED" {
                        return Err(e);
                    }
                    if e.code == "RETRY_DESIGN" {
                        extra_note = e.message;
                    } else {
                        extra_note = format!("上一次输出无法解析（{}），请只输出符合格式的 JSON。", e.message);
                    }
                }
            }
        }
        if !extra.is_empty() {
            let names: Vec<String> = extra.iter().map(|g| g.name.clone()).collect();
            groups.extend(extra.iter().cloned());
            extra_group_names.extend(names);
            assign_games(
                &leftovers,
                true,
                0.86,
                0.91,
                "正在把未归类游戏分到补充分组",
                batch_size,
                &groups,
                rules,
                db,
                &llm,
                &cancel,
                &mut assignments,
                &mut warnings,
                on_progress,
            )
            .await?;
            leftovers = unassigned(&assignments, &leftovers);
        }
        if !leftovers.is_empty() {
            on_progress(0.92, &format!("让模型为剩余 {} 款游戏选择最接近的分组…", leftovers.len()));
            assign_games(
                &leftovers,
                false,
                0.92,
                0.96,
                "正在为剩余游戏选择最接近的分组",
                batch_size,
                &groups,
                rules,
                db,
                &llm,
                &cancel,
                &mut assignments,
                &mut warnings,
                on_progress,
            )
            .await?;
            let still = unassigned(&assignments, &leftovers);
            for g in &still {
                assignments.insert(
                    g.appid,
                    (
                        groups[0].name.clone(),
                        "模型未能判断归属，暂归入方案第一组，请核对".into(),
                    ),
                );
            }
            if !still.is_empty() {
                warnings.push(format!(
                    "{} 款游戏无法判断归属，已暂归入「{}」，请核对",
                    still.len(),
                    groups[0].name
                ));
            }
        }
    }

    // 4) 汇总方案
    on_progress(0.97, "汇总分组方案…");
    let group_names_set: HashSet<String> = groups.iter().map(|g| g.name.clone()).collect();
    let mut by_group: HashMap<String, Vec<Value>> = HashMap::new();
    for g in &groups {
        by_group.entry(g.name.clone()).or_default();
    }
    for game in &library {
        let (gname, reason) = match assignments.get(&game.appid) {
            Some((g, r)) => {
                let name = if group_names_set.contains(g) {
                    g.clone()
                } else {
                    groups[0].name.clone()
                };
                (name, r.clone())
            }
            None => (groups[0].name.clone(), String::new()),
        };
        by_group.entry(gname).or_default().push(json!({
            "appid": game.appid,
            "name": game.name,
            "playtime": game.playtime,
            "family": game.family,
            "reason": reason,
        }));
    }
    let mut final_groups: Vec<Value> = Vec::new();
    for g in &groups {
        let mut members = by_group.get(&g.name).cloned().unwrap_or_default();
        if members.is_empty() {
            continue;
        }
        members.sort_by(|a, b| {
            let an = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let bn = b.get("name").and_then(|v| v.as_str()).unwrap_or("");
            cmp_name(an, bn).then(
                a.get("appid")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
                    .cmp(&b.get("appid").and_then(|v| v.as_i64()).unwrap_or(0)),
            )
        });
        let count = members.len();
        final_groups.push(json!({
            "name": g.name,
            "description": g.description,
            "members": members,
            "count": count,
        }));
    }
    final_groups.sort_by(|a, b| {
        let an = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let bn = b.get("name").and_then(|v| v.as_str()).unwrap_or("");
        cmp_name(an, bn)
    });
    let total_assigned: usize = final_groups
        .iter()
        .map(|g| g.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as usize)
        .sum();
    if total_assigned != library.len() {
        return Err(SgError::new(
            "INTERNAL",
            format!(
                "方案汇总后游戏数不一致（{}/{}），请重新生成。",
                total_assigned,
                library.len()
            ),
        ));
    }

    let old_set: HashSet<String> = old_names.iter().cloned().collect();
    let new_names: Vec<String> = final_groups
        .iter()
        .filter_map(|g| g.get("name").and_then(|v| v.as_str()).map(String::from))
        .collect();
    let new_set: HashSet<String> = new_names.iter().cloned().collect();
    let created_groups: Vec<String> = new_names.iter().filter(|n| !old_set.contains(*n)).cloned().collect();
    let reused_groups: Vec<String> = new_names.iter().filter(|n| old_set.contains(*n)).cloned().collect();
    let deleted_groups: Vec<String> = old_names.iter().filter(|n| !new_set.contains(*n)).cloned().collect();
    let meta_stats = collect_meta_stats(db, &library);
    if meta_stats.missing > 0 {
        warnings.push(format!(
            "有 {} 款游戏缺少商店资料，本次主要按游戏名称判断，结果可能有偏差。",
            meta_stats.missing
        ));
    }

    let base_sig = if live.base_sig.is_empty() {
        collections_signature(&managed)
    } else {
        live.base_sig.clone()
    };
    let provider = crate::config::provider_label(&llm);
    let plan = json!({
        "id": short_id(),
        "createdAt": now_iso(),
        "rules": rules,
        "engine": provider,
        "model": llm.model,
        "baseSig": base_sig,
        "librarySig": library_signature(db, config),
        "oldGroupNames": old_names,
        "groups": final_groups,
        "stats": {
            "totalGames": library.len(),
            "groupCount": new_names.len(),
            "createdGroups": created_groups,
            "reusedGroups": reused_groups,
            "deletedGroups": deleted_groups,
            "extraGroups": extra_group_names,
            "metaMissing": meta_stats.missing,
            "familyCount": library.iter().filter(|g| g.family).count(),
        },
        "warnings": warnings,
    });
    on_progress(1.0, "分组方案已生成");
    Ok(plan)
}

fn validate_regroup_config(config: &Config) -> Result<(), SgError> {
    if config.steam_id64.trim().is_empty() {
        return Err(SgError::new(
            "NEED_STEAM_ID",
            "还没有填写 SteamID64。请先到「设置」填写并扫描一次。",
        ));
    }
    if config.llm.base_url.trim().is_empty() || config.llm.model.trim().is_empty() {
        return Err(SgError::new(
            "NEED_LLM",
            "大模型配置不完整（缺少接口地址或模型名称），请先到「设置」补全。",
        ));
    }
    Ok(())
}

fn normalize_rules_text(rules: &str) -> String {
    rules.replace("\r\n", "\n").trim().to_string()
}

fn validate_rules(rules: &str, allow_empty: bool) -> Result<String, SgError> {
    let t = normalize_rules_text(rules);
    if !allow_empty && t.is_empty() {
        return Err(SgError::new("NEED_RULES", "请先写下你的分组规则。"));
    }
    if t.chars().count() > MAX_RULES_LENGTH {
        return Err(SgError::new(
            "RULES_TOO_LONG",
            format!(
                "分组规则太长了（{} 字，最多 {} 字），请精简。",
                t.chars().count(),
                MAX_RULES_LENGTH
            ),
        ));
    }
    Ok(t)
}

fn backups_root(data_dir: &Path) -> std::path::PathBuf {
    std::env::var("SG_BACKUP_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| backup_root_of(data_dir))
}

/* ---------------- 后台任务 ---------------- */

/// 规则生成任务主体（对应 Node regroupPlanJob）。
pub async fn regroup_plan_job(job: &JobHandle, data_dir: &Path, rules: &str) -> Result<String, SgError> {
    let rule_text = normalize_rules_text(rules);
    if rule_text.is_empty() {
        return Err(SgError::new("NEED_RULES", "请先写下你的分组规则，再生成方案。"));
    }
    if rule_text.chars().count() > MAX_RULES_LENGTH {
        return Err(SgError::new(
            "RULES_TOO_LONG",
            format!(
                "分组规则太长了（{} 字，最多 {} 字），请精简。",
                rule_text.chars().count(),
                MAX_RULES_LENGTH
            ),
        ));
    }
    job.throw_if_cancelled()?;
    let config = load_config(data_dir);
    validate_regroup_config(&config)?;
    let mut db = load_db(data_dir);
    let library = library_for_regroup(&db, &config);
    if library.is_empty() {
        return Err(SgError::new(
            "EMPTY_LIBRARY",
            "库存里还没有游戏。请先在设置里填好 Steam 连接并扫描一次。",
        ));
    }
    let preserve_names = config.ignore_collections.clone();

    job.update("check", 2.0, "读取当前 Steam 分组…");
    let live = (|| -> Result<LiveState, SgError> {
        let paths = cloud_storage_paths(None, Some(&config.steam_id64), None).map_err(|e| {
            let msg = if e.code == "NO_CLOUDSTORAGE" {
                e.message
            } else {
                format!("无法读取 Steam 分组文件：{}", e.message)
            };
            SgError::new(if e.code.is_empty() { "NO_CLOUDSTORAGE" } else { &e.code }, msg)
        })?;
        let (_state, managed) = read_managed_collections(&paths, &preserve_names).map_err(|e| {
            let msg = if e.code == "NO_CLOUDSTORAGE" {
                e.message
            } else {
                format!("无法读取 Steam 分组文件：{}", e.message)
            };
            SgError::new(if e.code.is_empty() { "NO_CLOUDSTORAGE" } else { &e.code }, msg)
        })?;
        let base_sig = collections_signature(&managed);
        Ok(LiveState { managed, base_sig })
    })()?;

    // 规则持久化（生成失败也保留用户输入，方便调整）
    save_config(data_dir, &json!({ "regroup": { "rules": rule_text } }))?;

    // 缺资料的按预算补抓
    let mut extra_warnings: Vec<String> = Vec::new();
    let need_meta: Vec<i64> = library
        .iter()
        .filter(|g| {
            let entry = db.get("metaCache").and_then(|c| c.get(g.appid.to_string()));
            !meta_is_fresh(entry)
        })
        .map(|g| g.appid)
        .collect();
    job.throw_if_cancelled()?;
    if !need_meta.is_empty() {
        let raw = config.regroup.meta_budget as i64;
        let budget = if raw == 0 { 80 } else { raw.clamp(0, 300) } as u32;
        job.update(
            "meta",
            5.0,
            &format!(
                "补全游戏资料（缺 {} 款，本轮最多抓 {} 款）…",
                need_meta.len(),
                (need_meta.len() as u32).min(budget)
            ),
        );
        let mut db_for_meta = db.clone();
        let r = ensure_metas(&need_meta, &mut db_for_meta, budget, Some(job), |used, total| {
            job.update(
                "meta",
                5.0 + (used as f64 / (total.max(1)) as f64) * 13.0,
                &format!("补全游戏资料（本轮 {}/{}）…", used, total),
            );
        })
        .await?;
        // 只合并 metaCache，避免覆盖并发写入
        let mut latest = load_db(data_dir);
        if let (Some(root), Some(cache)) = (latest.as_object_mut(), db_for_meta.get("metaCache")) {
            root.insert("metaCache".into(), cache.clone());
            save_db(data_dir, &latest)?;
        }
        db = load_db(data_dir);
        if r.truncated {
            extra_warnings.push(format!(
                "本轮资料补全额度（{} 款）已用完，还有游戏缺少商店资料；本次先按名称判断，再生成一次会继续补全。",
                budget
            ));
        }
    }

    job.throw_if_cancelled()?;
    job.update("design", 20.0, "正在让大模型设计分组方案…");
    let config_now = load_config(data_dir);
    let job_for_progress = job.clone();
    let on_progress = move |frac: f64, msg: &str| {
        let f = frac.clamp(0.0, 1.0);
        let stage = if f < 0.28 { "design" } else { "assign" };
        job_for_progress.update(stage, 20.0 + (f * 76.0).floor(), msg);
    };
    let plan = generate_regroup_plan_data(
        &config_now,
        &db,
        &rule_text,
        Some(live),
        Some(job.cancel_receiver()),
        &on_progress,
    )
    .await?;
    let mut plan = plan;
    if is_steam_running() {
        extra_warnings.push("生成方案时检测到 Steam 正在运行：写入前请先从系统托盘完全退出 Steam。".into());
    }
    let existing_warnings = plan
        .get("warnings")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut all_warnings: Vec<Value> = extra_warnings.into_iter().map(Value::String).collect();
    all_warnings.extend(existing_warnings);
    if let Some(o) = plan.as_object_mut() {
        o.insert("warnings".into(), Value::Array(all_warnings));
    }
    job.throw_if_cancelled()?;

    let mut latest = load_db(data_dir);
    if let Some(root) = latest.as_object_mut() {
        root.insert("regroupPlan".into(), plan.clone());
    }
    save_db(data_dir, &latest)?;

    let st = plan.get("stats").cloned().unwrap_or_else(|| json!({}));
    let arr_len = |k: &str| st.get(k).and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
    let msg = format!(
        "分组方案已生成：{} 款游戏 → {} 个分组（沿用旧组名 {} 个、新建 {} 个；写入后会清理 {} 个旧分组）。请在下方预览，确认后再写入 Steam。",
        st.get("totalGames").and_then(|v| v.as_i64()).unwrap_or(0),
        st.get("groupCount").and_then(|v| v.as_i64()).unwrap_or(0),
        arr_len("reusedGroups"),
        arr_len("createdGroups"),
        arr_len("deletedGroups"),
    );
    Ok(msg)
}

/// 启动规则生成任务（对应 Node startRegroupPlan）。
pub fn start_regroup_plan(data_dir: &Path, body: &Value) -> Result<Value, SgError> {
    let rules_raw = body.get("rules").and_then(|v| v.as_str()).unwrap_or("");
    let rules = normalize_rules_text(rules_raw);
    if rules.is_empty() {
        return Err(SgError::new("NEED_RULES", "请先写下你的分组规则，再生成方案。"));
    }
    if rules.chars().count() > MAX_RULES_LENGTH {
        return Err(SgError::new(
            "RULES_TOO_LONG",
            format!(
                "分组规则太长了（{} 字，最多 {} 字），请精简。",
                rules.chars().count(),
                MAX_RULES_LENGTH
            ),
        ));
    }
    let config = load_config(data_dir);
    validate_regroup_config(&config)?;
    let dir = data_dir.to_path_buf();
    run_job_result("regroup-plan", IfBusy::Reject, move |job| async move {
        job.update("start", 1.0, "准备按规则重新分组…");
        let msg = regroup_plan_job(&job, &dir, &rules).await?;
        job.set_state(build_state(&dir));
        Ok(Some(msg))
    })
}

/* ---------------- 应用方案 / 备份恢复 / 规则保存 ---------------- */

pub fn save_regroup_rules(data_dir: &Path, rules: Option<&Value>) -> Result<Value, SgError> {
    let raw = match rules {
        Some(Value::String(s)) => s.as_str(),
        Some(Value::Null) | None => "",
        Some(other) => {
            let owned = other.to_string();
            let t = validate_rules(&owned, false)?;
            save_config(data_dir, &json!({ "regroup": { "rules": t } }))?;
            return Ok(build_state(data_dir));
        }
    };
    let rule_text = validate_rules(raw, false)?;
    save_config(data_dir, &json!({ "regroup": { "rules": rule_text } }))?;
    Ok(build_state(data_dir))
}

/// 把本地分组状态与 profile 调整到“刚写完分组”的状态：所有已分组游戏归档，清空旧建议。
fn sync_after_full_reset(
    db: &mut Value,
    collections: &[CollectionSummary],
    now: &str,
    plan_groups: Option<&[Value]>,
) {
    let groups: Vec<Value> = collections
        .iter()
        .filter(|c| !c.appids.is_empty())
        .map(|c| json!({ "name": c.name, "appids": c.appids }))
        .collect();
    let mut suggested_once: Map<String, Value> = Map::new();
    for g in &groups {
        if let Some(appids) = g.get("appids").and_then(|v| v.as_array()) {
            for id in appids {
                let key = match id {
                    Value::Number(n) => n.to_string(),
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                suggested_once.insert(key, json!(now));
            }
        }
    }
    let mut profiles: Map<String, Value> = Map::new();
    if let Some(pgs) = plan_groups {
        for pg in pgs {
            let name = pg.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if name.is_empty() {
                continue;
            }
            let Some(g) = groups.iter().find(|g| g.get("name").and_then(|v| v.as_str()) == Some(name)) else {
                continue;
            };
            let appids: Vec<i64> = g
                .get("appids")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(num_value).collect())
                .unwrap_or_default();
            profiles.insert(
                name.to_string(),
                json!({
                    "description": pg.get("description").and_then(|v| v.as_str()).unwrap_or(""),
                    "descSource": "regroup",
                    "descAt": now,
                    "descSig": member_sig(&appids),
                    "expectation": "",
                    "expectationAt": "",
                }),
            );
        }
    }
    let root = db.as_object_mut().unwrap();
    root.insert("groups".into(), Value::Array(groups));
    root.insert("suggestions".into(), json!({}));
    root.insert("suggestedOnce".into(), Value::Object(suggested_once));
    root.insert("groupProfiles".into(), Value::Object(profiles));
}

/// 纯函数：对比重置前（Steam 实时分组）与方案，算出每款游戏要执行的改动，供「撤销这次重置」反做。
pub fn build_regroup_changes(
    before: &[ManagedCollection],
    desired: &[DesiredCollection],
    games: &Value,
) -> Vec<Value> {
    let mut before_map: HashMap<i64, Vec<String>> = HashMap::new();
    for c in before {
        for id in &c.appids {
            let entry = before_map.entry(*id).or_default();
            if !entry.contains(&c.name) {
                entry.push(c.name.clone());
            }
        }
    }
    let name_of = |appid: i64| -> String {
        games
            .get(appid.to_string())
            .and_then(|g| g.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    let mut target_set: HashSet<i64> = HashSet::new();
    let mut changes: Vec<Value> = Vec::new();
    for g in desired {
        for appid in &g.appids {
            target_set.insert(*appid);
            let prev = before_map.get(appid).cloned().unwrap_or_default();
            if prev.len() == 1 && prev[0] == g.name {
                continue;
            }
            let from: Vec<String> = prev.iter().filter(|n| **n != g.name).cloned().collect();
            changes.push(json!({
                "appid": appid,
                "name": name_of(*appid),
                "type": if !prev.is_empty() { "move" } else { "add" },
                "toGroup": g.name,
                "fromGroups": from,
            }));
        }
    }
    let mut before_ids: Vec<i64> = before_map.keys().copied().collect();
    before_ids.sort();
    for appid in before_ids {
        let prev = before_map.get(&appid).cloned().unwrap_or_default();
        if target_set.contains(&appid) || prev.is_empty() {
            continue;
        }
        changes.push(json!({
            "appid": appid,
            "name": name_of(appid),
            "type": "remove",
            "toGroup": "",
            "fromGroups": prev,
        }));
    }
    changes
}

/// 确认写入：重置现有自定义分组为方案中的分组（保留忽略名单里的分组）。
pub async fn apply_regroup_plan_with_dir(data_dir: &Path, plan_id: Option<&str>) -> Result<Value, SgError> {
    if is_job_active() {
        return Err(SgError::new(
            "JOB_BUSY",
            "有任务正在进行（扫描/分析/生成方案），请等它完成后再写入。",
        ));
    }
    let config = load_config(data_dir);
    if config.steam_id64.trim().is_empty() {
        return Err(SgError::new("NEED_STEAM_ID", "还没有填写 SteamID64，无法写入。"));
    }
    let mut db = load_db(data_dir);
    let plan = match db.get("regroupPlan") {
        Some(p) if p.is_object() => p.clone(),
        _ => {
            return Err(SgError::new(
                "NO_PLAN",
                "还没有可写入的分组方案，请先生成方案。",
            ))
        }
    };
    let plan_groups: Vec<Value> = plan
        .get("groups")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if plan_groups.is_empty() {
        return Err(SgError::new(
            "NO_PLAN",
            "还没有可写入的分组方案，请先生成方案。",
        ));
    }
    let plan_id_in_db = plan.get("id").and_then(|v| v.as_str()).unwrap_or("");
    if let Some(pid) = plan_id.filter(|s| !s.is_empty()) {
        if pid != plan_id_in_db {
            return Err(SgError::new(
                "STALE_PLAN",
                "分组方案已更新，请刷新页面确认后再写入。",
            ));
        }
    }
    let plan_lib_sig = plan.get("librarySig").and_then(|v| v.as_str()).unwrap_or("");
    if !plan_lib_sig.is_empty() && plan_lib_sig != library_signature(&db, &config) {
        return Err(SgError::new(
            "STALE_PLAN",
            "生成方案后库存发生了变化（未分组游戏、忽略名单或扫描结果变了），请重新生成方案。",
        ));
    }

    let preserve_names = config.ignore_collections.clone();
    let paths = cloud_storage_paths(None, Some(&config.steam_id64), None)?;
    let (_state, managed) = read_managed_collections(&paths, &preserve_names)?;
    let live_sig = collections_signature(&managed);
    let plan_base_sig = plan.get("baseSig").and_then(|v| v.as_str()).unwrap_or("");
    if !plan_base_sig.is_empty() && plan_base_sig != live_sig {
        return Err(SgError::new(
            "STALE_PLAN",
            "生成方案后 Steam 里的分组发生了变化（可能你在 Steam 里改过，或刚同步了新数据），请重新生成方案再写入。",
        ));
    }

    let desired: Vec<DesiredCollection> = plan_groups
        .iter()
        .map(|g| {
            let name = g.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let appids: Vec<i64> = g
                .get("members")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|m| m.get("appid").and_then(num_value)).collect())
                .unwrap_or_default();
            DesiredCollection {
                id: None,
                name,
                appids,
            }
        })
        .collect();
    let total_games: usize = desired.iter().map(|g| g.appids.len()).sum();
    let games = db.get("games").cloned().unwrap_or_else(|| json!({}));
    let changes = build_regroup_changes(&managed, &desired, &games);
    let local_undo = json!({
        "suggestions": db.get("suggestions").cloned().unwrap_or_else(|| json!({})),
        "suggestedOnce": db.get("suggestedOnce").cloned().unwrap_or_else(|| json!({})),
        "groupProfiles": db.get("groupProfiles").cloned().unwrap_or_else(|| json!({})),
    });
    let res = write_steam_collections(&WriteOptions {
        paths: paths.clone(),
        desired: desired.clone(),
        preserve_names: preserve_names.clone(),
        reason: format!("按规则重置并重新分组（{} 组 / {} 款）", desired.len(), total_games),
        backup_root: backups_root(data_dir),
        require_closed: true,
        now_seconds: None,
    })?;

    let now = now_iso();
    sync_after_full_reset(&mut db, &res.collections, &now, Some(&plan_groups));
    {
        let root = db.as_object_mut().unwrap();
        root.insert("collectionsSource".into(), json!("cloudstorage"));
        if !paths.account_id.is_empty() {
            root.insert("collectionsUserId".into(), json!(paths.account_id));
        }
        root.insert("regroupPlan".into(), Value::Null);
    }
    let backup_id = res.backup.as_ref().map(|b| b.id.clone()).unwrap_or_default();
    let entry = json!({
        "id": short_id(),
        "at": now,
        "kind": "regroup",
        "summary": format!(
            "按规则重置并重新分组：{} 个分组、{} 款游戏；新建组名 {} 个、更新 {} 个、删除旧组 {} 个",
            desired.len(),
            total_games,
            res.stats.created.len(),
            res.stats.updated.len(),
            res.stats.deleted.len()
        ),
        "backupId": backup_id,
        "createdGroups": res.stats.created,
        "updatedGroups": res.stats.updated,
        "deletedGroups": res.stats.deleted,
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

    let msg = if res.changed {
        format!(
            "已重置并写入 Steam：{} 个分组、{} 款游戏{}。",
            desired.len(),
            total_games,
            if backup_id.is_empty() {
                String::new()
            } else {
                format!("；原分组已备份（{}），可在「记录与备份」页恢复", backup_id)
            }
        )
    } else {
        "当前 Steam 分组已经和方案完全一致，无需改动（本地记录已同步）。".into()
    };
    Ok(json!({
        "ok": true,
        "state": build_state(data_dir),
        "message": msg,
        "changed": res.changed,
        "backupId": backup_id,
    }))
}

pub async fn apply_regroup_plan(plan_id: Option<&str>) -> Result<Value, SgError> {
    apply_regroup_plan_with_dir(&default_data_dir(), plan_id).await
}

pub fn discard_regroup_plan(data_dir: &Path) -> Result<Value, SgError> {
    if is_job_active() {
        return Err(SgError::new(
            "JOB_BUSY",
            "有任务正在进行，等它完成后再放弃方案。",
        ));
    }
    let mut db = load_db(data_dir);
    if let Some(root) = db.as_object_mut() {
        root.insert("regroupPlan".into(), Value::Null);
    }
    save_db(data_dir, &db)?;
    Ok(json!({
        "ok": true,
        "state": build_state(data_dir),
        "message": "已放弃当前方案（没有改动 Steam）。",
    }))
}

/// 从本地备份恢复分组（走同一套安全写入，恢复前也会再备份当前状态）。
pub fn restore_backup_to_steam_with_dir(data_dir: &Path, body: &Value) -> Result<Value, SgError> {
    if is_job_active() {
        return Err(SgError::new(
            "JOB_BUSY",
            "有任务正在进行（扫描/分析/生成方案），请等它完成后再恢复备份。",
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
    let backup_id = body.get("backupId").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let paths = cloud_storage_paths(None, Some(&config.steam_id64), None)?;
    let res = restore_steam_backup(&RestoreOptions {
        backup_id,
        paths: paths.clone(),
        preserve_names,
        backup_root: backups_root(data_dir),
        require_closed: true,
    })
    .map_err(|e| {
        let code = if e.code.is_empty() { "BAD_BACKUP" } else { &e.code };
        SgError::new(code, e.message)
    })?;

    let mut db = load_db(data_dir);
    let now = now_iso();
    sync_after_full_reset(&mut db, &res.write.collections, &now, None);
    {
        let root = db.as_object_mut().unwrap();
        root.insert("collectionsSource".into(), json!("cloudstorage"));
        let acct = steam_id64_to_account_id(&config.steam_id64);
        if !acct.is_empty() {
            root.insert("collectionsUserId".into(), json!(acct));
        } else if !paths.account_id.is_empty() {
            root.insert("collectionsUserId".into(), json!(paths.account_id));
        }
        root.insert("regroupPlan".into(), Value::Null);
    }
    let backup_id_new = res.write.backup.as_ref().map(|b| b.id.clone()).unwrap_or_default();
    let groups = db.get("groups").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
    let games: usize = db
        .get("groups")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .map(|g| g.get("appids").and_then(|v| v.as_array()).map(|x| x.len()).unwrap_or(0))
                .sum()
        })
        .unwrap_or(0);
    let changed = res.write.changed;
    let restored_from = res.restored_from.clone();
    let entry = json!({
        "id": short_id(),
        "at": now,
        "kind": "restore",
        "summary": format!(
            "从备份 {} 恢复：{} 个分组、{} 款游戏{}",
            restored_from,
            groups,
            games,
            if changed { "" } else { "（与当前一致，无需改动）" }
        ),
        "backupId": backup_id_new,
    });
    {
        let root = db.as_object_mut().unwrap();
        let mut applies = root.get("applies").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        applies.insert(0, entry);
        applies.truncate(30);
        root.insert("applies".into(), Value::Array(applies));
    }
    save_db(data_dir, &db)?;
    let msg = if changed {
        format!(
            "已从备份 {} 恢复 Steam 分组：{} 个分组、{} 款游戏{}。",
            restored_from,
            groups,
            games,
            if backup_id_new.is_empty() {
                String::new()
            } else {
                format!("；恢复前的分组也已备份（{}）", backup_id_new)
            }
        )
    } else {
        format!("当前 Steam 分组已经与备份 {} 一致，无需改动。", restored_from)
    };
    Ok(json!({
        "ok": true,
        "state": build_state(data_dir),
        "message": msg,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 只存在于「忽略的分组」里的游戏不进入自动分组游戏库；同时在正常分组里的照常参与。
    #[test]
    fn library_for_regroup_skips_games_only_in_ignored_groups() {
        let db = json!({
            "games": {
                "1": { "name": "Alpha" },
                "2": { "name": "Beta" },
                "3": { "name": "Gamma" },
                "4": { "name": "Delta" },
            },
            "groups": [
                { "name": "01 | Action", "appids": [1, 3] },
                { "name": "收藏夹", "appids": [2, 3] },
            ],
            "ignoredGames": { "4": { "appid": 4 } },
        });
        let cfg = Config::default();
        let ids: Vec<i64> = library_for_regroup(&db, &cfg).into_iter().map(|g| g.appid).collect();
        // 2 只在「收藏夹」里被排除；4 被手动忽略；1、3 有正常分组
        assert_eq!(ids, vec![1, 3]);

        // 把「收藏夹」从忽略名单移除后，2 立刻回到游戏库
        let mut cfg2 = cfg.clone();
        cfg2.ignore_collections = vec!["已隐藏".into()];
        let ids2: Vec<i64> = library_for_regroup(&db, &cfg2).into_iter().map(|g| g.appid).collect();
        assert_eq!(ids2, vec![1, 2, 3]);
    }
}

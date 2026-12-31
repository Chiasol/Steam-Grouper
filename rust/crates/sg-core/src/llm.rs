//! 建议引擎（对应 Node 版 engine.js）：提示词拼装、OpenAI 兼容调用、输出解析、懒保留复核、规则引擎。

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::config::LlmConfig;
use crate::error::SgError;
use crate::naming::{
    analyze_naming_style, describe_naming_convention, is_generic_tag, pick_new_group_name,
    resolve_existing_group_name,
};
use crate::net::post_json;
use crate::prompts;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupExample {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupPrompt {
    pub name: String,
    pub total: usize,
    #[serde(default)]
    pub examples: Vec<GroupExample>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GamePrompt {
    pub appid: i64,
    pub name: String,
    /// 分钟
    pub playtime: i64,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub current_groups: Vec<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub desc: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub appid: i64,
    pub group: String,
    pub is_new_group: bool,
    pub confidence: String,
    pub reason: String,
    #[serde(default)]
    pub engine: String,
}

pub fn build_groups_text(groups: &[GroupPrompt]) -> String {
    if groups.is_empty() {
        return "（暂无分组。请按游戏特点自行提出 3–6 个分组，所有建议都标 new_group=true）".into();
    }
    groups
        .iter()
        .map(|g| {
            let ex = if g.examples.is_empty() {
                "暂无".to_string()
            } else {
                g.examples.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join("、")
            };
            format!("- {}（共 {} 款；示例：{}）", g.name, g.total, ex)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn build_games_text(games: &[GamePrompt]) -> String {
    games
        .iter()
        .map(|c| {
            let mut parts = vec![
                format!("appid={}", c.appid),
                format!("名称={}", c.name),
                format!("时长={:.1}h", c.playtime as f64 / 60.0),
            ];
            if c.mode == "grouped" {
                let cur = if c.current_groups.is_empty() {
                    "未知".to_string()
                } else {
                    c.current_groups.join("/")
                };
                parts.push(format!("当前分组={}", cur));
            }
            if !c.genres.is_empty() {
                parts.push(format!("类型={}", c.genres.join("/")));
            }
            if !c.tags.is_empty() {
                parts.push(format!("标签={}", c.tags.join("/")));
            }
            if !c.desc.is_empty() {
                parts.push(format!("简介={}", c.desc));
            }
            format!("- {}", parts.join(" | "))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 底层 OpenAI 兼容 /chat/completions 调用，返回助手回复的纯文本。
pub async fn call_chat(
    llm: &LlmConfig,
    system: &str,
    user: &str,
    temperature: Option<f64>,
    timeout_ms: Option<u64>,
    cancel: Option<watch::Receiver<bool>>,
) -> Result<String, SgError> {
    let base = llm.base_url.trim().trim_end_matches('/').to_string();
    if base.is_empty() {
        return Err(SgError::new("LLM_CONFIG", "未填写大模型接口地址（Base URL）"));
    }
    if llm.model.trim().is_empty() {
        return Err(SgError::new("LLM_CONFIG", "未填写模型名称"));
    }
    let url = format!("{}/chat/completions", base);
    let auth = if llm.api_key.trim().is_empty() {
        String::new()
    } else {
        format!("Bearer {}", llm.api_key.trim())
    };
    let mut headers: Vec<(&str, &str)> = vec![("Content-Type", "application/json")];
    if !auth.is_empty() {
        headers.push(("Authorization", &auth));
    }
    let temp = temperature
        .or(Some(llm.temperature))
        .filter(|t| t.is_finite())
        .unwrap_or(0.2);
    let mut messages: Vec<Value> = Vec::new();
    if !system.is_empty() {
        messages.push(json!({ "role": "system", "content": system }));
    }
    messages.push(json!({ "role": "user", "content": user }));
    let body = json!({
        "model": llm.model.trim(),
        "temperature": temp,
        "stream": false,
        "messages": messages,
    });
    let timeout = timeout_ms.unwrap_or(llm.timeout_ms).max(1000);

    let (status, text) = post_json(&url, &headers, &body, timeout, cancel).await.map_err(|e| {
        if e.code == "CANCELLED" {
            e
        } else {
            SgError::new("LLM_NETWORK", e.message)
        }
    })?;
    if !(200..300).contains(&status) {
        let short: String = text.chars().take(300).collect();
        return Err(SgError::new(
            "LLM_HTTP",
            format!("大模型接口返回 {}：{}", status, short),
        ));
    }
    let json: Value = serde_json::from_str(&text).map_err(|_| {
        SgError::new(
            "LLM_HTTP",
            "大模型接口返回的不是 JSON，请检查 Base URL 是否填对（应形如 https://…/v1）",
        )
    })?;
    let content = json
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str());
    match content {
        Some(c) if !c.trim().is_empty() => Ok(c.to_string()),
        _ => Err(SgError::new(
            "LLM_HTTP",
            "大模型没有返回内容，请检查模型名称与账户余额",
        )),
    }
}

/// 调用分类建议的大模型接口（使用用户可自定义的提示词）。
pub async fn call_llm(
    llm: &LlmConfig,
    groups: &[GroupPrompt],
    games: &[GamePrompt],
    note: Option<&str>,
    cancel: Option<watch::Receiver<bool>>,
) -> Result<String, SgError> {
    let system = if llm.system_prompt.trim().is_empty() {
        prompts::DEFAULT_SYSTEM_PROMPT
    } else {
        llm.system_prompt.trim()
    };
    let template = if llm.user_prompt_template.trim().is_empty() {
        prompts::DEFAULT_USER_TEMPLATE
    } else {
        llm.user_prompt_template.trim()
    };
    let mut user_content = template
        .replace("{{groups}}", &build_groups_text(groups))
        .replace("{{games}}", &build_games_text(games));
    let names: Vec<String> = groups.iter().map(|g| g.name.clone()).collect();
    let naming_block = describe_naming_convention(&names);
    if !naming_block.is_empty() {
        user_content.push_str("\n\n");
        user_content.push_str(&naming_block);
    }
    if !llm.extra_rules.trim().is_empty() {
        user_content.push_str("\n\n【用户额外要求】\n");
        user_content.push_str(llm.extra_rules.trim());
    }
    if let Some(n) = note.filter(|n| !n.trim().is_empty()) {
        user_content.push_str("\n\n【补充要求】\n");
        user_content.push_str(n.trim());
    }
    call_chat(llm, system, &user_content, None, None, cancel).await
}

/// 从带代码块或前后废话的回复里抠出 JSON 并解析。
pub fn parse_json_loose(text: &str) -> Result<Value, SgError> {
    if text.trim().is_empty() {
        return Err(SgError::new("LLM_PARSE", "大模型返回为空"));
    }
    let mut t = text.trim();
    if let Some(rest) = t.strip_prefix("```json").or_else(|| t.strip_prefix("```JSON")).or_else(|| t.strip_prefix("```")) {
        t = rest.trim_start();
    }
    if let Some(stripped) = t.strip_suffix("```") {
        t = stripped;
    }
    let t = t.trim();
    let obj_start = t.find('{');
    let arr_start = t.find('[');
    let candidate = match (obj_start, arr_start) {
        (Some(o), a) if a.map(|x| o < x).unwrap_or(true) => match t.rfind('}') {
            Some(end) if end > o => &t[o..=end],
            _ => t,
        },
        (None, Some(a)) => match t.rfind(']') {
            Some(end) if end > a => &t[a..=end],
            _ => t,
        },
        (None, None) => t,
        (Some(_), Some(_)) => t,
        (Some(o), None) => match t.rfind('}') {
            Some(end) if end > o => &t[o..=end],
            _ => t,
        },
    };
    serde_json::from_str::<Value>(candidate).map_err(|_| SgError::new("LLM_PARSE", "大模型输出无法解析为 JSON"))
}

fn num_field(raw: &Value, keys: &[&str]) -> Option<i64> {
    for k in keys {
        match raw.get(*k) {
            Some(Value::Number(n)) => {
                if let Some(i) = n.as_i64() {
                    return Some(i);
                }
                if let Some(f) = n.as_f64() {
                    if f.is_finite() {
                        return Some(f as i64);
                    }
                }
            }
            Some(Value::String(s)) => {
                if let Ok(i) = s.trim().parse::<i64>() {
                    return Some(i);
                }
                if let Ok(f) = s.trim().parse::<f64>() {
                    if f.is_finite() {
                        return Some(f as i64);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn str_field_any<'a>(raw: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if let Some(s) = raw.get(*k).and_then(|v| v.as_str()) {
            return Some(s);
        }
    }
    None
}

/// 解析大模型输出为 Map<appid, suggestion>；容忍 ```json 代码块与前后废话。
pub fn parse_suggestion_payload(
    text: &str,
    appids: &[i64],
    group_names: &[String],
) -> Result<HashMap<i64, Suggestion>, SgError> {
    let data = parse_json_loose(text)?;
    let list: Option<&Vec<Value>> = if let Some(arr) = data.as_array() {
        Some(arr)
    } else {
        ["suggestions", "results", "items", "data", "games"]
            .iter()
            .find_map(|k| data.get(*k).and_then(|v| v.as_array()))
    };
    let Some(list) = list else {
        return Err(SgError::new(
            "LLM_PARSE",
            "大模型输出的 JSON 里没有 suggestions 数组",
        ));
    };
    let allowed: HashSet<i64> = appids.iter().copied().collect();
    let mut group_list: Vec<String> = Vec::new();
    for n in group_names {
        if !n.is_empty() && !group_list.contains(n) {
            group_list.push(n.clone());
        }
    }
    let existing: HashSet<&str> = group_list.iter().map(|s| s.as_str()).collect();
    let mut out: HashMap<i64, Suggestion> = HashMap::new();
    for raw in list {
        if !raw.is_object() {
            continue;
        }
        let Some(appid) = num_field(raw, &["appid", "appId", "id"]) else {
            continue;
        };
        if !allowed.contains(&appid) || out.contains_key(&appid) {
            continue;
        }
        let raw_group_full = str_field_any(raw, &["group", "collection", "category"])
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let raw_group: String = raw_group_full.chars().take(60).collect();
        if raw_group.trim().is_empty() {
            continue;
        }
        let canonical = resolve_existing_group_name(&raw_group, &group_list);
        let group = if canonical.is_empty() {
            raw_group.chars().take(40).collect::<String>()
        } else {
            canonical.clone()
        };
        let is_new_group = if existing.is_empty() { true } else { canonical.is_empty() };
        let mut confidence = raw
            .get("confidence")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_lowercase();
        if !matches!(confidence.as_str(), "high" | "medium" | "low") {
            confidence = "medium".into();
        }
        let reason_full = str_field_any(raw, &["reason", "why"]).unwrap_or("");
        let reason: String = collapse_ws(reason_full).chars().take(160).collect();
        out.insert(
            appid,
            Suggestion {
                appid,
                group,
                is_new_group,
                confidence,
                reason,
                engine: String::new(),
            },
        );
    }
    Ok(out)
}

/// 「懒得判断」的保留：以「没有更贴合 / 都不合适」之类理由把已分组游戏留在当前组。
fn lazy_keep_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(没有|无|没)(任何|什么|更|太|特别|完全)*(贴合|贴切|合适|适合|匹配|契合|搭(?:配)?|相近|相似|对应)|(都|均|全)(不太?|不够|并不|不)?(贴合|贴切|合适|适合|匹配|契合|搭(?:配)?|相近|相似)|不(太|够)?(贴合|贴切|合适|适合|匹配|契合|搭(?:配)?)").unwrap()
    })
}

pub fn is_lazy_keep(group: &str, reason: &str, current_groups: &[String]) -> bool {
    if group.is_empty() {
        return false;
    }
    if current_groups.is_empty() || !current_groups.iter().any(|c| c == group) {
        return false;
    }
    lazy_keep_re().is_match(reason)
}

// ---------------- 无大模型时的规则引擎 ----------------

pub fn game_tokens(genres: &[String], tags: &[String]) -> HashMap<String, f64> {
    let mut m: HashMap<String, f64> = HashMap::new();
    for g in genres {
        m.insert(format!("g:{}", g.to_lowercase()), 2.0);
    }
    for t in tags.iter().take(10) {
        m.entry(format!("t:{}", t.to_lowercase())).or_insert(1.0);
    }
    m
}

/// 候选游戏与一组样本游戏的余弦相似度（标签权重 1，类型权重 2）。
pub fn score_against_group(cand: &HashMap<String, f64>, member_metas: &[(&Vec<String>, &Vec<String>)]) -> f64 {
    if cand.is_empty() {
        return 0.0;
    }
    let mut gv: HashMap<String, f64> = HashMap::new();
    let mut n = 0usize;
    for (genres, tags) in member_metas {
        let t = game_tokens(genres, tags);
        if t.is_empty() {
            continue;
        }
        n += 1;
        for (k, w) in t {
            *gv.entry(k).or_insert(0.0) += w;
        }
    }
    if n == 0 {
        return 0.0;
    }
    for v in gv.values_mut() {
        *v /= n as f64;
    }
    let mut dot = 0.0;
    let mut cn = 0.0;
    let mut gn = 0.0;
    for (k, w) in cand {
        cn += w * w;
        if let Some(gw) = gv.get(k) {
            if *gw > 0.0 {
                dot += w * gw;
            }
        }
    }
    for v in gv.values() {
        gn += v * v;
    }
    let denom = cn.sqrt() * gn.sqrt();
    if denom <= 0.0 {
        0.0
    } else {
        dot / denom
    }
}

#[derive(Debug, Clone)]
pub struct RuleGroup {
    pub name: String,
    pub members: Vec<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct RuleMeta {
    pub genres: Vec<String>,
    pub tags: Vec<String>,
}

/// 规则引擎建议：candidates 需已带上 genres/tags。
pub fn rules_suggest(
    candidates: &[GamePrompt],
    groups: &[RuleGroup],
    metas: &HashMap<i64, RuleMeta>,
    min_score: f64,
) -> HashMap<i64, Suggestion> {
    let mut results: HashMap<i64, Suggestion> = HashMap::new();
    let existing_names: Vec<String> = groups.iter().map(|g| g.name.clone()).collect();
    let naming_style = analyze_naming_style(&existing_names);

    for c in candidates {
        let cm = metas.get(&c.appid).cloned().unwrap_or_default();
        let cv = game_tokens(&cm.genres, &cm.tags);
        if cv.is_empty() {
            results.insert(
                c.appid,
                Suggestion {
                    appid: c.appid,
                    group: String::new(),
                    is_new_group: false,
                    confidence: "low".into(),
                    reason: "缺少商店标签资料，无法用规则判断，请手动选择分组".into(),
                    engine: "rules".into(),
                },
            );
            continue;
        }
        let mut best: Option<(String, f64)> = None;
        for g in groups {
            let member_metas: Vec<(&Vec<String>, &Vec<String>)> = g
                .members
                .iter()
                .filter(|id| **id != c.appid)
                .filter_map(|id| metas.get(id))
                .map(|m| (&m.genres, &m.tags))
                .collect();
            if member_metas.len() < 2 {
                continue;
            }
            let score = score_against_group(&cv, &member_metas);
            if best.as_ref().map(|b| score > b.1).unwrap_or(true) {
                best = Some((g.name.clone(), score));
            }
        }
        if let Some((group, score)) = best {
            if score >= min_score {
                results.insert(
                    c.appid,
                    Suggestion {
                        appid: c.appid,
                        group: group.clone(),
                        is_new_group: false,
                        confidence: if score >= 0.3 { "medium".into() } else { "low".into() },
                        reason: format!(
                            "标签/类型与「{}」组重合度约 {}%",
                            group,
                            (score * 100.0).round() as i64
                        ),
                        engine: "rules".into(),
                    },
                );
                continue;
            }
        }
        let distinct_tags: Vec<String> = cm
            .tags
            .iter()
            .filter(|t| !is_generic_tag(t))
            .cloned()
            .collect();
        let name = pick_new_group_name(&cm.genres, &cm.tags, &existing_names, &naming_style);
        if name.is_empty() {
            results.insert(
                c.appid,
                Suggestion {
                    appid: c.appid,
                    group: String::new(),
                    is_new_group: false,
                    confidence: "low".into(),
                    reason: "现有分组都不接近，且资料不足，请手动选择分组".into(),
                    engine: "rules".into(),
                },
            );
            continue;
        }
        let basis = if !distinct_tags.is_empty() {
            distinct_tags.iter().take(3).cloned().collect::<Vec<_>>().join("、")
        } else if !cm.genres.is_empty() {
            cm.genres.join("、")
        } else {
            "商店标签".into()
        };
        results.insert(
            c.appid,
            Suggestion {
                appid: c.appid,
                group: name,
                is_new_group: true,
                confidence: "low".into(),
                reason: format!("没有足够相似的现有分组；依据标签/类型「{}」建议新分组", basis),
                engine: "rules".into(),
            },
        );
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loose_json_parsing() {
        let v = parse_json_loose("```json\n{\"suggestions\":[{\"appid\":1}]}\n```").unwrap();
        assert!(v.get("suggestions").is_some());
        let v = parse_json_loose("好的，结果如下：[1,2,3] 希望有帮助").unwrap();
        assert_eq!(v.as_array().unwrap().len(), 3);
        assert!(parse_json_loose("not json").is_err());
    }

    #[test]
    fn suggestion_payload_maps_names_and_skips_unknown() {
        let text = r#"{"suggestions":[
            {"appid":1,"group":"strategy","confidence":"weird","reason":"  标签\n一致  "},
            {"appid":2,"group":"Brand New","new_group":true,"confidence":"HIGH","reason":"新主题"},
            {"appid":3,"group":"Strategy"},
            {"appid":99,"group":"Strategy"}
        ]}"#;
        let appids = [1i64, 2, 3];
        let names = vec!["09 | Strategy".to_string(), "01 | Action".to_string()];
        let out = parse_suggestion_payload(text, &appids, &names).unwrap();
        assert_eq!(out[&1].group, "09 | Strategy");
        assert!(!out[&1].is_new_group);
        assert_eq!(out[&1].confidence, "medium");
        assert_eq!(out[&1].reason, "标签 一致");
        assert_eq!(out[&2].group, "Brand New");
        assert!(out[&2].is_new_group);
        assert_eq!(out[&2].confidence, "high");
        assert_eq!(out[&3].group, "09 | Strategy");
        assert!(!out[&3].is_new_group);
        assert!(!out.contains_key(&99));
    }

    #[test]
    fn lazy_keep_detection() {
        let cur = vec!["Misc".to_string()];
        assert!(is_lazy_keep("Misc", "与现有分组都不贴合，暂时留在原组", &cur));
        assert!(!is_lazy_keep("Misc", "确实符合这个组的主题", &cur));
        assert!(!is_lazy_keep("Other", "没有更合适的组", &cur));
    }

    #[test]
    fn rules_suggest_scores_and_falls_back() {
        let meta = |genres: &[&str], tags: &[&str]| RuleMeta {
            genres: genres.iter().map(|s| s.to_string()).collect(),
            tags: tags.iter().map(|s| s.to_string()).collect(),
        };
        let mut metas: HashMap<i64, RuleMeta> = HashMap::new();
        for id in [10, 11, 12, 20] {
            metas.insert(id, meta(&["动作"], &["Roguelike", "Action"]));
        }
        let cand = GamePrompt {
            appid: 20,
            name: "New Roguelike".into(),
            playtime: 0,
            mode: "new".into(),
            current_groups: vec![],
            genres: vec!["动作".into()],
            tags: vec!["Roguelike".into(), "Action".into()],
            desc: String::new(),
        };
        let groups = vec![
            RuleGroup { name: "Roguelike".into(), members: vec![10, 11, 12] },
            RuleGroup { name: "Racing".into(), members: vec![30, 31] },
        ];
        let out = rules_suggest(&[cand], &groups, &metas, 0.1);
        let s = &out[&20];
        assert_eq!(s.group, "Roguelike");
        assert_eq!(s.engine, "rules");
        assert!(!s.is_new_group);

        // 无资料：走手动选择
        let no_meta = GamePrompt {
            appid: 21,
            name: "Unknown".into(),
            playtime: 0,
            mode: "new".into(),
            current_groups: vec![],
            genres: vec![],
            tags: vec![],
            desc: String::new(),
        };
        let out = rules_suggest(&[no_meta], &groups, &metas, 0.1);
        assert!(out[&21].group.is_empty());
    }
}

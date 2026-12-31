//! 设置导出 / 导入（纯函数，便于单测）。对应 Node 版 server/config-io.js。

use serde_json::{json, Map, Value};

use crate::config::{merge_config, validate_config_for_save, Config};
use crate::util::iso_now;

pub const SENSITIVE_CONFIG_FIELDS: [&str; 5] = [
    "steamId64",
    "steamApiKey",
    "leveldbUser",
    "familyToken",
    "llm.apiKey",
];

/// 导出配置：清空密钥与个人标识（SteamID64 / API Key / 家庭库令牌 / 本地 LevelDB UID）。
pub fn sanitize_config_for_export(config: &Config) -> Value {
    sanitize_config_for_export_at(config, &iso_now())
}

pub fn sanitize_config_for_export_at(config: &Config, now: &str) -> Value {
    let mut out = serde_json::to_value(config).unwrap_or_else(|_| json!({}));
    if let Some(o) = out.as_object_mut() {
        o.insert("steamId64".into(), json!(""));
        o.insert("steamApiKey".into(), json!(""));
        o.insert("leveldbUser".into(), json!(""));
        o.insert("familyToken".into(), json!(""));
        if let Some(llm) = o.get_mut("llm").and_then(|v| v.as_object_mut()) {
            llm.insert("apiKey".into(), json!(""));
        }
    }
    json!({
        "format": "steam-grouper-settings",
        "version": 1,
        "exportedAt": now,
        "note": "不含 SteamID64、Steam API Key、大模型 API Key、家庭库令牌；导入时这些字段保留目标电脑当前值。",
        "config": out,
    })
}

fn non_empty_string(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    }
}

pub struct ImportOutcome {
    pub ok: bool,
    pub config: Config,
    pub errors: Vec<String>,
    pub message: String,
}

/// 把导入文件合并到当前配置：允许原始导出文件（带 config 包装）或裸配置对象。
pub fn import_config_from_file(payload: &Value, current: &Config) -> ImportOutcome {
    let mut clean = Map::new();
    let fail = |errors: Vec<String>| ImportOutcome {
        ok: false,
        config: current.clone(),
        errors,
        message: String::new(),
    };
    let Some(obj) = payload.as_object() else {
        return fail(vec!["导入文件格式不正确：应为 JSON 对象。".into()]);
    };
    let raw: &Map<String, Value> = match obj.get("config").and_then(|v| v.as_object()) {
        Some(c) => c,
        None => obj,
    };

    if let Some(e) = raw.get("engine").and_then(|v| v.as_str()) {
        if e == "llm" || e == "rules" {
            clean.insert("engine".into(), json!(e));
        }
    }
    if let Some(l) = raw.get("llm").and_then(|v| v.as_object()) {
        let mut llm = Map::new();
        for k in [
            "baseUrl",
            "model",
            "temperature",
            "timeoutMs",
            "systemPrompt",
            "userPromptTemplate",
            "extraRules",
        ] {
            if let Some(v) = l.get(k) {
                if !v.is_null() {
                    llm.insert(k.to_string(), v.clone());
                }
            }
        }
        if let Some(key) = non_empty_string(l.get("apiKey")) {
            llm.insert("apiKey".into(), json!(key));
        }
        clean.insert("llm".into(), Value::Object(llm));
    }
    if let Some(r) = raw.get("rules").and_then(|v| v.as_object()) {
        let mut rules = Map::new();
        if let Some(v) = r.get("minScore") {
            rules.insert("minScore".into(), v.clone());
        }
        clean.insert("rules".into(), Value::Object(rules));
    }
    if let Some(s) = raw.get("scan").and_then(|v| v.as_object()) {
        clean.insert("scan".into(), Value::Object(s.clone()));
    }
    if let Some(arr) = raw.get("ignoreCollections").and_then(|v| v.as_array()) {
        clean.insert("ignoreCollections".into(), Value::Array(arr.clone()));
    }
    if let Some(g) = raw.get("regroup").and_then(|v| v.as_object()) {
        clean.insert("regroup".into(), Value::Object(g.clone()));
    }
    if let Some(proxy) = raw
        .get("network")
        .and_then(|v| v.as_object())
        .and_then(|n| n.get("proxy"))
        .and_then(|v| v.as_str())
    {
        clean.insert("network".into(), json!({ "proxy": proxy }));
    }
    for k in ["steamId64", "steamApiKey", "leveldbUser", "familyToken"] {
        if let Some(v) = non_empty_string(raw.get(k)) {
            clean.insert(k.to_string(), json!(v));
        }
    }

    let clean_val = Value::Object(clean);
    let errors = validate_config_for_save(&clean_val);
    if !errors.is_empty() {
        return fail(errors);
    }
    let merged = merge_config(current, &clean_val);
    ImportOutcome {
        ok: true,
        config: merged,
        errors: Vec::new(),
        message: "已导入设置（密钥、SteamID64 等为空时保留当前值；其余设置已覆盖）。".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_strips_secrets_and_import_keeps_current() {
        let mut cur = Config::default();
        cur.steam_id64 = "76561198000000001".into();
        cur.steam_api_key = "SECRET".into();
        cur.llm.api_key = "sk-test".into();
        cur.llm.model = "gpt-a".into();
        let exp = sanitize_config_for_export(&cur);
        assert_eq!(exp["config"]["steamApiKey"], "");
        assert_eq!(exp["config"]["llm"]["apiKey"], "");
        assert_eq!(exp["config"]["llm"]["model"], "gpt-a");

        let r = import_config_from_file(&exp, &cur);
        assert!(r.ok);
        assert_eq!(r.config.steam_api_key, "SECRET");
        assert_eq!(r.config.llm.api_key, "sk-test");
        assert_eq!(r.config.steam_id64, "76561198000000001");

        let r2 = import_config_from_file(&json!({ "llm": { "model": "gpt-b", "apiKey": "new-key" } }), &cur);
        assert!(r2.ok);
        assert_eq!(r2.config.llm.model, "gpt-b");
        assert_eq!(r2.config.llm.api_key, "new-key");
        assert_eq!(r2.config.steam_api_key, "SECRET");

        let bad = import_config_from_file(&json!([]), &cur);
        assert!(!bad.ok);
    }
}

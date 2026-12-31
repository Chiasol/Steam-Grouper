//! 配置（data/config.json）与本地数据库（data/db.json）：默认值、合并、校验、读写、引擎签名。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha1::{Digest, Sha1};

use crate::error::SgError;
use crate::prompts;

// 默认只忽略「已隐藏」：收藏夹里的游戏常是用户顺手收藏、仍希望参与分类的，不再默认忽略。
pub const DEFAULT_IGNORED_COMMUNITY: [&str; 1] = ["已隐藏"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmConfig {
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_temperature")]
    pub temperature: f64,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default)]
    pub system_prompt: String,
    #[serde(default)]
    pub user_prompt_template: String,
    #[serde(default)]
    pub extra_rules: String,
}

fn default_temperature() -> f64 {
    0.2
}
fn default_timeout_ms() -> u64 {
    120_000
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.deepseek.com/v1".into(),
            model: "deepseek-chat".into(),
            api_key: String::new(),
            temperature: 0.2,
            timeout_ms: 120_000,
            system_prompt: prompts::DEFAULT_SYSTEM_PROMPT.into(),
            user_prompt_template: prompts::DEFAULT_USER_TEMPLATE.into(),
            extra_rules: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanConfig {
    #[serde(default = "default_grouped_per_run")]
    pub grouped_per_run: u32,
    #[serde(default = "default_batch_size")]
    pub batch_size: u32,
    #[serde(default = "default_meta_per_run")]
    pub meta_per_run: u32,
}
fn default_grouped_per_run() -> u32 {
    20
}
fn default_batch_size() -> u32 {
    20
}
fn default_meta_per_run() -> u32 {
    36
}
impl Default for ScanConfig {
    fn default() -> Self {
        Self {
            grouped_per_run: 20,
            batch_size: 20,
            meta_per_run: 36,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RegroupConfig {
    #[serde(default)]
    pub rules: String,
    #[serde(default = "default_regroup_batch")]
    pub batch_size: u32,
    #[serde(default = "default_regroup_meta")]
    pub meta_budget: u32,
}
fn default_regroup_batch() -> u32 {
    24
}
fn default_regroup_meta() -> u32 {
    80
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NetworkConfig {
    #[serde(default)]
    pub proxy: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default)]
    pub steam_id64: String,
    #[serde(default)]
    pub steam_api_key: String,
    #[serde(default)]
    pub leveldb_user: String,
    #[serde(default)]
    pub family_token: String,
    #[serde(default = "default_engine")]
    pub engine: String,
    #[serde(default)]
    pub llm: LlmConfig,
    #[serde(default)]
    pub scan: ScanConfig,
    #[serde(default = "default_ignore_collections")]
    pub ignore_collections: Vec<String>,
    #[serde(default)]
    pub regroup: RegroupConfig,
    #[serde(default)]
    pub network: NetworkConfig,
}

fn default_engine() -> String {
    "llm".into()
}
fn default_ignore_collections() -> Vec<String> {
    DEFAULT_IGNORED_COMMUNITY.iter().map(|s| s.to_string()).collect()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            steam_id64: String::new(),
            steam_api_key: String::new(),
            leveldb_user: String::new(),
            family_token: String::new(),
            engine: "llm".into(),
            llm: LlmConfig::default(),
            scan: ScanConfig::default(),
            ignore_collections: default_ignore_collections(),
            regroup: RegroupConfig {
                rules: String::new(),
                batch_size: 24,
                meta_budget: 80,
            },
            network: NetworkConfig::default(),
        }
    }
}

pub fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join("config.json")
}
pub fn db_path(data_dir: &Path) -> PathBuf {
    data_dir.join("db.json")
}

/// 读 JSON 文件（不存在 / 损坏 / 非对象时返回 fallback）。
pub fn read_json_file(file: &Path, fallback: impl FnOnce() -> Value) -> Value {
    match fs::read_to_string(file) {
        Ok(txt) if !txt.trim().is_empty() => match serde_json::from_str::<Value>(&txt) {
            Ok(v) if v.is_object() => v,
            _ => fallback(),
        },
        _ => fallback(),
    }
}

/// 原子写 JSON（两空格缩进，与 Node 版一致）。
pub fn write_json_atomic(file: &Path, value: &Value) -> Result<(), SgError> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| SgError::new("BAD_STORE", format!("创建数据目录失败：{}", e)))?;
    }
    let text = serde_json::to_string_pretty(value)
        .map_err(|e| SgError::new("BAD_STORE", format!("序列化失败：{}", e)))?;
    let (secs, ms) = crate::util::now_unix_millis();
    let name = file
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "data.json".into());
    let tmp = file.with_file_name(format!(".{}.{}.{}.tmp", name, std::process::id(), secs * 1000 + ms));
    let res = (|| -> std::io::Result<()> {
        fs::write(&tmp, text.as_bytes())?;
        fs::rename(&tmp, file)?;
        Ok(())
    })();
    if let Err(e) = res {
        let _ = fs::remove_file(&tmp);
        return Err(SgError::new("BAD_STORE", format!("保存文件失败：{}", e)));
    }
    Ok(())
}

fn json_number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                t.parse::<f64>().ok().filter(|n| n.is_finite())
            }
        }
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

fn strip_ws(s: &str) -> String {
    s.trim().to_string()
}

fn clamp_int(v: Option<&Value>, min: f64, max: f64, dflt: f64) -> i64 {
    match json_number(v) {
        Some(n) if n.is_finite() => n.round().clamp(min, max) as i64,
        _ => dflt as i64,
    }
}

fn str_field(patch: &Map<String, Value>, key: &str) -> Option<String> {
    patch.get(key).and_then(|v| v.as_str()).map(|s| s.to_string())
}

fn obj_of<'a>(patch: &'a Map<String, Value>, key: &str) -> Option<&'a Map<String, Value>> {
    patch.get(key).and_then(|v| v.as_object())
}

fn patch_config(base: &Config, patch: &Value) -> Config {
    let mut cfg = base.clone();
    let Some(p) = patch.as_object() else {
        return cfg;
    };
    for (key, dst) in [
        ("steamId64", &mut cfg.steam_id64),
        ("steamApiKey", &mut cfg.steam_api_key),
        ("leveldbUser", &mut cfg.leveldb_user),
        ("familyToken", &mut cfg.family_token),
    ] {
        if let Some(v) = str_field(p, key) {
            *dst = strip_ws(&v);
        }
    }
    if let Some(l) = obj_of(p, "llm") {
        for (key, dst) in [
            ("baseUrl", &mut cfg.llm.base_url),
            ("model", &mut cfg.llm.model),
            ("systemPrompt", &mut cfg.llm.system_prompt),
            ("userPromptTemplate", &mut cfg.llm.user_prompt_template),
            ("extraRules", &mut cfg.llm.extra_rules),
        ] {
            if let Some(v) = str_field(l, key) {
                *dst = v;
            }
        }
        if let Some(v) = str_field(l, "apiKey") {
            cfg.llm.api_key = strip_ws(&v);
        }
        if l.contains_key("temperature") {
            if let Some(t) = json_number(l.get("temperature")) {
                cfg.llm.temperature = t.clamp(0.0, 1.5);
            }
        }
        if l.contains_key("timeoutMs") {
            cfg.llm.timeout_ms = clamp_int(l.get("timeoutMs"), 10_000.0, 600_000.0, cfg.llm.timeout_ms as f64) as u64;
        }
    }
    if let Some(s) = obj_of(p, "scan") {
        if s.contains_key("groupedPerRun") {
            cfg.scan.grouped_per_run =
                clamp_int(s.get("groupedPerRun"), 0.0, 500.0, cfg.scan.grouped_per_run as f64) as u32;
        }
        if s.contains_key("batchSize") {
            cfg.scan.batch_size = clamp_int(s.get("batchSize"), 5.0, 40.0, cfg.scan.batch_size as f64) as u32;
        }
        if s.contains_key("metaPerRun") {
            cfg.scan.meta_per_run = clamp_int(s.get("metaPerRun"), 0.0, 200.0, cfg.scan.meta_per_run as f64) as u32;
        }
    }
    if let Some(arr) = p.get("ignoreCollections").and_then(|v| v.as_array()) {
        let mut seen = Vec::new();
        for v in arr {
            // 只接受字符串条目：旧版误用 `v.to_string()` 会把名称再包一层 JSON 引号，
            // 每保存一次就多一层转义（收藏夹 → "收藏夹" → "\"收藏夹\"" → …）。
            let Some(raw) = v.as_str() else { continue };
            let s = sanitize_ignore_entry(raw);
            if !s.is_empty() && !seen.contains(&s) {
                seen.push(s);
            }
        }
        cfg.ignore_collections = seen;
    }
    if let Some(r) = obj_of(p, "regroup") {
        if let Some(v) = str_field(r, "rules") {
            cfg.regroup.rules = v.chars().take(6000).collect();
        }
        if r.contains_key("batchSize") {
            cfg.regroup.batch_size = clamp_int(r.get("batchSize"), 8.0, 40.0, cfg.regroup.batch_size as f64) as u32;
        }
        if r.contains_key("metaBudget") {
            cfg.regroup.meta_budget = clamp_int(r.get("metaBudget"), 0.0, 300.0, cfg.regroup.meta_budget as f64) as u32;
        }
    }
    if let Some(n) = obj_of(p, "network") {
        if let Some(v) = str_field(n, "proxy") {
            cfg.network.proxy = v.trim().chars().take(200).collect();
        }
    }
    // 3.x 起只保留 AI 大模型分组：旧配置里的「标签规则」引擎一律迁移为 llm。
    cfg.engine = "llm".into();
    cfg
}

/// 还原「忽略的分组名」里被历史版本转义污染的名称。
///
/// 旧版保存设置时把每个名称又当成 JSON 值 `to_string()` 了一次，每保存一次外层
/// 就多一层引号与反斜杠（`收藏夹` → `"收藏夹"` → `"\"收藏夹\""` → …）。这里逐层
/// 反转义并去掉包裹的引号；正常名称（不含 `\"` 且不是整体被引号包住）原样返回。
fn sanitize_ignore_entry(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if s.is_empty() {
        return s;
    }
    if !(s.contains("\\\"") || (s.starts_with('"') && s.ends_with('"'))) {
        return s;
    }
    for _ in 0..24 {
        let prev = s.clone();
        let mut out = String::with_capacity(s.len());
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.peek().copied() {
                    Some('"') => {
                        out.push('"');
                        chars.next();
                    }
                    Some('\\') => {
                        out.push('\\');
                        chars.next();
                    }
                    _ => out.push(c),
                }
            } else {
                out.push(c);
            }
        }
        s = out.trim().trim_matches('"').trim().to_string();
        if s == prev {
            break;
        }
    }
    // 反复转义会在尾部留下不成对的引号 / 反斜杠，一并清掉
    s.trim_matches(|c: char| c == '"' || c == '\\' || c.is_whitespace()).to_string()
}

pub fn merge_config(base: &Config, patch: &Value) -> Config {
    patch_config(base, patch)
}

pub fn validate_config_for_save(patch: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    let Some(p) = patch.as_object() else {
        return errors;
    };
    if let Some(id) = str_field(p, "steamId64") {
        if !id.is_empty() && !(id.len() == 17 && id.bytes().all(|b| b.is_ascii_digit())) {
            errors.push("SteamID64 应为 17 位数字".to_string());
        }
    }
    if let Some(e) = str_field(p, "engine") {
        if !e.is_empty() && e != "llm" && e != "rules" {
            errors.push("未知的引擎类型".to_string());
        }
    }
    if let Some(tpl) = p.get("llm").and_then(|v| v.get("userPromptTemplate")).and_then(|v| v.as_str()) {
        if !tpl.trim().is_empty() && !tpl.contains("{{games}}") {
            errors.push("用户提示词模板里必须保留 {{games}} 占位符".to_string());
        }
    }
    errors
}

/// 旧版默认提示词（用户没改过）自动升级为当前默认。
pub fn migrate_prompts(mut cfg: Config) -> Config {
    let sys = cfg.llm.system_prompt.trim().to_string();
    if prompts::LEGACY_SYSTEM_PROMPTS.iter().any(|p| p.trim() == sys) {
        cfg.llm.system_prompt = prompts::DEFAULT_SYSTEM_PROMPT.to_string();
    }
    let tpl = cfg.llm.user_prompt_template.trim().to_string();
    if prompts::LEGACY_USER_TEMPLATES.iter().any(|p| p.trim() == tpl) {
        cfg.llm.user_prompt_template = prompts::DEFAULT_USER_TEMPLATE.to_string();
    }
    cfg
}

pub fn load_config(data_dir: &Path) -> Config {
    let raw = read_json_file(&config_path(data_dir), || Value::Object(Map::new()));
    migrate_prompts(merge_config(&Config::default(), &raw))
}

pub fn save_config(data_dir: &Path, patch: &Value) -> Result<Config, SgError> {
    let cur = load_config(data_dir);
    let next = merge_config(&cur, patch);
    let val = serde_json::to_value(&next).map_err(|e| SgError::new("BAD_STORE", e.to_string()))?;
    write_json_atomic(&config_path(data_dir), &val)?;
    Ok(next)
}

pub fn default_db() -> Value {
    json!({
        "version": 1,
        "games": {},
        "groups": [],
        "lastScanAt": null,
        "collectionsUserId": "",
        "suggestions": {},
        "suggestedOnce": {},
        "ignoredGames": {},
        "removedNames": {},
        "family": null,
        "metaCache": {},
        "groupProfiles": {},
        "regroupPlan": null,
        "applies": [],
        "runs": [],
        "warnings": []
    })
}

fn ensure_object(map: &mut Map<String, Value>, key: &str) {
    let ok = map.get(key).map(|v| v.is_object()).unwrap_or(false);
    if !ok {
        map.insert(key.to_string(), Value::Object(Map::new()));
    }
}

fn ensure_array(map: &mut Map<String, Value>, key: &str) {
    let ok = map.get(key).map(|v| v.is_array()).unwrap_or(false);
    if !ok {
        map.insert(
            key.to_string(),
            Value::Array(Vec::new()),
        );
    }
}

/// 读取 db.json：缺失字段用默认值补齐，类型不对的对象/数组字段修正为空。
pub fn load_db(data_dir: &Path) -> Value {
    let raw = read_json_file(&db_path(data_dir), default_db);
    let mut base = default_db();
    let bm = base.as_object_mut().unwrap();
    if let Some(rm) = raw.as_object() {
        for (k, v) in rm {
            bm.insert(k.clone(), v.clone());
        }
    }
    for key in [
        "games",
        "suggestions",
        "suggestedOnce",
        "ignoredGames",
        "removedNames",
        "metaCache",
        "groupProfiles",
    ] {
        ensure_object(bm, key);
    }
    ensure_array(bm, "groups");
    ensure_array(bm, "runs");
    ensure_array(bm, "warnings");
    ensure_array(bm, "applies");
    if let Some(fam) = bm.get("family") {
        if !fam.is_object() && !fam.is_null() {
            bm.insert("family".into(), Value::Null);
        }
    }
    if let Some(p) = bm.get("regroupPlan") {
        if !p.is_object() && !p.is_null() {
            bm.insert("regroupPlan".into(), Value::Null);
        }
    }
    base
}

pub fn save_db(data_dir: &Path, db: &Value) -> Result<(), SgError> {
    write_json_atomic(&db_path(data_dir), db)
}

/// 引擎签名：决定「什么时候该重新生成新游戏建议」的一部分。
pub fn engine_signature(config: &Config) -> String {
    let l = &config.llm;
    let joined = [&l.base_url, &l.model, &l.system_prompt, &l.user_prompt_template, &l.extra_rules]
        .map(|s| s.as_str())
        .join("\u{0001}");
    let mut h = Sha1::new();
    h.update(joined.as_bytes());
    let digest = h.finalize();
    let hex: String = digest.iter().map(|b| format!("{:02x}", b)).collect();
    format!("v2:llm:{}", &hex[..12])
}

fn host_of(base_url: &str) -> String {
    let s = base_url.trim();
    let s = s.split("://").nth(1).unwrap_or(s);
    let authority = s.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or(authority);
    host.to_string()
}

/// 由接口地址推断 AI 服务商名称（用于「来源：DeepSeek」这类界面展示）。
///
/// 常见服务商返回品牌名，其它地址返回域名（去掉 `www.`）；未填地址时返回「AI 大模型」。
pub fn provider_label(llm: &LlmConfig) -> String {
    let host = host_of(&llm.base_url);
    if host.is_empty() {
        return "AI 大模型".into();
    }
    let lower = host.to_ascii_lowercase();
    let known = match lower.as_str() {
        "api.deepseek.com" => Some("DeepSeek"),
        "api.openai.com" => Some("OpenAI"),
        "dashscope.aliyuncs.com" => Some("通义千问"),
        "api.moonshot.cn" => Some("Kimi"),
        "api.siliconflow.cn" => Some("硅基流动"),
        "127.0.0.1:11434" | "localhost:11434" => Some("本地 Ollama"),
        "openrouter.ai" => Some("OpenRouter"),
        "api.groq.com" => Some("Groq"),
        "api.x.ai" => Some("xAI"),
        "open.bigmodel.cn" => Some("智谱 GLM"),
        "ark.cn-beijing.volces.com" => Some("火山方舟"),
        "api.minimaxi.com" | "api.minimax.chat" => Some("MiniMax"),
        "api.mistral.ai" => Some("Mistral"),
        "generativelanguage.googleapis.com" => Some("Google Gemini"),
        _ => None,
    };
    match known {
        Some(name) => name.to_string(),
        None => host.strip_prefix("www.").unwrap_or(&host).to_string(),
    }
}

/// 十六进制 sha1 前 n 个字符（供其他模块复用）。
pub fn sha1_hex(text: &str) -> String {
    let mut h = Sha1::new();
    h.update(text.as_bytes());
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_label_maps_known_providers() {
        let mut l = LlmConfig::default();
        l.base_url = "https://api.deepseek.com/v1".into();
        assert_eq!(provider_label(&l), "DeepSeek");
        l.base_url = "https://dashscope.aliyuncs.com/compatible-mode/v1".into();
        assert_eq!(provider_label(&l), "通义千问");
        l.base_url = "http://127.0.0.1:11434/v1".into();
        assert_eq!(provider_label(&l), "本地 Ollama");
        l.base_url = "http://localhost:11434/v1".into();
        assert_eq!(provider_label(&l), "本地 Ollama");
        l.base_url = "https://www.example.com/v1".into();
        assert_eq!(provider_label(&l), "example.com");
        l.base_url = "".into();
        assert_eq!(provider_label(&l), "AI 大模型");
    }

    #[test]
    fn legacy_rules_engine_is_migrated_to_llm() {
        let cfg = merge_config(&Config::default(), &json!({ "engine": "rules" }));
        assert_eq!(cfg.engine, "llm");
        assert_eq!(engine_signature(&cfg), engine_signature(&Config::default()));
        let saved = merge_config(&cfg, &json!({ "engine": "rules" }));
        assert_eq!(saved.engine, "llm");
    }

    #[test]
    fn default_ignore_collections_only_hidden() {
        let cfg = Config::default();
        assert_eq!(cfg.ignore_collections, vec!["已隐藏"]);
        assert!(!cfg.ignore_collections.iter().any(|n| n == "收藏夹"));
    }

    #[test]
    fn ignore_collections_save_roundtrip_stays_clean() {
        let payload = json!({ "ignoreCollections": ["收藏夹", "已隐藏", "12 | Freebie Pile"] });
        let mut cfg = Config::default();
        for round in 0..5 {
            cfg = merge_config(&cfg, &payload);
            assert_eq!(
                cfg.ignore_collections,
                vec!["收藏夹", "已隐藏", "12 | Freebie Pile"],
                "第 {} 次保存后名称不应多出引号或转义",
                round + 1
            );
        }
        // 正常名称不被误改（含反斜杠或夹带引号但不以引号包裹）
        let keep = merge_config(&Config::default(), &json!({ "ignoreCollections": ["A\\B", "say \"hi\" now"] }));
        assert_eq!(keep.ignore_collections, vec!["A\\B", "say \"hi\" now"]);
    }

    #[test]
    fn legacy_escaped_ignore_collections_are_repaired() {
        // 旧版每次保存都会把名称再包一层 JSON 引号
        let mut s = "12 | Freebie Pile".to_string();
        for _ in 0..5 {
            s = Value::String(s).to_string();
        }
        let cfg = merge_config(&Config::default(), &json!({ "ignoreCollections": [s] }));
        assert_eq!(cfg.ignore_collections, vec!["12 | Freebie Pile"]);

        // 真实配置里出现过的污染值：多层转义且尾部残留不成对的引号 / 反斜杠
        let raw: Value = serde_json::from_str(
            r#"{"ignoreCollections":["\"\\\"\\\\\\\"\\\\\\\\\\\\\\\"12 | Freebie Pile\\\\\\\\\\\\\\\"\\\\\\\"\\\"\""]}"#,
        )
        .unwrap();
        let cfg = merge_config(&Config::default(), &raw);
        assert_eq!(cfg.ignore_collections, vec!["12 | Freebie Pile"]);
    }
}

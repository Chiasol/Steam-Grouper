//! 前端数据模型：把 `sg_core::state::build_state` 的 JSON 反序列化为强类型结构，
//! 以及界面用到的常量与表单模型。

use serde::{Deserialize, Serialize};
use sg_core::config::Config;

/* ---------------- 常量 ---------------- */

pub const EXAMPLE_RULES: &str = "按核心玩法/题材把全部游戏分成 8–12 组，每款游戏只进一个组：\n\
- 有明确玩法的（Roguelite、Metroidvania、双人合作、卡牌构筑等）单列成组；\n\
- 同一系列满 3 款单独成组，不足 3 款并到最接近的玩法组；\n\
- 不设「其他」「杂项」组，每款游戏都必须落到最贴近的组；\n\
- 组名沿用现有分组的命名风格。";

pub const MAX_RULES_LEN: usize = 6000;

pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    /// 预设按钮上显示的短名。
    pub short: &'static str,
    pub base_url: &'static str,
    pub model: &'static str,
}

pub const PRESETS: [Preset; 7] = [
    Preset { id: "deepseek", label: "DeepSeek（深度求索）", short: "DeepSeek", base_url: "https://api.deepseek.com/v1", model: "deepseek-chat" },
    Preset { id: "openai", label: "OpenAI", short: "OpenAI", base_url: "https://api.openai.com/v1", model: "gpt-4o-mini" },
    Preset { id: "qwen", label: "通义千问（阿里云百炼）", short: "通义千问", base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1", model: "qwen-plus" },
    Preset { id: "moonshot", label: "Kimi / Moonshot", short: "Kimi", base_url: "https://api.moonshot.cn/v1", model: "moonshot-v1-8k" },
    Preset { id: "siliconflow", label: "硅基流动 SiliconFlow", short: "硅基流动", base_url: "https://api.siliconflow.cn/v1", model: "deepseek-ai/DeepSeek-V3" },
    Preset { id: "ollama", label: "本地 Ollama", short: "Ollama", base_url: "http://127.0.0.1:11434/v1", model: "qwen2.5:7b" },
    Preset { id: "custom", label: "自定义（自己填下面两项）", short: "自定义", base_url: "", model: "" },
];

/// 服务商预设的品牌标识：徽标底色（十六进制）与徽标字形（单字母）。
pub fn preset_brand(id: &str) -> (u32, &'static str) {
    match id {
        "deepseek" => (0x4d6bfe, "D"),
        "openai" => (0x10a37f, "O"),
        "qwen" => (0x615ced, "Q"),
        "moonshot" => (0x3b3b46, "K"),
        "siliconflow" => (0xe0455a, "S"),
        "ollama" => (0x5b6472, "O"),
        _ => (0x4a5568, "+"),
    }
}

pub fn preset_by_label(label: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.label == label)
}

/// 根据 Base URL 推断预设（与旧版 detectPreset 一致，去掉末尾斜杠比较）。
pub fn detect_preset(base_url: &str) -> &'static str {
    let u = base_url.trim().trim_end_matches('/');
    for p in PRESETS.iter().filter(|p| !p.base_url.is_empty()) {
        if p.base_url.trim_end_matches('/') == u {
            return p.id;
        }
    }
    "custom"
}

/// 当前配置指向的 AI 服务商名称（如 DeepSeek / 通义千问 / 自定义域名）。
pub fn ai_provider(config: &Config) -> String {
    sg_core::config::provider_label(&config.llm)
}

/// 由输入框里的 Base URL 识别服务商（未保存时也能即时预览）。
pub fn provider_of_url(base_url: &str) -> String {
    let llm = sg_core::config::LlmConfig { base_url: base_url.to_string(), ..Default::default() };
    sg_core::config::provider_label(&llm)
}

/// 把记录里存的来源字段转成界面文案：旧记录 "llm"/空 → 当前服务商；"rules"/"stats" → 旧版本地规则标注。
pub fn source_label(stored: &str, provider: &str) -> String {
    match stored.trim() {
        "" | "llm" => provider.to_string(),
        "rules" => "标签规则（旧版）".to_string(),
        "stats" => "本地标签统计（旧版）".to_string(),
        other => other.to_string(),
    }
}

/* ---------------- 基础枚举 ---------------- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Pending,
    Overview,
    Auto,
    History,
    Settings,
}

#[allow(dead_code)]
impl Tab {
    pub fn all() -> [Tab; 5] {
        [Tab::Pending, Tab::Overview, Tab::Auto, Tab::History, Tab::Settings]
    }
    pub fn label(self) -> &'static str {
        match self {
            Tab::Pending => "待处理",
            Tab::Overview => "分组总览",
            Tab::Auto => "自动分组",
            Tab::History => "记录与备份",
            Tab::Settings => "设置",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    New,
    Grouped,
}

impl Mode {
    pub fn key(self) -> &'static str {
        match self {
            Mode::New => "new",
            Mode::Grouped => "grouped",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Mode::New => "未分组",
            Mode::Grouped => "已分组 · 待确认",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Scan,
    Overview,
    Regroup,
}

/* ---------------- state JSON 模型 ---------------- */

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StateData {
    pub ok: bool,
    pub steam_running: bool,
    pub last_scan_at: Option<String>,
    pub collections_user_id: String,
    pub collections_source: String,
    pub detected_steam_id: String,
    pub setup: SetupInfo,
    pub network: Option<NetworkInfo>,
    pub stats: Stats,
    pub family_info: FamilyInfo,
    pub family_token: FamilyTokenInfo,
    pub groups: Vec<GroupBrief>,
    pub all_group_names: Vec<String>,
    pub pending_new: Vec<PendingItem>,
    pub pending_grouped: Vec<PendingItem>,
    pub ignored_games: Vec<IgnoredGame>,
    pub overview: Option<Overview>,
    pub regroup_plan: Option<RegroupPlan>,
    pub applies: Vec<ApplyRecord>,
    pub backups: Vec<BackupInfo>,
    pub history: Vec<ScanRun>,
    pub warnings: Vec<String>,
    pub config: Config,
}

impl StateData {
    pub fn total_pending(&self) -> usize {
        self.pending_new.len() + self.pending_grouped.len()
    }
    pub fn scanned(&self) -> bool {
        self.last_scan_at.as_deref().map(|s| !s.is_empty()).unwrap_or(false)
    }
    pub fn pending_items(&self, mode: Mode) -> &[PendingItem] {
        match mode {
            Mode::New => &self.pending_new,
            Mode::Grouped => &self.pending_grouped,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SetupInfo {
    pub steam_configured: bool,
    pub llm_configured: bool,
    pub has_groups: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NetworkInfo {
    pub proxy_url: String,
    pub source: String,
    pub note: String,
    pub active: bool,
    pub error: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stats {
    pub owned: i64,
    pub family: i64,
    pub ignored: i64,
    pub groups: i64,
    pub new_count: i64,
    pub grouped_pending: i64,
    pub grouped_deferred: i64,
    pub archived: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FamilyInfo {
    pub count: i64,
    pub group_id: String,
    pub group_name: String,
    pub member_count: i64,
    pub fetched_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FamilyTokenInfo {
    pub present: bool,
    pub ok: bool,
    pub expired: bool,
    pub exp_at: String,
    pub steam_id: String,
    pub error: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GroupBrief {
    pub name: String,
    pub count: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Suggestion {
    pub group: String,
    pub is_new_group: bool,
    pub confidence: String,
    pub reason: String,
    pub engine: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PendingItem {
    pub appid: i64,
    pub name: String,
    pub playtime: i64,
    pub family: bool,
    pub mode: String,
    pub current_groups: Vec<String>,
    pub header_url: String,
    pub hint: String,
    pub suggestion: Option<Suggestion>,
}

impl PendingItem {
    pub fn suggested_group(&self) -> &str {
        self.suggestion.as_ref().map(|s| s.group.as_str()).unwrap_or("")
    }
    pub fn has_group(&self) -> bool {
        !self.suggested_group().is_empty()
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IgnoredGame {
    pub appid: i64,
    pub name: String,
    pub playtime: i64,
    pub at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GameLite {
    pub appid: i64,
    pub name: String,
    pub playtime: i64,
    pub family: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemovedItem {
    pub appid: i64,
    pub name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AnalysisMove {
    pub appid: i64,
    pub name: String,
    pub to_group: String,
    pub is_new_group: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AnalysisAdd {
    pub appid: i64,
    pub name: String,
    pub reason: String,
    pub missing: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Analysis {
    pub suggested_name: String,
    pub name_reason: String,
    pub description: String,
    pub at: String,
    pub engine: String,
    pub stale: bool,
    pub keep_count: i64,
    pub move_count: i64,
    pub add_count: i64,
    pub skip_count: i64,
    pub moves: Vec<AnalysisMove>,
    pub adds: Vec<AnalysisAdd>,
    pub skips: Vec<AnalysisAdd>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OverviewGroup {
    pub name: String,
    pub count: i64,
    pub removed_count: i64,
    pub not_owned_count: i64,
    pub removed: Vec<RemovedItem>,
    pub games: Vec<GameLite>,
    pub description: String,
    pub description_stale: bool,
    pub desc_source: String,
    pub desc_at: String,
    pub expectation: String,
    pub expectation_at: String,
    pub analysis: Option<Analysis>,
}

impl OverviewGroup {
    pub fn removed_total(&self) -> i64 {
        if self.removed_count != 0 || self.not_owned_count == 0 {
            self.removed_count
        } else {
            self.not_owned_count
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Overview {
    pub total_owned: i64,
    pub grouped_count: i64,
    pub ungrouped_count: i64,
    /// 仅属于忽略分组、不参与建议的游戏数
    pub ignored_count: i64,
    pub removed_total: i64,
    pub ungrouped: Vec<GameLite>,
    pub groups: Vec<OverviewGroup>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlanMember {
    pub appid: i64,
    pub name: String,
    pub playtime: i64,
    pub family: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlanGroup {
    pub name: String,
    pub description: String,
    pub count: i64,
    pub members: Vec<PlanMember>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlanStats {
    pub total_games: i64,
    pub group_count: i64,
    pub created_groups: Vec<String>,
    pub reused_groups: Vec<String>,
    pub deleted_groups: Vec<String>,
    pub extra_groups: Vec<String>,
    pub meta_missing: i64,
    pub family_count: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RegroupPlan {
    pub id: String,
    pub created_at: String,
    pub rules: String,
    pub engine: String,
    pub model: String,
    pub old_group_names: Vec<String>,
    pub groups: Vec<PlanGroup>,
    pub stats: PlanStats,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackupInfo {
    pub id: String,
    pub created_at: String,
    pub account_id: String,
    pub reason: String,
    pub undo_apply_id: String,
    pub undo_apply_kind: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ApplyRecord {
    pub id: String,
    pub kind: String,
    pub at: String,
    pub summary: String,
    pub backup_id: String,
    pub added: i64,
    pub moved: i64,
    pub kept: i64,
    pub undone: Option<serde_json::Value>,
    pub can_undo: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScanRun {
    pub id: String,
    pub at: String,
    pub engine: String,
    pub owned: i64,
    pub family_count: i64,
    pub new_count: i64,
    pub grouped_suggested: i64,
    pub grouped_deferred: i64,
    pub generated: i64,
    pub reused: i64,
    pub failed: i64,
    pub meta_used: i64,
    pub notes: Vec<String>,
}

/* ---------------- 设置表单 ---------------- */

#[derive(Debug, Clone, Default)]
pub struct SettingsForm {
    pub steam_id64: String,
    pub steam_api_key: String,
    pub leveldb_user: String,
    pub network_proxy: String,
    pub llm_base_url: String,
    pub llm_model: String,
    pub llm_api_key: String,
    pub llm_extra_rules: String,
    pub llm_system_prompt: String,
    pub llm_user_prompt_template: String,
    pub scan_grouped: String,
    pub scan_batch: String,
    pub scan_meta: String,
    pub ignore_collections: String,
    pub family_token: String,
}

impl SettingsForm {
    pub fn from_config(c: &Config) -> Self {
        Self {
            steam_id64: c.steam_id64.clone(),
            steam_api_key: c.steam_api_key.clone(),
            leveldb_user: c.leveldb_user.clone(),
            network_proxy: c.network.proxy.clone(),
            llm_base_url: c.llm.base_url.clone(),
            llm_model: c.llm.model.clone(),
            llm_api_key: c.llm.api_key.clone(),
            llm_extra_rules: c.llm.extra_rules.clone(),
            llm_system_prompt: c.llm.system_prompt.clone(),
            llm_user_prompt_template: c.llm.user_prompt_template.clone(),
            scan_grouped: c.scan.grouped_per_run.to_string(),
            scan_batch: c.scan.batch_size.to_string(),
            scan_meta: c.scan.meta_per_run.to_string(),
            ignore_collections: c.ignore_collections.join(", "),
            family_token: c.family_token.clone(),
        }
    }

    /// 与旧版 settingsPayload() 一致：文本字段 trim，数值用 Number()，忽略名单按逗号/换行拆分。
    pub fn to_payload(&self) -> serde_json::Value {
        serde_json::json!({
            "steamId64": self.steam_id64.trim(),
            "steamApiKey": self.steam_api_key.trim(),
            "leveldbUser": self.leveldb_user.trim(),
            "familyToken": self.family_token.trim(),
            "network": { "proxy": self.network_proxy.trim() },
            // 3.x 起只保留 AI 大模型引擎
            "engine": "llm",
            "llm": {
                "baseUrl": self.llm_base_url.trim(),
                "model": self.llm_model.trim(),
                "apiKey": self.llm_api_key.trim(),
                "systemPrompt": self.llm_system_prompt,
                "userPromptTemplate": self.llm_user_prompt_template,
                "extraRules": self.llm_extra_rules,
            },
            "scan": {
                "groupedPerRun": json_number(&self.scan_grouped),
                "batchSize": json_number(&self.scan_batch),
                "metaPerRun": json_number(&self.scan_meta),
            },
            "ignoreCollections": self
                .ignore_collections
                .split(|ch| ch == ',' || ch == '，' || ch == '\n')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>(),
        })
    }
}

fn json_number(s: &str) -> serde_json::Value {
    match s.trim().parse::<f64>() {
        Ok(n) if n.is_finite() => serde_json::json!(n),
        _ => serde_json::Value::Null,
    }
}

/// 保存的一套 AI 服务商配置（存在 `data/llm_profiles.json`，与导出设置分开，不随导出泄露密钥）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LlmProfile {
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub api_key: String,
}

impl LlmProfile {
    /// 这套方案是否与当前表单里的服务商配置一致。
    pub fn matches(&self, base_url: &str, model: &str, api_key: &str) -> bool {
        self.base_url.trim() == base_url.trim()
            && self.model.trim() == model.trim()
            && self.api_key.trim() == api_key.trim()
    }
}

/* ---------------- 其它工具模型 ---------------- */

#[derive(Debug, Clone)]
pub struct ToastState {
    pub msg: String,
    pub error: bool,
    pub id: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TestState {
    Idle,
    Running,
    Done { ok: bool, text: String },
}

impl Default for TestState {
    fn default() -> Self {
        TestState::Idle
    }
}

/// 分组选项（供卡片输入框下拉、设置用）。
pub fn group_options(state: &StateData) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for n in &state.all_group_names {
        if seen.insert(n.clone()) {
            names.push(n.clone());
        }
    }
    for it in state.pending_new.iter().chain(state.pending_grouped.iter()) {
        if let Some(s) = &it.suggestion {
            if !s.group.is_empty() && seen.insert(s.group.clone()) {
                names.push(s.group.clone());
            }
        }
    }
    names
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_detection() {
        assert_eq!(detect_preset("https://api.deepseek.com/v1"), "deepseek");
        assert_eq!(detect_preset(" https://api.deepseek.com/v1/ "), "deepseek");
        assert_eq!(detect_preset("https://api.openai.com/v1"), "openai");
        assert_eq!(detect_preset("https://api.moonshot.cn/v1"), "moonshot");
        assert_eq!(detect_preset("http://127.0.0.1:11434/v1"), "ollama");
        assert_eq!(detect_preset("https://example.com/v1"), "custom");
        assert_eq!(detect_preset(""), "custom");
        assert_eq!(preset_by_label("OpenAI").unwrap().model, "gpt-4o-mini");
        assert!(preset_by_label("不存在").is_none());
    }

    #[test]
    fn settings_payload_matches_legacy_shape() {
        let mut cfg = Config::default();
        cfg.steam_id64 = " 76561198000000000 ".into();
        cfg.ignore_collections = vec!["收藏夹".into(), "已隐藏".into()];
        let mut form = SettingsForm::from_config(&cfg);
        assert_eq!(form.scan_grouped, "20");
        assert_eq!(form.ignore_collections, "收藏夹, 已隐藏");
        // 用户修改
        form.steam_api_key = " key ".into();
        form.ignore_collections = "收藏夹, 已隐藏，我的分类\n新分类".into();
        let v = form.to_payload();
        assert_eq!(v["steamId64"], "76561198000000000");
        assert_eq!(v["steamApiKey"], "key");
        assert_eq!(v["engine"], "llm");
        assert!(v.get("rules").is_none());
        assert_eq!(v["scan"]["groupedPerRun"], 20.0);
        assert_eq!(v["llm"]["baseUrl"], cfg.llm.base_url);
        assert_eq!(
            v["ignoreCollections"],
            serde_json::json!(["收藏夹", "已隐藏", "我的分类", "新分类"])
        );
        // 非数字被转为 null（与旧版 JSON 结构一致，后端会兜底/报错）
        form.scan_grouped = "abc".into();
        assert!(form.to_payload()["scan"]["groupedPerRun"].is_null());
    }

    #[test]
    fn source_labels_show_provider() {
        let mut cfg = Config::default();
        cfg.llm.base_url = "https://api.deepseek.com/v1".into();
        assert_eq!(ai_provider(&cfg), "DeepSeek");
        assert_eq!(source_label("", "DeepSeek"), "DeepSeek");
        assert_eq!(source_label("llm", "DeepSeek"), "DeepSeek");
        assert_eq!(source_label("DeepSeek", "DeepSeek"), "DeepSeek");
        assert_eq!(source_label("OpenAI", "DeepSeek"), "OpenAI");
        assert_eq!(source_label("rules", "DeepSeek"), "标签规则（旧版）");
        assert_eq!(source_label("stats", "DeepSeek"), "本地标签统计（旧版）");
    }

    #[test]
    fn group_options_merges_existing_and_suggested() {
        let mut st = StateData::default();
        st.all_group_names = vec!["动作".into(), "休闲".into(), "动作".into()];
        st.pending_new.push(PendingItem {
            appid: 1,
            suggestion: Some(Suggestion { group: "新组".into(), ..Default::default() }),
            ..Default::default()
        });
        st.pending_grouped.push(PendingItem {
            appid: 2,
            suggestion: Some(Suggestion { group: "休闲".into(), ..Default::default() }),
            ..Default::default()
        });
        st.pending_grouped.push(PendingItem { appid: 3, suggestion: None, ..Default::default() });
        assert_eq!(group_options(&st), vec!["动作", "休闲", "新组"]);
    }

    #[test]
    fn preset_shorts_and_brands_are_defined() {
        for p in PRESETS.iter() {
            assert!(!p.short.is_empty(), "预设 {} 缺少短名", p.id);
            let (color, glyph) = preset_brand(p.id);
            assert_ne!(color, 0, "预设 {} 缺少品牌色", p.id);
            assert!(!glyph.is_empty());
        }
        assert_eq!(preset_brand("deepseek"), (0x4d6bfe, "D"));
        assert_eq!(PRESETS.len(), 7);
        assert_eq!(PRESETS[4].short, "硅基流动");
    }

    #[test]
    fn llm_profile_matches_and_roundtrips() {
        let p = LlmProfile {
            name: "DeepSeek 主力".into(),
            base_url: "https://api.deepseek.com/v1".into(),
            model: "deepseek-chat".into(),
            api_key: "sk-1".into(),
        };
        assert!(p.matches(" https://api.deepseek.com/v1 ", "deepseek-chat", "sk-1"));
        assert!(!p.matches("https://api.openai.com/v1", "gpt-4o-mini", "sk-1"));
        assert!(!p.matches("https://api.deepseek.com/v1", "deepseek-reasoner", "sk-1"));
        assert!(!p.matches("https://api.deepseek.com/v1", "deepseek-chat", ""));
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("\"baseUrl\"") && json.contains("\"apiKey\""), "字段应为 camelCase: {json}");
        let back: LlmProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(back.name, p.name);
        assert!(back.matches(&p.base_url, &p.model, &p.api_key));
    }
}

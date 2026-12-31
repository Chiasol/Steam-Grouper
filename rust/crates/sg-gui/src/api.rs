//! 与界面交互的后端调用：把原 HTTP 接口直接映射为对 `sg_core` 的调用。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sg_core::config::{load_config, merge_config, save_config, validate_config_for_save, Config};
use sg_core::config_io::{import_config_from_file, sanitize_config_for_export};
use sg_core::error::SgError;
use sg_core::family::test_family_connection;
use sg_core::jobs::{cancel_job, get_job};
use sg_core::llm::{call_llm, GamePrompt, GroupExample, GroupPrompt};
use sg_core::net::{configure_proxy, get_proxy_info};
use sg_core::ops::{apply_suggestions_with_dir, undo_apply_with_dir};
use sg_core::overview::{start_analyze_group, start_describe_groups};
use sg_core::regroup::{
    apply_regroup_plan_with_dir, discard_regroup_plan, restore_backup_to_steam_with_dir,
    save_regroup_rules, start_regroup_plan,
};
use sg_core::scan::{
    ack_appid, ignore_appid, resuggest_appid, reset_db, start_scan, unignore_appid,
};
use sg_core::state::build_state;
use sg_core::steam::test_steam_connection;
use sg_core::steam_write::is_steam_running;

use crate::model::{GroupBrief, LlmProfile, NetworkInfo, StateData};

#[derive(Debug, Clone)]
pub struct UiError {
    pub message: String,
    pub code: String,
}

impl UiError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into() }
    }
}

impl From<SgError> for UiError {
    fn from(e: SgError) -> Self {
        let code = if e.code.is_empty() { "ERROR".to_string() } else { e.code };
        Self { message: e.message, code }
    }
}

#[derive(Debug, Clone)]
pub struct CallOk {
    pub state: Option<StateData>,
    pub message: String,
}

pub fn parse_state(v: &Value) -> Result<StateData, UiError> {
    let mut st: StateData = serde_json::from_value(v.clone())
        .map_err(|e| UiError::new("PARSE", format!("解析状态失败：{}", e)))?;
    // 个别字段为 null / 缺失时的兜底由 serde(default) 处理，这里保证分组名列表始终存在。
    if st.all_group_names.is_empty() && !st.groups.is_empty() {
        st.all_group_names = st.groups.iter().map(|g: &GroupBrief| g.name.clone()).collect();
    }
    Ok(st)
}

pub fn load_state_sync(dir: &Path) -> Result<StateData, UiError> {
    let v = build_state(dir);
    parse_state(&v)
}

pub fn boot(dir: PathBuf) -> Result<StateData, UiError> {
    let cfg = load_config(&dir);
    let _ = configure_proxy(&cfg.network.proxy);
    let mut st = load_state_sync(&dir)?;
    let running = is_steam_running();
    st.steam_running = running;
    Ok(st)
}

pub fn network_info() -> NetworkInfo {
    let p = get_proxy_info();
    NetworkInfo {
        proxy_url: p.proxy_url,
        source: p.source,
        note: p.note,
        active: p.active,
        error: p.error,
    }
}

pub fn steam_running() -> bool {
    is_steam_running()
}

fn job_id_from(v: &Value) -> Result<String, UiError> {
    let id = v.get("jobId").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if id.is_empty() {
        Err(UiError::new("BAD_JOB", "启动任务失败：未返回任务编号"))
    } else {
        Ok(id)
    }
}

fn state_result(v: &Value) -> Result<CallOk, UiError> {
    let state = match v.get("state") {
        Some(s) if s.is_object() => Some(parse_state(s)?),
        _ => None,
    };
    let message = v.get("message").and_then(|x| x.as_str()).unwrap_or("").to_string();
    Ok(CallOk { state, message })
}

fn state_only(state_value: Value) -> Result<CallOk, UiError> {
    Ok(CallOk { state: Some(parse_state(&state_value)?), message: String::new() })
}

/* ---------------- 后台任务 ---------------- */

pub async fn start_scan_job(force: bool) -> Result<String, UiError> {
    let r = start_scan(force)?;
    job_id_from(&r)
}

pub async fn start_describe_job(dir: PathBuf, names: Vec<String>) -> Result<String, UiError> {
    let body = json!({ "names": names, "force": true });
    let r = start_describe_groups(&dir, &body)?;
    job_id_from(&r)
}

pub async fn start_analyze_job(dir: PathBuf, name: String, expectation: String) -> Result<String, UiError> {
    let body = json!({ "name": name, "expectation": expectation });
    let r = start_analyze_group(&dir, &body)?;
    job_id_from(&r)
}

pub async fn start_regroup_job(dir: PathBuf, rules: String) -> Result<String, UiError> {
    let body = json!({ "rules": rules });
    let r = start_regroup_plan(&dir, &body)?;
    job_id_from(&r)
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct JobSnapshot {
    pub id: String,
    pub done: bool,
    pub pct: i64,
    pub message: String,
    pub error: Option<String>,
    pub code: Option<String>,
    pub cancelled: bool,
    pub state: Option<Value>,
}

pub fn job_snapshot(id: &str) -> Option<JobSnapshot> {
    let j = get_job(id)?;
    Some(JobSnapshot {
        id: j.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        done: j.get("done").and_then(|v| v.as_bool()).unwrap_or(false),
        pct: j.get("pct").and_then(|v| v.as_i64()).unwrap_or(0),
        message: j.get("message").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        error: j.get("error").and_then(|v| v.as_str()).map(String::from),
        code: j.get("code").and_then(|v| v.as_str()).map(String::from),
        cancelled: j.get("cancelled").and_then(|v| v.as_bool()).unwrap_or(false),
        state: j.get("state").filter(|v| v.is_object()).cloned(),
    })
}

pub fn cancel(id: &str) -> Result<(), UiError> {
    cancel_job(id)?;
    Ok(())
}

/* ---------------- 建议卡片单条操作 ---------------- */

pub async fn resuggest(appid: i64) -> Result<CallOk, UiError> {
    let st = resuggest_appid(appid).await?;
    state_only(st)
}

pub async fn ack(appid: i64) -> Result<CallOk, UiError> {
    let st = ack_appid(appid)?;
    state_only(st)
}

pub async fn ignore(appid: i64) -> Result<CallOk, UiError> {
    let st = ignore_appid(appid)?;
    state_only(st)
}

pub async fn unignore(appid: i64) -> Result<CallOk, UiError> {
    let st = unignore_appid(appid)?;
    state_only(st)
}

pub async fn reset(scope: String) -> Result<CallOk, UiError> {
    let st = reset_db(&scope)?;
    state_only(st)
}

/* ---------------- 采用 / 撤销 / 重置 / 恢复 ---------------- */

pub async fn apply_suggestions(dir: PathBuf, body: Value) -> Result<CallOk, UiError> {
    let r = apply_suggestions_with_dir(&dir, &body).await?;
    state_result(&r)
}

pub async fn undo_apply(dir: PathBuf, apply_id: String) -> Result<CallOk, UiError> {
    let body = json!({ "applyId": apply_id });
    let r = undo_apply_with_dir(&dir, &body).await?;
    state_result(&r)
}

pub async fn save_rules(dir: PathBuf, rules: String) -> Result<CallOk, UiError> {
    let r = save_regroup_rules(&dir, Some(&json!(rules)))?;
    let mut out = state_only(r)?;
    if out.message.is_empty() {
        out.message = "分组规则已保存".into();
    }
    Ok(out)
}

pub async fn apply_regroup(dir: PathBuf, plan_id: String) -> Result<CallOk, UiError> {
    let r = apply_regroup_plan_with_dir(&dir, Some(plan_id.as_str())).await?;
    state_result(&r)
}

pub async fn discard_regroup(dir: PathBuf) -> Result<CallOk, UiError> {
    let r = discard_regroup_plan(&dir)?;
    state_result(&r)
}

pub async fn restore_backup(dir: PathBuf, backup_id: String) -> Result<CallOk, UiError> {
    let body = json!({ "backupId": backup_id });
    let r = restore_backup_to_steam_with_dir(&dir, &body)?;
    state_result(&r)
}

/* ---------------- 设置 ---------------- */

pub async fn save_settings(dir: PathBuf, payload: Value) -> Result<CallOk, UiError> {
    let errors = validate_config_for_save(&payload);
    if !errors.is_empty() {
        return Err(UiError::new("BAD_CONFIG", errors.join("；")));
    }
    let saved = save_config(&dir, &payload)?;
    let _ = configure_proxy(&saved.network.proxy);
    let st = load_state_sync(&dir)?;
    Ok(CallOk { state: Some(st), message: String::new() })
}

pub async fn export_settings(dir: PathBuf) -> Result<Value, UiError> {
    let cfg = load_config(&dir);
    Ok(sanitize_config_for_export(&cfg))
}

pub async fn import_settings(dir: PathBuf, payload: Value) -> Result<CallOk, UiError> {
    let cur = load_config(&dir);
    let r = import_config_from_file(&payload, &cur);
    if !r.ok {
        return Err(UiError::new("BAD_CONFIG", r.errors.join("；")));
    }
    let patch = serde_json::to_value(&r.config).unwrap_or_else(|_| json!({}));
    let saved = save_config(&dir, &patch)?;
    let _ = configure_proxy(&saved.network.proxy);
    let st = load_state_sync(&dir)?;
    Ok(CallOk { state: Some(st), message: r.message })
}

/* ---------------- 测试连接 ---------------- */

/* ---------------- AI 配置方案（多套服务商配置，存 data/llm_profiles.json） ---------------- */

pub fn llm_profiles_path(dir: &Path) -> PathBuf {
    dir.join("llm_profiles.json")
}

/// 读取已保存的 AI 配置方案；文件不存在或损坏时返回空列表。
pub fn load_llm_profiles(dir: &Path) -> Vec<LlmProfile> {
    let v = sg_core::config::read_json_file(&llm_profiles_path(dir), || json!({ "profiles": [] }));
    let mut out: Vec<LlmProfile> = v
        .get("profiles")
        .cloned()
        .and_then(|p| serde_json::from_value(p).ok())
        .unwrap_or_default();
    out.retain(|p| !p.name.trim().is_empty());
    out
}

/// 保存 AI 配置方案（原子写入 data/llm_profiles.json）。
pub async fn save_llm_profiles(dir: PathBuf, profiles: Vec<LlmProfile>) -> Result<(), UiError> {
    let payload = json!({ "version": 1, "profiles": profiles });
    sg_core::config::write_json_atomic(&llm_profiles_path(&dir), &payload)?;
    Ok(())
}

pub async fn test_steam(api_key: String, steam_id: String, proxy: String) -> (Value, NetworkInfo) {
    let _ = configure_proxy(&proxy);
    let r = test_steam_connection(&api_key, &steam_id).await;
    (r, network_info())
}

pub async fn test_family(token: String, steam_id: String, api_key: String) -> Value {
    test_family_connection(&token, &steam_id, Some(api_key.as_str())).await
}

pub async fn test_llm(llm: Value) -> Value {
    let patch = json!({ "llm": llm });
    let mut cfg: Config = merge_config(&Config::default(), &patch);
    cfg.llm.timeout_ms = 60_000;
    let groups = vec![
        GroupPrompt {
            name: "动作冒险".into(),
            total: 12,
            examples: vec![
                GroupExample { name: "Hades".into() },
                GroupExample { name: "Dead Cells".into() },
            ],
        },
        GroupPrompt {
            name: "休闲放松".into(),
            total: 8,
            examples: vec![
                GroupExample { name: "Stardew Valley".into() },
                GroupExample { name: "Unpacking".into() },
            ],
        },
    ];
    let games = vec![GamePrompt {
        appid: 1145360,
        name: "Hades II".into(),
        playtime: 600,
        mode: "new".into(),
        current_groups: vec![],
        genres: vec!["动作".into(), "独立".into()],
        tags: vec!["Roguelike".into(), "Action Roguelike".into()],
        desc: "一款动作类 Roguelike 游戏。".into(),
    }];
    match call_llm(&cfg.llm, &groups, &games, None, None).await {
        Ok(content) => {
            let flat = content.split_whitespace().collect::<Vec<_>>().join(" ");
            let short: String = flat.chars().take(100).collect();
            json!({ "ok": true, "message": format!("模型已响应：{}", short) })
        }
        Err(e) => json!({ "ok": false, "error": e.message }),
    }
}

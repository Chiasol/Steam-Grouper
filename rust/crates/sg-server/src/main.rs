//! Steam 分组 AI 助手 · 本地服务（Rust 重写版）
//! 对应 Node 版 server/index.js：本机 HTTP 接口 + 静态前端 + 令牌/来源校验 + runtime.json + 端口顺延。

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Router;
use serde_json::{json, Map, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Notify;

use sg_core::app;
use sg_core::config::{
    load_config, merge_config, save_config, validate_config_for_save, Config,
};
use sg_core::config_io::{import_config_from_file, sanitize_config_for_export};
use sg_core::error::SgError;
use sg_core::jobs::{cancel_job, get_job};
use sg_core::llm::{call_llm, GamePrompt, GroupExample, GroupPrompt};
use sg_core::net::{configure_proxy, get_proxy_info};
use sg_core::ops::{apply_suggestions_with_dir, undo_apply_with_dir};
use sg_core::overview::{start_analyze_group, start_describe_groups};
use sg_core::prompts::{DEFAULT_SYSTEM_PROMPT, DEFAULT_USER_TEMPLATE};
use sg_core::regroup::{
    apply_regroup_plan_with_dir, discard_regroup_plan, restore_backup_to_steam_with_dir,
    save_regroup_rules, start_regroup_plan,
};
use sg_core::scan::{
    ack_appid, ignore_appid, resuggest_appid, reset_db, start_scan, unignore_appid,
};
use sg_core::security::check_api_request;
use sg_core::state::build_state;
use sg_core::steam::test_steam_connection;
use sg_core::steam_write::is_steam_running;
use sg_core::family::test_family_connection;
use sg_core::util::{iso_from_millis, now_ms, random_bytes};

const HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 5178;
const CONFLICT_CODES: [&str; 5] = ["STEAM_RUNNING", "JOB_BUSY", "STALE_PLAN", "NO_PLAN", "NOT_PENDING"];

struct AppState {
    data_dir: PathBuf,
    public_dir: PathBuf,
    token: String,
    shutdown: Notify,
}

fn main() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("创建 tokio 运行时失败");
    rt.block_on(async_main());
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

fn runtime_file(data_dir: &Path) -> PathBuf {
    data_dir.join("runtime.json")
}

fn write_runtime(data_dir: &Path, port: u16) {
    let _ = std::fs::create_dir_all(data_dir);
    let value = json!({
        "pid": std::process::id(),
        "port": port,
        "url": format!("http://{}:{}", HOST, port),
        "startedAt": sg_core::util::iso_now(),
    });
    if let Ok(text) = serde_json::to_string_pretty(&value) {
        let _ = std::fs::write(runtime_file(data_dir), text);
    }
}

fn clear_runtime(data_dir: &Path) {
    let file = runtime_file(data_dir);
    let Ok(text) = std::fs::read_to_string(&file) else { return };
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return };
    let pid = v.get("pid").and_then(|p| p.as_u64());
    if pid == Some(std::process::id() as u64) {
        let _ = std::fs::remove_file(&file);
    }
}

fn open_browser(url: &str) {
    if std::env::var("SG_NO_OPEN").ok().as_deref() == Some("1") {
        return;
    }
    #[cfg(target_os = "windows")]
    let spawned = std::process::Command::new("cmd")
        .args(["/c", "start", "", url])
        .spawn();
    #[cfg(target_os = "macos")]
    let spawned = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let spawned = std::process::Command::new("xdg-open").arg(url).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    let spawned: std::io::Result<std::process::Child> = Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "unsupported platform",
    ));
    let _ = spawned;
}

fn normalize_dir(p: &str) -> String {
    let s = p.trim().trim_end_matches(['/', '\\']);
    let s = if s.is_empty() { p.trim() } else { s };
    if cfg!(target_os = "windows") {
        s.replace('/', "\\").to_lowercase()
    } else {
        s.to_string()
    }
}

fn same_data_dir(remote: &str, data_dir: &Path) -> bool {
    if remote.trim().is_empty() {
        return false;
    }
    let local = data_dir.to_string_lossy().to_string();
    let local_abs = std::fs::canonicalize(data_dir)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| local.clone());
    let remote_abs = std::fs::canonicalize(remote)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| remote.to_string());
    normalize_dir(&remote) == normalize_dir(&local_abs)
        || normalize_dir(&remote_abs) == normalize_dir(&local_abs)
        || normalize_dir(remote) == normalize_dir(&local)
}

/// 探测端口上已有的 /api/state：Some(true) 表示同一份工具（同 data 目录），
/// Some(false) 表示别的程序/别的拷贝，None 表示不是本程序。
async fn probe_existing(port: u16, data_dir: &Path) -> Option<bool> {
    let fut = async {
        let mut stream = tokio::net::TcpStream::connect((HOST, port)).await.ok()?;
        stream
            .write_all(b"GET /api/state HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .await
            .ok()?;
        let mut buf: Vec<u8> = Vec::new();
        stream.read_to_end(&mut buf).await.ok()?;
        let text = String::from_utf8_lossy(&buf).to_string();
        let (head, body) = text.split_once("\r\n\r\n")?;
        if !head.starts_with("HTTP/1.1 200") && !head.starts_with("HTTP/1.0 200") {
            return Some(false);
        }
        let json_body = if head.to_lowercase().contains("transfer-encoding: chunked") {
            decode_chunked(body).unwrap_or_else(|| body.to_string())
        } else {
            body.to_string()
        };
        let v: Value = serde_json::from_str(&json_body).ok()?;
        let remote = v.get("dataDir").and_then(|d| d.as_str()).unwrap_or("");
        Some(same_data_dir(remote, data_dir))
    };
    match tokio::time::timeout(Duration::from_millis(1500), fut).await {
        Ok(v) => v,
        Err(_) => None,
    }
}

fn decode_chunked(body: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = body;
    loop {
        let (size_line, after) = rest.split_once("\r\n")?;
        let size = usize::from_str_radix(size_line.trim().split(';').next()?.trim(), 16).ok()?;
        if size == 0 {
            break;
        }
        if after.len() < size {
            return None;
        }
        out.push_str(&after[..size]);
        rest = after[size..].strip_prefix("\r\n").unwrap_or(&after[size..]);
    }
    Some(out)
}

/* ---------------- HTTP 响应工具 ---------------- */

fn respond_raw(status: u16, content_type: &str, body: Vec<u8>, no_store: bool) -> Response {
    let code = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut builder = Response::builder()
        .status(code)
        .header("Content-Type", content_type);
    if no_store {
        builder = builder.header("Cache-Control", "no-store");
    }
    builder.body(Body::from(body)).unwrap_or_else(|_| {
        Response::builder()
            .status(StatusCode::INTERNAL_SERVER_ERROR)
            .body(Body::empty())
            .unwrap()
    })
}

fn json_resp(status: u16, value: &Value) -> Response {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    respond_raw(status, "application/json; charset=utf-8", body, true)
}

fn error_status(code: &str) -> u16 {
    if CONFLICT_CODES.contains(&code) {
        409
    } else {
        400
    }
}

fn send_error(e: &SgError) -> Response {
    let code = if e.code.is_empty() { "ERROR" } else { e.code.as_str() };
    json_resp(
        error_status(code),
        &json!({ "ok": false, "error": e.message, "code": code }),
    )
}

fn text(status: u16, body: &str) -> Response {
    respond_raw(status, "text/plain; charset=utf-8", body.as_bytes().to_vec(), false)
}

/* ---------------- 主处理 ---------------- */

async fn handler(State(st): State<Arc<AppState>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let method = parts.method.as_str().to_uppercase();
    let path = parts.uri.path().to_string();
    let query = parts.uri.query().unwrap_or("").to_string();
    let mut headers: HashMap<String, String> = HashMap::new();
    for (name, value) in parts.headers.iter() {
        if let Ok(v) = value.to_str() {
            headers.insert(name.as_str().to_lowercase(), v.to_string());
        }
    }

    if path.starts_with("/api/") {
        if let Err(g) = check_api_request(&method, &headers, &st.token) {
            return json_resp(
                g.status,
                &json!({ "ok": false, "error": g.error, "code": g.code }),
            );
        }
        // 读取请求体（仅 POST 需要）
        let is_import = path == "/api/settings/import";
        let limit = if is_import { 4 * 1024 * 1024 } else { 1024 * 1024 };
        let mut body_val = Value::Object(Map::new());
        if method == "POST" {
            match axum::body::to_bytes(body, limit + 1).await {
                Ok(bytes) => {
                    if bytes.len() > limit {
                        return json_resp(400, &json!({ "ok": false, "error": "请求体过大" }));
                    }
                    if !bytes.is_empty() {
                        match serde_json::from_slice::<Value>(&bytes) {
                            Ok(v @ (Value::Object(_) | Value::Array(_))) => body_val = v,
                            Ok(_) => body_val = Value::Object(Map::new()),
                            Err(_) => {
                                return json_resp(
                                    400,
                                    &json!({ "ok": false, "error": "请求 JSON 格式错误" }),
                                )
                            }
                        }
                    }
                }
                Err(_) => return json_resp(400, &json!({ "ok": false, "error": "请求体过大" })),
            }
        }
        return handle_api(&st, &method, &path, &query, &body_val).await;
    }

    if method == "GET" || method == "HEAD" {
        return serve_static(&st.public_dir, &path, method == "HEAD").await;
    }
    text(405, "Method Not Allowed")
}

fn query_param(query: &str, key: &str) -> String {
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == key {
            return percent_decode(v).unwrap_or_else(|| v.to_string());
        }
    }
    String::new()
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let h = (bytes[i + 1] as char).to_digit(16)?;
            let l = (bytes[i + 2] as char).to_digit(16)?;
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn mime_of(ext: &str) -> &'static str {
    match ext {
        ".html" => "text/html; charset=utf-8",
        ".js" => "text/javascript; charset=utf-8",
        ".css" => "text/css; charset=utf-8",
        ".json" => "application/json; charset=utf-8",
        ".svg" => "image/svg+xml",
        ".png" => "image/png",
        ".ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}

/// 编译进可执行文件的前端资源：单文件发布时无需外置 public 目录。
fn embedded_asset(rel: &str) -> Option<(&'static str, &'static [u8])> {
    let (mime, bytes): (&'static str, &'static [u8]) = match rel {
        "index.html" => (
            "text/html; charset=utf-8",
            include_bytes!("../../../../public/index.html"),
        ),
        "style.css" => (
            "text/css; charset=utf-8",
            include_bytes!("../../../../public/style.css"),
        ),
        "js/core.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../../../../public/js/core.js"),
        ),
        "js/main.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../../../../public/js/main.js"),
        ),
        "js/view.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../../../../public/js/view.js"),
        ),
        "js/actions.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../../../../public/js/actions.js"),
        ),
        _ => return None,
    };
    Some((mime, bytes))
}

async fn serve_static(public_dir: &Path, path: &str, head_only: bool) -> Response {
    let decoded = match percent_decode(path) {
        Some(d) => d,
        None => return text(400, "Bad Request"),
    };
    if decoded == "/favicon.ico" {
        return Response::builder()
            .status(StatusCode::NO_CONTENT)
            .body(Body::empty())
            .unwrap();
    }
    let rel = if decoded == "/" { "/index.html" } else { decoded.as_str() };
    if rel.contains('\\') || rel.contains(':') || rel.contains('\0') {
        return text(403, "Forbidden");
    }
    let mut file = public_dir.to_path_buf();
    for comp in rel.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        if comp == ".." {
            return text(403, "Forbidden");
        }
        file.push(comp);
    }
    // 优先读磁盘上的 public 目录（便于开发时直接改前端），不存在时用内嵌资源
    let disk = tokio::fs::read(&file).await.ok();
    let (content_type, data): (&'static str, Vec<u8>) = match disk {
        Some(d) => {
            let ext = file
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| format!(".{}", e.to_lowercase()))
                .unwrap_or_default();
            (mime_of(&ext), d)
        }
        None => match embedded_asset(rel.trim_start_matches('/')) {
            Some((mime, bytes)) => (mime, bytes.to_vec()),
            None => return text(404, "Not Found"),
        },
    };
    if head_only {
        return respond_raw(200, content_type, Vec::new(), true);
    }
    respond_raw(200, content_type, data, true)
}

fn body_str<'a>(body: &'a Value, key: &str) -> &'a str {
    body.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

fn body_i64(body: &Value, key: &str) -> i64 {
    match body.get(key) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

async fn handle_api(
    st: &Arc<AppState>,
    method: &str,
    path: &str,
    query: &str,
    body: &Value,
) -> Response {
    let data_dir = &st.data_dir;
    let route = format!("{} {}", method, path);

    match route.as_str() {
        "GET /api/state" => {
            let mut state = build_state(data_dir);
            if let Some(o) = state.as_object_mut() {
                o.insert("dataDir".into(), json!(data_dir.to_string_lossy()));
                o.insert("csrfToken".into(), json!(st.token));
            }
            json_resp(200, &state)
        }
        "GET /api/defaults" => json_resp(
            200,
            &json!({
                "systemPrompt": DEFAULT_SYSTEM_PROMPT,
                "userPromptTemplate": DEFAULT_USER_TEMPLATE,
            }),
        ),
        "POST /api/shutdown" => {
            st.shutdown.notify_one();
            json_resp(200, &json!({ "ok": true }))
        }
        "GET /api/steam-status" => json_resp(
            200,
            &json!({ "running": is_steam_running(), "at": now_ms() }),
        ),
        "POST /api/scan" => {
            let force = body.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
            match start_scan(force) {
                Ok(r) => {
                    let mut out = Map::new();
                    out.insert("ok".into(), json!(true));
                    if let Value::Object(m) = r {
                        for (k, v) in m {
                            out.insert(k, v);
                        }
                    }
                    json_resp(200, &Value::Object(out))
                }
                Err(e) => send_error(&e),
            }
        }
        "POST /api/job/cancel" => {
            let job_id = body_str(body, "jobId").to_string();
            match cancel_job(&job_id) {
                Ok(r) => {
                    let mut out = Map::new();
                    out.insert("ok".into(), json!(true));
                    let mut jid = job_id.clone();
                    if let Value::Object(m) = r {
                        for (k, v) in m {
                            if k == "jobId" {
                                jid = v.as_str().unwrap_or("").to_string();
                            }
                            out.insert(k, v);
                        }
                    }
                    out.insert("job".into(), get_job(&jid).unwrap_or(Value::Null));
                    json_resp(200, &Value::Object(out))
                }
                Err(e) => send_error(&e),
            }
        }
        "GET /api/job" => {
            let id = query_param(query, "id");
            match get_job(&id) {
                Some(job) => json_resp(200, &json!({ "ok": true, "job": job })),
                None => json_resp(404, &json!({ "ok": false, "error": "任务不存在或已过期" })),
            }
        }
        "GET /api/settings/export" => {
            let config = load_config(data_dir);
            json_resp(200, &sanitize_config_for_export(&config))
        }
        "POST /api/settings/import" => {
            let config = load_config(data_dir);
            let r = import_config_from_file(body, &config);
            if !r.ok {
                return json_resp(
                    400,
                    &json!({ "ok": false, "error": r.errors.join("；"), "code": "BAD_CONFIG" }),
                );
            }
            let patch = serde_json::to_value(&r.config).unwrap_or_else(|_| json!({}));
            match save_config(data_dir, &patch) {
                Ok(saved) => {
                    let info = configure_proxy(&saved.network.proxy);
                    let _ = info;
                    json_resp(
                        200,
                        &json!({ "ok": true, "message": r.message, "state": build_state(data_dir) }),
                    )
                }
                Err(e) => send_error(&e),
            }
        }
        "POST /api/settings" => {
            let errors = validate_config_for_save(body);
            if !errors.is_empty() {
                return json_resp(400, &json!({ "ok": false, "error": errors.join("；") }));
            }
            match save_config(data_dir, body) {
                Ok(saved) => {
                    let _ = configure_proxy(&saved.network.proxy);
                    json_resp(200, &json!({ "ok": true, "state": build_state(data_dir) }))
                }
                Err(e) => send_error(&e),
            }
        }
        "POST /api/test/steam" => {
            if let Some(proxy) = body
                .get("network")
                .and_then(|n| n.get("proxy"))
                .and_then(|v| v.as_str())
            {
                let _ = configure_proxy(proxy);
            }
            let r = test_steam_connection(body_str(body, "steamApiKey"), body_str(body, "steamId64")).await;
            let mut out = match r {
                Value::Object(m) => m,
                _ => Map::new(),
            };
            out.insert(
                "network".into(),
                serde_json::to_value(get_proxy_info()).unwrap_or(Value::Null),
            );
            json_resp(200, &Value::Object(out))
        }
        "POST /api/test/family" => {
            let r = test_family_connection(
                body_str(body, "familyToken"),
                body_str(body, "steamId64"),
                Some(body_str(body, "steamApiKey")),
            )
            .await;
            json_resp(200, &r)
        }
        "POST /api/test/llm" => {
            let llm_patch = json!({ "llm": body.get("llm").cloned().unwrap_or_else(|| json!({})) });
            let mut llm = merge_config(&Config::default(), &llm_patch).llm;
            llm.timeout_ms = 60000;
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
            match call_llm(&llm, &groups, &games, None, None).await {
                Ok(content) => {
                    let flat = content.split_whitespace().collect::<Vec<_>>().join(" ");
                    let short: String = flat.chars().take(100).collect();
                    json_resp(
                        200,
                        &json!({ "ok": true, "message": format!("模型已响应：{}", short) }),
                    )
                }
                Err(e) => json_resp(200, &json!({ "ok": false, "error": e.message })),
            }
        }
        "POST /api/resuggest" => {
            let appid = body_i64(body, "appid");
            match resuggest_appid(appid).await {
                Ok(state) => json_resp(200, &json!({ "ok": true, "state": state })),
                Err(e) => send_error(&e),
            }
        }
        "POST /api/ack" => match ack_appid(body_i64(body, "appid")) {
            Ok(state) => json_resp(200, &json!({ "ok": true, "state": state })),
            Err(e) => send_error(&e),
        },
        "POST /api/ignore" => match ignore_appid(body_i64(body, "appid")) {
            Ok(state) => json_resp(200, &json!({ "ok": true, "state": state })),
            Err(e) => send_error(&e),
        },
        "POST /api/unignore" => match unignore_appid(body_i64(body, "appid")) {
            Ok(state) => json_resp(200, &json!({ "ok": true, "state": state })),
            Err(e) => send_error(&e),
        },
        "POST /api/overview/describe" => match start_describe_groups(data_dir, body) {
            Ok(r) => {
                let mut out = Map::new();
                out.insert("ok".into(), json!(true));
                if let Value::Object(m) = r {
                    for (k, v) in m {
                        out.insert(k, v);
                    }
                }
                json_resp(200, &Value::Object(out))
            }
            Err(e) => send_error(&e),
        },
        "POST /api/overview/analyze" => match start_analyze_group(data_dir, body) {
            Ok(r) => {
                let mut out = Map::new();
                out.insert("ok".into(), json!(true));
                if let Value::Object(m) = r {
                    for (k, v) in m {
                        out.insert(k, v);
                    }
                }
                json_resp(200, &Value::Object(out))
            }
            Err(e) => send_error(&e),
        },
        "POST /api/apply/suggestions" => match apply_suggestions_with_dir(data_dir, body).await {
            Ok(r) => json_resp(200, &r),
            Err(e) => send_error(&e),
        },
        "POST /api/applies/undo" => match undo_apply_with_dir(data_dir, body).await {
            Ok(r) => json_resp(200, &r),
            Err(e) => send_error(&e),
        },
        "POST /api/regroup/rules" => match save_regroup_rules(data_dir, body.get("rules")) {
            Ok(state) => json_resp(
                200,
                &json!({ "ok": true, "state": state, "message": "分组规则已保存" }),
            ),
            Err(e) => send_error(&e),
        },
        "POST /api/regroup/plan" => match start_regroup_plan(data_dir, body) {
            Ok(r) => {
                let mut out = Map::new();
                out.insert("ok".into(), json!(true));
                if let Value::Object(m) = r {
                    for (k, v) in m {
                        out.insert(k, v);
                    }
                }
                json_resp(200, &Value::Object(out))
            }
            Err(e) => send_error(&e),
        },
        "POST /api/regroup/apply" => {
            let plan_id = body.get("planId").and_then(|v| v.as_str()).map(String::from);
            match apply_regroup_plan_with_dir(data_dir, plan_id.as_deref()).await {
                Ok(r) => json_resp(200, &r),
                Err(e) => send_error(&e),
            }
        }
        "POST /api/regroup/discard" => match discard_regroup_plan(data_dir) {
            Ok(r) => json_resp(200, &r),
            Err(e) => send_error(&e),
        },
        "POST /api/backups/restore" => match restore_backup_to_steam_with_dir(data_dir, body) {
            Ok(r) => json_resp(200, &r),
            Err(e) => send_error(&e),
        },
        "POST /api/reset" => {
            let scope = body_str(body, "scope");
            if scope != "grouped" && scope != "all" {
                return json_resp(400, &json!({ "ok": false, "error": "未知的重置范围" }));
            }
            match reset_db(scope) {
                Ok(state) => json_resp(200, &json!({ "ok": true, "state": state })),
                Err(e) => send_error(&e),
            }
        }
        _ => json_resp(404, &json!({ "ok": false, "error": "接口不存在" })),
    }
}

async fn async_main() {
    let data_dir = app::data_dir();
    let public_dir = app::public_dir();
    let _ = std::fs::create_dir_all(&data_dir);

    let config = load_config(&data_dir);
    let info = configure_proxy(&config.network.proxy);
    if info.active {
        println!("  网络代理：{}（{}）", info.proxy_url, info.source);
    } else if !info.error.is_empty() {
        println!("  网络代理未启用：{}（Steam 接口将直连）", info.error);
    } else if !info.note.is_empty() {
        println!("  网络代理：{}", info.note);
    } else {
        println!("  网络代理：直连（未检测到可用的系统代理）");
    }

    let token = hex_of(&random_bytes(24));
    let base_port: u16 = std::env::var("SG_PORT")
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|p| *p > 0)
        .unwrap_or(DEFAULT_PORT);

    let state = Arc::new(AppState {
        data_dir: data_dir.clone(),
        public_dir: public_dir.clone(),
        token,
        shutdown: Notify::new(),
    });

    // 端口绑定（被占用时先探测是否同一份工具已在运行；否则顺延最多 10 次）
    let mut port = base_port;
    let mut listener = None;
    for attempt in 0..=10u16 {
        let p = base_port.saturating_add(attempt);
        match tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], p))).await {
            Ok(l) => {
                port = p;
                listener = Some(l);
                break;
            }
            Err(e) => {
                if e.kind() == std::io::ErrorKind::AddrInUse && attempt < 10 {
                    if let Some(true) = probe_existing(p, &data_dir).await {
                        println!("steam-grouper 已经在运行：http://{}:{}", HOST, p);
                        open_browser(&format!("http://{}:{}", HOST, p));
                        std::process::exit(0);
                    }
                    continue;
                }
                eprintln!("启动失败：{}", e);
                std::process::exit(1);
            }
        }
    }
    let Some(listener) = listener else {
        eprintln!("启动失败：没有可用端口");
        std::process::exit(1);
    };

    let app = Router::new()
        .fallback(handler)
        .with_state(state.clone());

    let url = format!("http://{}:{}", HOST, port);
    println!();
    println!("  Steam 分组 AI 助手 已启动");
    println!("  请在浏览器打开：{}", url);
    println!("  使用方式：先在设置里填好 SteamID64 与 API Key；每次扫描前请完全退出 Steam。");
    println!("  按 Ctrl+C 可停止本程序；后台启动时点页面右上角「退出程序」即可停止。");
    println!();

    write_runtime(&data_dir, port);
    open_browser(&url);

    let serve_fut = async move { axum::serve(listener, app).await };
    tokio::pin!(serve_fut);
    let shutdown_fut = state.shutdown.notified();
    tokio::pin!(shutdown_fut);

    tokio::select! {
        r = &mut serve_fut => {
            if let Err(e) = r {
                eprintln!("服务异常退出：{}", e);
            }
        }
        _ = &mut shutdown_fut => {
            // 给正在发送的响应留一点时间
            let _ = tokio::time::timeout(Duration::from_millis(400), &mut serve_fut).await;
        }
        _ = tokio::signal::ctrl_c() => {}
    }
    clear_runtime(&data_dir);
    let _ = iso_from_millis(now_ms());
    std::process::exit(0);
}

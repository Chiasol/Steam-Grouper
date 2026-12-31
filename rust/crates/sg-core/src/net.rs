//! 外网请求网络层（对应 Node 版 net.js）：
//! 解析代理（设置 / 环境变量 / Windows 系统代理）、统一走代理、超时 / 429 / 5xx 自动重试。

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::watch;

use crate::error::SgError;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProxyInfo {
    pub proxy_url: String,
    pub source: String,
    pub note: String,
    pub active: bool,
    pub error: String,
}

#[derive(Debug, Clone)]
struct Resolved {
    proxy_url: String,
    source: String,
    note: String,
}

struct NetState {
    info: ProxyInfo,
    client: Option<reqwest::Client>,
}

fn state() -> &'static Mutex<NetState> {
    static S: OnceLock<Mutex<NetState>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(NetState {
            info: ProxyInfo {
                source: "direct".into(),
                ..Default::default()
            },
            client: None,
        })
    })
}

/// 把「host:port」/「http://host:port」规整成代理 URL；无效或 SOCKS 返回空串。
pub fn parse_proxy_url(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    let lower = s.to_lowercase();
    if lower.starts_with("socks") {
        return String::new();
    }
    let with_scheme = if lower.starts_with("http://") || lower.starts_with("https://") {
        s.to_string()
    } else if s.contains("://") {
        // 其它协议（如 ftp://）不支持
        return String::new();
    } else {
        format!("http://{}", s)
    };
    let rest = if let Some(r) = with_scheme.strip_prefix("http://") {
        format!("http://{}", r)
    } else if let Some(r) = with_scheme.strip_prefix("https://") {
        format!("https://{}", r)
    } else {
        return String::new();
    };
    let scheme_end = rest.find("://").unwrap() + 3;
    let after = &rest[scheme_end..];
    let host_end = after.find('/').unwrap_or(after.len());
    let host = &after[..host_end];
    if host.is_empty() || host.starts_with(':') {
        return String::new();
    }
    // 校验端口（若有）为数字
    if let Some(idx) = host.rfind(':') {
        if !host.starts_with('[') || host.contains("]:") {
            let port = &host[idx + 1..];
            if !port.is_empty() && !port.bytes().all(|b| b.is_ascii_digit()) {
                return String::new();
            }
        }
    }
    format!("{}{}", &rest[..scheme_end], host)
}

/// 解析 Windows 注册表 ProxyServer 值，如「127.0.0.1:7897」或「http=...;https=...」。
pub fn parse_proxy_server(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    let mut picked = s.to_string();
    if s.contains('=') {
        let mut http = String::new();
        let mut https = String::new();
        for part in s.split(';') {
            if let Some(i) = part.find('=') {
                if i > 0 {
                    let k = part[..i].trim().to_lowercase();
                    let v = part[i + 1..].trim().to_string();
                    if k == "https" {
                        https = v;
                    } else if k == "http" {
                        http = v;
                    }
                }
            }
        }
        picked = if !https.is_empty() { https } else { http };
    }
    parse_proxy_url(&picked)
}

pub fn detect_windows_system_proxy() -> String {
    #[allow(unused_mut)]
    let mut cmd = std::process::Command::new("reg");
    cmd.args([
        "query",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
    ]);
    // GUI 子系统下不隐藏控制台的话，调用 reg 时会闪出一个黑框
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output();
    let Ok(out) = out else {
        return String::new();
    };
    let txt = String::from_utf8_lossy(&out.stdout).to_string();
    let mut enabled: Option<String> = None;
    let mut server: Option<String> = None;
    for line in txt.lines() {
        let lower = line.to_lowercase();
        if let Some(pos) = lower.find("proxyenable") {
            let after = &line[pos..];
            if let Some(p) = after.to_lowercase().find("reg_dword") {
                let val = after[p + "reg_dword".len()..].trim();
                enabled = Some(val.to_string());
            }
        }
        if let Some(pos) = lower.find("proxyserver") {
            let after = &line[pos..];
            if let Some(p) = after.to_lowercase().find("reg_sz") {
                server = Some(after[p + "reg_sz".len()..].trim().to_string());
            }
        }
    }
    let Some(en) = enabled else {
        return String::new();
    };
    let val = if let Some(hex) = en.strip_prefix("0x").or_else(|| en.strip_prefix("0X")) {
        u64::from_str_radix(hex.trim(), 16).unwrap_or(0)
    } else {
        en.trim().parse::<u64>().unwrap_or(0)
    };
    if val != 1 {
        return String::new();
    }
    match server {
        Some(s) => parse_proxy_server(&s),
        None => String::new(),
    }
}

fn resolve_proxy_setting(explicit: &str) -> Resolved {
    let raw = explicit.trim();
    if !raw.is_empty() && !raw.eq_ignore_ascii_case("auto") {
        if matches!(raw.to_lowercase().as_str(), "off" | "none" | "direct" | "直连") {
            return Resolved {
                proxy_url: String::new(),
                source: "off".into(),
                note: "已按设置强制直连".into(),
            };
        }
        if raw.to_lowercase().starts_with("socks") {
            return Resolved {
                proxy_url: String::new(),
                source: "off".into(),
                note: "不支持 SOCKS 代理，已直连".into(),
            };
        }
        let u = parse_proxy_url(raw);
        if !u.is_empty() {
            return Resolved {
                proxy_url: u,
                source: "config".into(),
                note: String::new(),
            };
        }
        return Resolved {
            proxy_url: String::new(),
            source: "off".into(),
            note: "代理地址格式不对（应为 http://主机:端口），已直连".into(),
        };
    }

    for key in ["SG_PROXY", "HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
        if let Ok(v) = std::env::var(key) {
            let v = v.trim();
            if v.is_empty() || v.to_lowercase().starts_with("socks") {
                continue;
            }
            let u = parse_proxy_url(v);
            if !u.is_empty() {
                return Resolved {
                    proxy_url: u,
                    source: format!("env:{}", key),
                    note: String::new(),
                };
            }
        }
    }

    if let Ok(sys_env) = std::env::var("SG_SYSTEM_PROXY") {
        let v = sys_env.trim();
        if !v.is_empty() {
            let u = parse_proxy_url(v);
            if !u.is_empty() {
                return Resolved {
                    proxy_url: u,
                    source: "system".into(),
                    note: String::new(),
                };
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        let u = detect_windows_system_proxy();
        if !u.is_empty() {
            return Resolved {
                proxy_url: u,
                source: "system".into(),
                note: String::new(),
            };
        }
    }

    Resolved {
        proxy_url: String::new(),
        source: "direct".into(),
        note: String::new(),
    }
}

fn build_client(proxy_url: &str) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder().user_agent("steam-grouper/2.0");
    if proxy_url.is_empty() {
        builder = builder.no_proxy();
    } else {
        match reqwest::Proxy::all(proxy_url) {
            Ok(p) => builder = builder.proxy(p),
            Err(e) => return Err(format!("代理地址无法使用：{}", e)),
        }
    }
    builder.build().map_err(|e| format!("创建网络客户端失败：{}", e))
}

/// 根据配置启用/更新代理；不传值时自动探测系统代理。返回当前状态供界面显示。
pub fn configure_proxy(value: &str) -> ProxyInfo {
    let resolved = resolve_proxy_setting(value);
    let mut st = state().lock().unwrap();
    if resolved.proxy_url.is_empty() {
        let client = build_client("").ok();
        st.info = ProxyInfo {
            proxy_url: String::new(),
            source: resolved.source,
            note: resolved.note,
            active: false,
            error: String::new(),
        };
        st.client = client;
        return st.info.clone();
    }
    match build_client(&resolved.proxy_url) {
        Ok(c) => {
            st.client = Some(c);
            st.info = ProxyInfo {
                proxy_url: resolved.proxy_url,
                source: resolved.source,
                note: resolved.note,
                active: true,
                error: String::new(),
            };
        }
        Err(e) => {
            st.client = build_client("").ok();
            st.info = ProxyInfo {
                proxy_url: resolved.proxy_url,
                source: resolved.source,
                note: resolved.note,
                active: false,
                error: e,
            };
        }
    }
    st.info.clone()
}

pub fn get_proxy_info() -> ProxyInfo {
    state().lock().unwrap().info.clone()
}

fn client() -> Result<reqwest::Client, SgError> {
    let mut st = state().lock().unwrap();
    if let Some(c) = &st.client {
        return Ok(c.clone());
    }
    match build_client("") {
        Ok(c) => {
            st.client = Some(c.clone());
            Ok(c)
        }
        Err(e) => Err(SgError::new("NETWORK", e)),
    }
}

/// 把网络异常翻译成简短中文原因。
pub fn net_error_reason(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        return "连接超时".into();
    }
    // 逐层查看错误链里的底层原因
    let mut text = err.to_string();
    let mut src: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(err);
    while let Some(e) = src {
        text.push(' ');
        text.push_str(&e.to_string());
        src = e.source();
    }
    let lower = text.to_lowercase();
    if lower.contains("dns") || lower.contains("failed to lookup") || lower.contains("name or service") {
        return "域名解析失败".into();
    }
    if lower.contains("refused") {
        return "连接被拒绝".into();
    }
    if lower.contains("reset") || lower.contains("forcibly closed") || lower.contains("eof") {
        return "连接被重置".into();
    }
    if lower.contains("certificate") || lower.contains("tls") || lower.contains("ssl") {
        return "HTTPS 证书校验失败".into();
    }
    let msg = err.to_string();
    msg.chars().take(80).collect()
}

#[derive(Debug, Clone, Copy)]
pub struct RetryOpts {
    pub attempts: u32,
    pub timeout_ms: u64,
    pub delay_ms: u64,
}

impl Default for RetryOpts {
    fn default() -> Self {
        Self {
            attempts: 3,
            timeout_ms: 20_000,
            delay_ms: 700,
        }
    }
}

fn headers_from(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in pairs {
        if let (Ok(name), Ok(val)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v)) {
            h.insert(name, val);
        }
    }
    h
}

fn is_retryable_status(status: u16) -> bool {
    status == 429 || status >= 500
}

async fn wait_cancel(cancel: &mut Option<watch::Receiver<bool>>) {
    if let Some(rx) = cancel {
        let _ = rx.changed().await;
    } else {
        std::future::pending::<()>().await;
    }
}

fn cancelled_now(cancel: &Option<watch::Receiver<bool>>) -> bool {
    cancel.as_ref().map(|rx| *rx.borrow()).unwrap_or(false)
}

/// 带重试的请求：网络异常 / 超时 / HTTP 429 / 5xx 重试，其余 4xx 直接返回。
/// 失败时返回的 SgError.message 为中文原因（或「任务已取消」），code 为 CANCELLED 或 NETWORK。
pub async fn fetch_with_retry(
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&Value>,
    opts: RetryOpts,
    mut cancel: Option<watch::Receiver<bool>>,
) -> Result<reqwest::Response, SgError> {
    let attempts = opts.attempts.max(1);
    let timeout_ms = opts.timeout_ms.max(1000);
    let c = client()?;
    let mut last_reason = String::from("网络请求失败");
    for i in 1..=attempts {
        if cancelled_now(&cancel) {
            return Err(SgError::new("CANCELLED", "任务已取消"));
        }
        let mut req = c
            .request(reqwest::Method::GET, url)
            .headers(headers_from(headers))
            .timeout(Duration::from_millis(timeout_ms));
        if let Some(b) = body {
            req = req.json(b);
        }
        let fut = req.send();
        tokio::pin!(fut);
        let res = tokio::select! {
            r = &mut fut => Some(r),
            _ = wait_cancel(&mut cancel) => None,
        };
        match res {
            None => return Err(SgError::new("CANCELLED", "任务已取消")),
            Some(Ok(resp)) => {
                let status = resp.status().as_u16();
                if is_retryable_status(status) && i < attempts {
                    tokio::time::sleep(Duration::from_millis(opts.delay_ms.saturating_mul(i as u64))).await;
                    continue;
                }
                return Ok(resp);
            }
            Some(Err(e)) => {
                if cancelled_now(&cancel) {
                    return Err(SgError::new("CANCELLED", "任务已取消"));
                }
                last_reason = net_error_reason(&e);
                if i < attempts {
                    tokio::time::sleep(Duration::from_millis(opts.delay_ms.saturating_mul(i as u64))).await;
                    continue;
                }
            }
        }
    }
    Err(SgError::new("NETWORK", last_reason))
}

/// 向非 Steam 的普通接口（大模型等）发 POST JSON 请求；不走代理重试，超时使用调用方给定的毫秒数。
pub async fn post_json(
    url: &str,
    headers: &[(&str, &str)],
    body: &Value,
    timeout_ms: u64,
    cancel: Option<watch::Receiver<bool>>,
) -> Result<(u16, String), SgError> {
    let c = client()?;
    let mut req = c
        .request(reqwest::Method::POST, url)
        .headers(headers_from(headers))
        .timeout(Duration::from_millis(timeout_ms.max(1000)))
        .json(body);
    // 重定向策略与大模型接口无关，保留默认
    let _ = &mut req;
    let fut = req.send();
    tokio::pin!(fut);
    let mut cancel = cancel;
    let res = tokio::select! {
        r = &mut fut => Some(r),
        _ = wait_cancel(&mut cancel) => None,
    };
    match res {
        None => Err(SgError::new("CANCELLED", "任务已取消")),
        Some(Ok(resp)) => {
            let status = resp.status().as_u16();
            let text = resp
                .text()
                .await
                .map_err(|e| SgError::new("NETWORK", net_error_reason(&e)))?;
            Ok((status, text))
        }
        Some(Err(e)) => {
            if cancelled_now(&cancel) {
                Err(SgError::new("CANCELLED", "任务已取消"))
            } else {
                Err(SgError::new("NETWORK", net_error_reason(&e)))
            }
        }
    }
}

pub async fn get_text(
    url: &str,
    headers: &[(&str, &str)],
    timeout_ms: u64,
    cancel: Option<watch::Receiver<bool>>,
) -> Result<(u16, String), SgError> {
    let c = client()?;
    let req = c
        .request(reqwest::Method::GET, url)
        .headers(headers_from(headers))
        .timeout(Duration::from_millis(timeout_ms.max(1000)));
    let fut = req.send();
    tokio::pin!(fut);
    let mut cancel = cancel;
    let res = tokio::select! {
        r = &mut fut => Some(r),
        _ = wait_cancel(&mut cancel) => None,
    };
    match res {
        None => Err(SgError::new("CANCELLED", "任务已取消")),
        Some(Ok(resp)) => {
            let status = resp.status().as_u16();
            let text = resp
                .text()
                .await
                .map_err(|e| SgError::new("NETWORK", net_error_reason(&e)))?;
            Ok((status, text))
        }
        Some(Err(e)) => {
            if cancelled_now(&cancel) {
                Err(SgError::new("CANCELLED", "任务已取消"))
            } else {
                Err(SgError::new("NETWORK", net_error_reason(&e)))
            }
        }
    }
}

/// GET 原始字节（图片等小文件）。非 2xx 时返回空字节，由调用方按状态码处理。
/// 走全局代理配置，与其它网络请求保持一致。
pub async fn get_bytes(url: &str, timeout_ms: u64) -> Result<(u16, Vec<u8>), SgError> {
    let c = client()?;
    let resp = c
        .request(reqwest::Method::GET, url)
        .timeout(Duration::from_millis(timeout_ms.max(1000)))
        .send()
        .await
        .map_err(|e| SgError::new("NETWORK", net_error_reason(&e)))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Ok((status, Vec::new()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| SgError::new("NETWORK", net_error_reason(&e)))?;
    Ok((status, bytes.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_url_parsing() {
        assert_eq!(parse_proxy_url("127.0.0.1:7897"), "http://127.0.0.1:7897");
        assert_eq!(parse_proxy_url("http://127.0.0.1:7897/some/path"), "http://127.0.0.1:7897");
        assert_eq!(parse_proxy_url("socks5://127.0.0.1:1080"), "");
        assert_eq!(parse_proxy_url("ftp://host:21"), "");
        assert_eq!(parse_proxy_url(""), "");
        assert_eq!(
            parse_proxy_server("http=127.0.0.1:7890;https=127.0.0.1:7897"),
            "http://127.0.0.1:7897"
        );
        assert_eq!(parse_proxy_server("127.0.0.1:7897"), "http://127.0.0.1:7897");
    }
}

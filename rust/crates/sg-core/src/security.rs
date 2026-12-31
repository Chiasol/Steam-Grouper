//! 本地 HTTP 接口防护（对应 Node 版 security.js）：
//! 只接受本机 Host；写操作必须带 X-SG-Token 且 Content-Type 为 application/json；Origin 需同源。

use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct GuardRejection {
    pub status: u16,
    pub code: String,
    pub error: String,
}

const LOCAL_HOSTS: [&str; 4] = ["127.0.0.1", "localhost", "[::1]", "::1"];

pub fn host_name_of(host_header: &str) -> String {
    let raw = host_header.trim().to_lowercase();
    if raw.is_empty() {
        return String::new();
    }
    if raw.starts_with('[') {
        return match raw.find(']') {
            Some(end) => raw[..=end].to_string(),
            None => raw,
        };
    }
    match raw.find(':') {
        Some(i) => raw[..i].to_string(),
        None => raw,
    }
}

pub fn is_allowed_host(host_header: &str) -> bool {
    let name = host_name_of(host_header);
    LOCAL_HOSTS.contains(&name.as_str())
}

pub fn is_allowed_origin(origin: &str, host_header: &str) -> bool {
    if origin.is_empty() {
        return true;
    }
    let o = origin.trim();
    let rest = match o.strip_prefix("http://") {
        Some(r) => r,
        None => return false,
    };
    let hostpart = rest.split('/').next().unwrap_or("");
    !hostpart.is_empty() && hostpart.eq_ignore_ascii_case(host_header.trim())
}

pub fn is_json_request(headers: &HashMap<String, String>) -> bool {
    let ct = header_value(headers, "content-type").to_lowercase();
    ct.split(';').next().unwrap_or("").trim() == "application/json"
}

pub fn header_value(headers: &HashMap<String, String>, name: &str) -> String {
    headers
        .get(&name.to_lowercase())
        .cloned()
        .unwrap_or_default()
}

pub fn is_mutation_method(method: &str) -> bool {
    !matches!(method.to_uppercase().as_str(), "GET" | "HEAD" | "OPTIONS")
}

pub fn check_api_request(
    method: &str,
    headers: &HashMap<String, String>,
    token: &str,
) -> Result<(), GuardRejection> {
    let host = header_value(headers, "host");
    if !is_allowed_host(&host) {
        return Err(GuardRejection {
            status: 403,
            code: "BAD_HOST".into(),
            error: "只接受本机地址访问（127.0.0.1 / localhost）。".into(),
        });
    }
    if !is_mutation_method(method) {
        return Ok(());
    }
    if !is_json_request(headers) {
        return Err(GuardRejection {
            status: 415,
            code: "BAD_CONTENT_TYPE".into(),
            error: "请求必须使用 application/json。".into(),
        });
    }
    let origin = header_value(headers, "origin");
    if !is_allowed_origin(&origin, &host) {
        return Err(GuardRejection {
            status: 403,
            code: "BAD_ORIGIN".into(),
            error: "拒绝跨站请求。".into(),
        });
    }
    let given = header_value(headers, "x-sg-token");
    if token.is_empty() || given != token {
        return Err(GuardRejection {
            status: 403,
            code: "BAD_TOKEN".into(),
            error: "请求令牌无效（服务可能已重启），请刷新页面后重试。".into(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_lowercase(), v.to_string())).collect()
    }

    #[test]
    fn host_and_origin_checks() {
        assert!(is_allowed_host("127.0.0.1:5178"));
        assert!(is_allowed_host("localhost:5178"));
        assert!(!is_allowed_host("evil.example:5178"));
        assert!(is_allowed_origin("http://127.0.0.1:5178", "127.0.0.1:5178"));
        assert!(!is_allowed_origin("https://evil.example", "127.0.0.1:5178"));
        assert!(!is_allowed_origin("http://127.0.0.1:5178", "127.0.0.1:5179"));
    }

    #[test]
    fn mutation_requires_json_origin_token() {
        let ok = headers(&[
            ("host", "127.0.0.1:5178"),
            ("content-type", "application/json; charset=utf-8"),
            ("origin", "http://127.0.0.1:5178"),
            ("x-sg-token", "abc"),
        ]);
        assert!(check_api_request("POST", &ok, "abc").is_ok());
        let mut no_token = ok.clone();
        no_token.remove("x-sg-token");
        assert_eq!(check_api_request("POST", &no_token, "abc").unwrap_err().code, "BAD_TOKEN");
        let mut bad_ct = ok.clone();
        bad_ct.insert("content-type".into(), "text/plain".into());
        assert_eq!(check_api_request("POST", &bad_ct, "abc").unwrap_err().code, "BAD_CONTENT_TYPE");
        let get = headers(&[("host", "127.0.0.1:5178")]);
        assert!(check_api_request("GET", &get, "abc").is_ok());
    }
}

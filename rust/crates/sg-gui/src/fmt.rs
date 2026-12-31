//! 格式化工具：时长、时间、置信度、网络摘要（对齐旧版 core.js / view.js）。

use chrono::{DateTime, Local};

use crate::model::{Analysis, NetworkInfo, OverviewGroup};

pub fn fmt_playtime(min: i64) -> String {
    let m = min.max(0);
    if m < 60 {
        return format!("{} 分钟", m);
    }
    let h = m as f64 / 60.0;
    if h >= 100.0 {
        format!("{} 小时", h.round() as i64)
    } else {
        format!("{:.1} 小时", h)
    }
}

pub fn fmt_time(iso: &str) -> String {
    if iso.is_empty() {
        return "—".into();
    }
    match DateTime::parse_from_rfc3339(iso) {
        Ok(dt) => dt.with_timezone(&Local).format("%m-%d %H:%M").to_string(),
        Err(_) => iso.to_string(),
    }
}

pub fn conf_label(c: &str) -> &'static str {
    match c {
        "high" => "把握大",
        "medium" => "把握中等",
        _ => "把握低",
    }
}

pub fn network_summary(n: &NetworkInfo) -> String {
    if n.active {
        let src = match n.source.as_str() {
            "system" => "系统代理",
            "config" => "手动指定",
            s if s.starts_with("env") => "环境变量",
            _ => "",
        };
        if src.is_empty() {
            format!("当前生效：{}", n.proxy_url)
        } else {
            format!("当前生效：{}（{}）", n.proxy_url, src)
        }
    } else if !n.error.is_empty() {
        format!("当前未启用代理：{}", n.error)
    } else if !n.note.is_empty() {
        format!("当前：{}", n.note)
    } else {
        "当前生效：直连（未检测到可用的系统代理）".into()
    }
}

pub fn apply_kind_label(kind: &str) -> String {
    match kind {
        "suggestions" => "采用建议".into(),
        "regroup" => "按规则重置".into(),
        "restore" => "恢复备份".into(),
        "undo" => "撤销采用".into(),
        other => {
            if other.is_empty() {
                "写入".into()
            } else {
                other.to_string()
            }
        }
    }
}

/// 总览里「复制调整清单」的文本（对齐旧版 ovPlanText）。
pub fn overview_plan_text(g: &OverviewGroup) -> String {
    let Some(a) = &g.analysis else {
        return String::new();
    };
    let mut lines = vec![format!("【「{}」按预期调整清单】", g.name)];
    let name_reason = if a.name_reason.is_empty() {
        String::new()
    } else {
        format!("（{}）", a.name_reason)
    };
    if !a.suggested_name.is_empty() && a.suggested_name != g.name {
        lines.push(format!("组名建议：{} → {}{}", g.name, a.suggested_name, name_reason));
    } else {
        lines.push(format!("组名建议：保持「{}」{}", g.name, name_reason));
    }
    lines.push(format!("你的预期：{}", g.expectation));
    if !a.moves.is_empty() {
        lines.push(String::new());
        lines.push("从本组移出：".into());
        for m in &a.moves {
            lines.push(format!(
                "- {} ({}) → {}{}｜{}",
                m.name,
                m.appid,
                m.to_group,
                if m.is_new_group { "（新分组）" } else { "" },
                m.reason
            ));
        }
    }
    if !a.adds.is_empty() {
        lines.push(String::new());
        lines.push("未分组游戏加入本组：".into());
        for m in &a.adds {
            lines.push(format!("- {} ({}) → 加入「{}」｜{}", m.name, m.appid, g.name, m.reason));
        }
    }
    if a.moves.is_empty() && a.adds.is_empty() {
        lines.push(String::new());
        lines.push("无需调整：组内都保留，无未分组游戏加入。".into());
    }
    lines.join("\n")
}

/// 当前总览里的空结果判断辅助。
pub fn analysis_has_plan(a: &Analysis) -> bool {
    !a.moves.is_empty() || !a.adds.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playtime_formats() {
        assert_eq!(fmt_playtime(0), "0 分钟");
        assert_eq!(fmt_playtime(59), "59 分钟");
        assert_eq!(fmt_playtime(60), "1.0 小时");
        assert_eq!(fmt_playtime(90), "1.5 小时");
        assert_eq!(fmt_playtime(5940), "99.0 小时");
        // 100 小时及以上取整
        assert_eq!(fmt_playtime(6000), "100 小时");
        assert_eq!(fmt_playtime(-5), "0 分钟");
    }

    #[test]
    fn time_formats() {
        assert_eq!(fmt_time(""), "—");
        assert_eq!(fmt_time("not-a-date"), "not-a-date");
        let s = fmt_time("2026-12-19T12:19:00Z");
        assert_eq!(s.len(), 11, "格式应为 MM-DD HH:MM：{}", s);
        assert!(s.starts_with("12-"));
    }

    #[test]
    fn labels_and_network() {
        assert_eq!(conf_label("high"), "把握大");
        assert_eq!(conf_label("medium"), "把握中等");
        assert_eq!(conf_label("low"), "把握低");
        assert_eq!(conf_label("?"), "把握低");
        assert_eq!(apply_kind_label("suggestions"), "采用建议");
        assert_eq!(apply_kind_label("regroup"), "按规则重置");
        assert_eq!(apply_kind_label("restore"), "恢复备份");
        assert_eq!(apply_kind_label("undo"), "撤销采用");
        assert_eq!(apply_kind_label(""), "写入");
        assert_eq!(apply_kind_label("other"), "other");

        let mut n = NetworkInfo::default();
        assert_eq!(network_summary(&n), "当前生效：直连（未检测到可用的系统代理）");
        n.note = "直连".into();
        assert_eq!(network_summary(&n), "当前：直连");
        n.error = "检测失败".into();
        assert_eq!(network_summary(&n), "当前未启用代理：检测失败");
        n.active = true;
        n.proxy_url = "http://127.0.0.1:7890".into();
        n.source = "system".into();
        assert_eq!(network_summary(&n), "当前生效：http://127.0.0.1:7890（系统代理）");
        n.source = "config".into();
        assert_eq!(network_summary(&n), "当前生效：http://127.0.0.1:7890（手动指定）");
        n.source = "env:HTTP_PROXY".into();
        assert_eq!(network_summary(&n), "当前生效：http://127.0.0.1:7890（环境变量）");
        n.source = "other".into();
        assert_eq!(network_summary(&n), "当前生效：http://127.0.0.1:7890");
    }
}

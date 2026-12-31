//! 分组命名规律：从现有分组名归纳语言、大小写、词数、连接符等风格（对应 Node 版 naming.js）。

use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

fn cjk_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[\u{3400}-\u{9fff}]").unwrap())
}
fn latin_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[A-Za-z]").unwrap())
}
fn placeholder_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(?i)^(?:新分组|新组|新增分组|其他|其它|其他组|其它组|未分类|未分组|待定|杂项|其他游戏|其它游戏|other|others|misc|miscellaneous|uncategorized|unsorted|new\s*group|group|tbd|to\s*be\s*(?:sorted|classified))$").unwrap()
    })
}
fn series_plain_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?s)^\s*(\d{1,3})(\s*)([|｜:：.．、\-–—])(\s*)(\S[\s\S]*)$").unwrap())
}
fn series_bracket_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?s)^\s*([\[【(（])\s*(\d{1,3})\s*([\]】)）])(\s*)(\S[\s\S]*)$").unwrap())
}
fn latin_word_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[A-Za-z][A-Za-z'’]*").unwrap())
}
fn digit_prefix_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^\d+\s*-\s*[A-Za-z]").unwrap())
}
fn latin_hyphen_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[A-Za-z]-[A-Za-z]").unwrap())
}
fn not_latin_or_digit_start_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[~\d]").unwrap())
}
fn tilde_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^~").unwrap())
}
fn long_word_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[A-Z]{2,}$").unwrap())
}
fn combined_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[&/+]").unwrap())
}
fn trailing_digits_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[\s_-]*\d+$").unwrap())
}

pub const SMALL_WORDS: [&str; 18] = [
    "a", "an", "and", "as", "at", "but", "by", "for", "from", "in", "into", "of", "on", "or", "the",
    "to", "vs", "with",
];

pub const GENERIC_TAGS: [&str; 13] = [
    "free to play",
    "early access",
    "indie",
    "singleplayer",
    "multiplayer",
    "co-op",
    "online co-op",
    "local co-op",
    "pvp",
    "mmo",
    "steam achievements",
    "steam cloud",
    "full controller support",
];

pub fn is_generic_tag(tag: &str) -> bool {
    let t = tag.trim().to_lowercase();
    GENERIC_TAGS.iter().any(|g| *g == t)
}

fn en_genre(zh: &str) -> Option<&'static str> {
    Some(match zh {
        "动作" => "Action",
        "冒险" => "Adventure",
        "休闲" => "Casual",
        "独立" => "Indie",
        "大型多人在线" => "MMO",
        "竞速" => "Racing",
        "角色扮演" => "RPG",
        "模拟" => "Simulation",
        "体育" => "Sports",
        "策略" => "Strategy",
        "抢先体验" => "Early Access",
        "免费开玩" => "Free to Play",
        "动作角色扮演" => "Action RPG",
        "动作冒险" => "Action Adventure",
        "动画制作与建模" => "Animation",
        "设计与插画" => "Design",
        "教育" => "Education",
        "游戏开发" => "Game Development",
        "音频制作" => "Audio Production",
        "软件培训" => "Software",
        "实用工具" => "Utilities",
        "视频制作" => "Video Production",
        _ => return None,
    })
}

fn has_cjk(s: &str) -> bool {
    cjk_re().is_match(s)
}
fn has_latin(s: &str) -> bool {
    latin_re().is_match(s)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeriesPrefix {
    /// "plain" | "bracket"
    pub kind: String,
    pub num: i64,
    pub width: usize,
    pub padded: bool,
    #[serde(default)]
    pub sep: String,
    #[serde(default)]
    pub open: String,
    #[serde(default)]
    pub close: String,
    #[serde(default)]
    pub space: String,
    pub rest: String,
}

pub fn parse_series_prefix(name: &str) -> Option<SeriesPrefix> {
    let raw = name.trim();
    if let Some(c) = series_plain_re().captures(raw) {
        let digits = c.get(1).unwrap().as_str();
        return Some(SeriesPrefix {
            kind: "plain".into(),
            num: digits.parse().unwrap_or(0),
            width: digits.len(),
            padded: digits.len() > 1 && digits.starts_with('0'),
            sep: format!(
                "{}{}{}",
                c.get(2).map(|m| m.as_str()).unwrap_or(""),
                c.get(3).map(|m| m.as_str()).unwrap_or(""),
                c.get(4).map(|m| m.as_str()).unwrap_or("")
            ),
            open: String::new(),
            close: String::new(),
            space: String::new(),
            rest: c.get(5).map(|m| m.as_str()).unwrap_or("").trim().to_string(),
        });
    }
    if let Some(c) = series_bracket_re().captures(raw) {
        let digits = c.get(2).unwrap().as_str();
        return Some(SeriesPrefix {
            kind: "bracket".into(),
            num: digits.parse().unwrap_or(0),
            width: digits.len(),
            padded: digits.len() > 1 && digits.starts_with('0'),
            sep: String::new(),
            open: c.get(1).unwrap().as_str().to_string(),
            close: c.get(3).unwrap().as_str().to_string(),
            space: c.get(4).map(|m| m.as_str()).unwrap_or("").to_string(),
            rest: c.get(5).map(|m| m.as_str()).unwrap_or("").trim().to_string(),
        });
    }
    None
}

fn is_quote_or_space(c: char) -> bool {
    c.is_whitespace() || "\"'“”‘’「」『』".contains(c)
}

pub fn clean_group_core(name: &str) -> String {
    let trimmed = name.trim_matches(is_quote_or_space);
    let collapsed = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(40).collect()
}

pub fn strip_series_prefix(name: &str) -> String {
    match parse_series_prefix(name) {
        Some(sp) => sp.rest,
        None => clean_group_core(name),
    }
}

pub fn format_series_prefix(series: &SeriesStyle, num: i64) -> String {
    let num_str = if series.padded {
        format!("{:0width$}", num, width = std::cmp::max(series.width, 2))
    } else {
        num.to_string()
    };
    if series.kind == "bracket" {
        let space = if series.space.is_empty() { " " } else { series.space.as_str() };
        format!("{}{}{}{}", series.open, num_str, series.close, space)
    } else {
        format!("{}{}", num_str, series.sep)
    }
}

fn trim_connectors(s: &str) -> &str {
    let is_conn = |c: char| c.is_whitespace() || "|｜:：.．、-–—".contains(c);
    s.trim_matches(is_conn)
}

pub fn normalize_group_key(name: &str) -> String {
    let core = strip_series_prefix(name);
    let t = trim_connectors(core.trim());
    let collapsed = t.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.trim().to_lowercase()
}

/// 把模型给的分组名对应到现有分组：精确匹配 → 忽略编号前缀/大小写/空白做核心词匹配。
pub fn resolve_existing_group_name(name: &str, existing_names: &[String]) -> String {
    let raw = name.trim();
    if raw.is_empty() {
        return String::new();
    }
    let mut list: Vec<String> = Vec::new();
    for n in existing_names {
        let t = n.trim().to_string();
        if !t.is_empty() && !list.contains(&t) {
            list.push(t);
        }
    }
    if list.is_empty() {
        return String::new();
    }
    if list.iter().any(|n| n == raw) {
        return raw.to_string();
    }
    let key = normalize_group_key(raw);
    if key.is_empty() {
        return String::new();
    }
    let mut hits: Vec<String> = list.into_iter().filter(|n| normalize_group_key(n) == key).collect();
    if hits.is_empty() {
        return String::new();
    }
    if hits.len() == 1 {
        return hits.remove(0);
    }
    hits.sort_by(|a, b| {
        let pa = parse_series_prefix(a).is_some() as i32;
        let pb = parse_series_prefix(b).is_some() as i32;
        pa.cmp(&pb)
            .then(a.len().cmp(&b.len()))
            .then(a.cmp(b))
    });
    hits.remove(0)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SeriesStyle {
    pub count: usize,
    pub total: usize,
    pub kind: String,
    pub sep: String,
    pub open: String,
    pub close: String,
    pub space: String,
    pub padded: bool,
    pub width: usize,
    pub max: i64,
    pub next: i64,
}

fn detect_series_style(names: &[String]) -> Option<SeriesStyle> {
    let list: Vec<&String> = names.iter().filter(|n| !n.trim().is_empty()).collect();
    if list.is_empty() {
        return None;
    }
    let mut hits: Vec<SeriesPrefix> = Vec::new();
    for n in &list {
        if let Some(sp) = parse_series_prefix(n) {
            hits.push(sp);
        }
    }
    if hits.is_empty() || (hits.len() as f64) / (list.len() as f64) < 0.6 {
        return None;
    }
    let mut by_shape: Vec<(String, Vec<SeriesPrefix>)> = Vec::new();
    for h in &hits {
        let key = if h.kind == "bracket" {
            format!("b:{}{}", h.open, h.close)
        } else {
            format!("p:{}", h.sep)
        };
        if let Some(entry) = by_shape.iter_mut().find(|(k, _)| *k == key) {
            entry.1.push(h.clone());
        } else {
            by_shape.push((key, vec![h.clone()]));
        }
    }
    // 稳定取数量最多的一组（并列取先出现的）
    let mut used: &Vec<SeriesPrefix> = &by_shape[0].1;
    for (_, items) in by_shape.iter() {
        if items.len() > used.len() {
            used = items;
        }
    }
    let sample = &used[0];
    let padded_list: Vec<&SeriesPrefix> = used.iter().filter(|h| h.padded).collect();
    let padded = (padded_list.len() as f64) >= (used.len() as f64) / 2.0;
    let width = if padded {
        padded_list.iter().map(|h| h.width).max().unwrap_or(0)
    } else {
        0
    };
    let max = used.iter().map(|h| h.num).max().unwrap_or(0);
    Some(SeriesStyle {
        count: hits.len(),
        total: list.len(),
        kind: sample.kind.clone(),
        sep: if sample.kind == "plain" { sample.sep.clone() } else { String::new() },
        open: if sample.kind == "bracket" { sample.open.clone() } else { String::new() },
        close: if sample.kind == "bracket" { sample.close.clone() } else { String::new() },
        space: if sample.kind == "bracket" { sample.space.clone() } else { String::new() },
        padded,
        width,
        max,
        next: max + 1,
    })
}

fn series_shape_text(series: &SeriesStyle) -> String {
    let num = if series.padded { "NN" } else { "N" };
    if series.kind == "bracket" {
        let space = if series.space.is_empty() { " " } else { series.space.as_str() };
        format!("{}{}{}{}主题", series.open, num, series.close, space)
    } else {
        format!("{}{}主题", num, series.sep)
    }
}

fn latin_words(name: &str) -> Vec<&str> {
    latin_word_re().find_iter(name).map(|m| m.as_str()).collect()
}

fn case_of_name(name: &str) -> Option<&'static str> {
    let words = latin_words(name);
    if words.is_empty() {
        return None;
    }
    let long: Vec<&str> = words
        .iter()
        .copied()
        .filter(|w| w.replace(['\'', '’'], "").chars().count() >= 2)
        .collect();
    let pool: Vec<&str> = if long.is_empty() { words } else { long };
    let is_upper = |w: &str| w == w.to_uppercase();
    let is_lower = |w: &str| w == w.to_lowercase();
    let is_title = |w: &str| {
        let mut chars = w.chars();
        match chars.next() {
            Some(c) if c.is_ascii_uppercase() => {
                let rest: String = chars.collect();
                rest == rest.to_lowercase()
            }
            _ => false,
        }
    };
    if pool.iter().all(|w| is_upper(w)) {
        return Some("upper");
    }
    if pool.iter().all(|w| is_title(w)) {
        return Some("title");
    }
    if pool.iter().all(|w| is_lower(w)) {
        return Some("lower");
    }
    Some("mixed")
}

pub fn title_en(s: &str) -> String {
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .split(' ')
        .enumerate()
        .map(|(i, w)| {
            if long_word_re().is_match(w) {
                return w.to_string();
            }
            let low = w.to_lowercase();
            if i > 0 && SMALL_WORDS.contains(&low.as_str()) {
                return low;
            }
            low.split('-')
                .map(|p| {
                    let mut chars = p.chars();
                    match chars.next() {
                        Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NamingStyle {
    pub names: Vec<String>,
    pub total: usize,
    pub language: String,
    pub pure_en: usize,
    pub pure_zh: usize,
    pub mixed: usize,
    pub casing: String,
    pub case_count: HashMap<String, usize>,
    pub word_min: usize,
    pub word_max: usize,
    pub word_median: usize,
    pub connectors: HashMap<String, usize>,
    pub tilde_prefix: usize,
    pub digit_prefix: usize,
    pub series_upper: usize,
    pub series: Option<SeriesStyle>,
}

pub fn analyze_naming_style(names: &[String]) -> NamingStyle {
    let list: Vec<String> = names.iter().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect();
    let total = list.len();
    let mut pure_en = 0usize;
    let mut pure_zh = 0usize;
    let mut mixed = 0usize;
    let mut tilde_prefix = 0usize;
    let mut digit_prefix = 0usize;
    let mut series_upper = 0usize;
    let mut case_count: HashMap<String, usize> = HashMap::new();
    for k in ["title", "upper", "lower", "mixed"] {
        case_count.insert(k.to_string(), 0);
    }
    let mut word_counts: Vec<usize> = Vec::new();
    let mut connectors: HashMap<String, usize> = HashMap::new();
    for k in ["&", "/", "+", "-"] {
        connectors.insert(k.to_string(), 0);
    }

    for name in &list {
        let cjk = has_cjk(name);
        let latin = has_latin(name);
        if cjk && !latin {
            pure_zh += 1;
        } else if latin && !cjk {
            pure_en += 1;
        } else if cjk && latin {
            mixed += 1;
        }
        if tilde_re().is_match(name) {
            tilde_prefix += 1;
        }
        if digit_prefix_re().is_match(name) {
            digit_prefix += 1;
        }
        if name.contains('&') {
            *connectors.get_mut("&").unwrap() += 1;
        }
        if name.contains('/') {
            *connectors.get_mut("/").unwrap() += 1;
        }
        if name.contains('+') {
            *connectors.get_mut("+").unwrap() += 1;
        }
        if latin_hyphen_re().is_match(name) {
            *connectors.get_mut("-").unwrap() += 1;
        }
        if latin && !cjk {
            if let Some(c) = case_of_name(name) {
                *case_count.get_mut(c).unwrap() += 1;
                let w = latin_words(name).len();
                if w > 0 {
                    word_counts.push(w);
                }
                if c == "upper" && w >= 2 {
                    series_upper += 1;
                }
            }
        }
    }

    let mut language = "unknown".to_string();
    if total > 0 {
        let pz = pure_zh as f64 / total as f64;
        let pe = pure_en as f64 / total as f64;
        language = if pz >= 0.8 {
            "zh".into()
        } else if pe >= 0.8 {
            "en".into()
        } else {
            "mixed".into()
        };
    }

    let mut casing = "mixed".to_string();
    if pure_en > 0 {
        let mut best = "title";
        let mut best_n = case_count["title"];
        for cand in ["upper", "lower"] {
            if case_count[cand] > best_n {
                best = cand;
                best_n = case_count[cand];
            }
        }
        if best_n as f64 / pure_en as f64 >= 0.6 {
            casing = best.to_string();
        }
    }

    word_counts.sort_unstable();
    let word_min = word_counts.first().copied().unwrap_or(0);
    let word_max = word_counts.last().copied().unwrap_or(0);
    let word_median = if word_counts.is_empty() {
        0
    } else {
        word_counts[(word_counts.len() - 1) / 2]
    };
    let series = detect_series_style(&list);

    NamingStyle {
        names: list,
        total,
        language,
        pure_en,
        pure_zh,
        mixed,
        casing,
        case_count,
        word_min,
        word_max,
        word_median,
        connectors,
        tilde_prefix,
        digit_prefix,
        series_upper,
        series,
    }
}

fn pick_examples<'a>(list: &'a [String], pred: impl Fn(&str) -> bool, max: usize) -> Vec<&'a str> {
    let mut out = Vec::new();
    for n in list {
        if out.len() >= max {
            break;
        }
        if pred(n) {
            out.push(n.as_str());
        }
    }
    out
}

fn plain_name(n: &str) -> bool {
    !not_latin_or_digit_start_re().is_match(n) && !n.contains('/') && case_of_name(n) != Some("upper")
}

/// 生成给大模型的【现有分组命名规律】段落。
pub fn describe_naming_convention(names: &[String]) -> String {
    let st = analyze_naming_style(names);
    let list = &st.names;
    if st.total == 0 {
        return [
            "【现有分组命名规律】（当前还没有现有分组可参照）",
            "- 新分组名请用简短的主题词：中文 2–6 个字，或英文 1–2 个词；同一批提出的新组保持同一种语言与大小写风格。",
            "- 直接写玩法/题材/模式（如 Roguelite、Puzzle Gems），不要「新分组 1」「组 A」「其他」这类占位名。",
        ]
        .join("\n");
    }

    let mut lines: Vec<String> = vec![format!(
        "【现有分组命名规律】（从现有 {} 个分组名归纳，新建分组时必须沿用，保证新组名放进现有列表里整齐一致）",
        st.total
    )];

    let all_en = st.pure_en == st.total;
    let all_zh = st.pure_zh == st.total;

    // 1) 语言 + 长度
    if st.language == "en" {
        let len_text = if st.word_min == st.word_max {
            format!("约 {} 个英文单词", st.word_median)
        } else {
            format!("{}–{} 个英文单词（多为 {} 个）", st.word_min, st.word_max, st.word_median)
        };
        let samples = pick_examples(
            list,
            |n| {
                plain_name(n)
                    && case_of_name(n) == Some("title")
                    && latin_words(n).len() >= 2
                    && latin_words(n).len() <= 3
            },
            2,
        );
        let sample_text = if samples.is_empty() {
            String::new()
        } else {
            format!("，例如 {}", samples.join("、"))
        };
        lines.push(format!(
            "- 语言与长度：{}；长度为 {}{}。新分组名必须同样用英文的主题词或短语，不得出现中文、中英混写、拼音或用整句命名。",
            if all_en { "全部为英文，没有任何中文" } else { "绝大多数为英文" },
            len_text,
            sample_text
        ));
    } else if st.language == "zh" {
        let samples: Vec<&str> = list.iter().filter(|n| !has_latin(n)).take(3).map(|s| s.as_str()).collect();
        lines.push(format!(
            "- 语言与长度：{}（如 {}）。新分组名必须用中文的简短主题词（2–6 个字），不得夹带英文单词或中英混写。",
            if all_zh { "全部为中文" } else { "绝大多数为中文" },
            samples.join("、")
        ));
    } else {
        lines.push(format!(
            "- 语言：现有分组中英混用（纯英文 {} 个、纯中文 {} 个）；新组名沿用数量更多的那种语言，同一个名字内部不要中英混写。",
            st.pure_en, st.pure_zh
        ));
    }

    // 2) 大小写
    if st.pure_en > 0 && (st.language == "en" || st.language == "mixed") {
        let title_ex = pick_examples(list, |n| plain_name(n) && case_of_name(n) == Some("title"), 2);
        let upper_ex = pick_examples(list, |n| case_of_name(n) == Some("upper"), 1);
        match st.casing.as_str() {
            "title" => {
                let mut s = format!(
                    "- 大小写：英文名以每个单词首字母大写（Title Case）为主{}",
                    if title_ex.is_empty() {
                        String::new()
                    } else {
                        format!("（如 {}）", title_ex.join("、"))
                    }
                );
                if !upper_ex.is_empty() && st.series_upper > 0 {
                    s.push_str(&format!("；全大写留给系列名（如 {}），普通主题组不要全大写", upper_ex[0]));
                }
                lines.push(format!("{}。", s));
            }
            "upper" => {
                lines.push(format!(
                    "- 大小写：英文名以全大写为主{}。",
                    if upper_ex.is_empty() {
                        String::new()
                    } else {
                        format!("（如 {}）", upper_ex.join("、"))
                    }
                ));
            }
            "lower" => lines.push("- 大小写：英文名以小写为主，新组名也保持小写。".into()),
            _ => lines.push("- 大小写：现有英文名大小写风格不一，新组名请用首字母大写（如 Puzzle Gems）。".into()),
        }
    }

    // 2.5) 编号前缀
    if let Some(s) = &st.series {
        let ser_ex = pick_examples(list, |n| parse_series_prefix(n).is_some(), 3);
        let shape = series_shape_text(s);
        let ser_text = if ser_ex.is_empty() {
            shape.clone()
        } else {
            ser_ex.join("、")
        };
        let last_ex = ser_ex.last().copied().unwrap_or(shape.as_str());
        lines.push(format!(
            "- 编号前缀：现有分组名统一在主题词前加编号（如 {}），编号只是列表顺序标记，不是主题的一部分：引用现有分组时 group 必须原样写带编号的完整组名（如 {}），不得省略或改写编号；去掉编号后主题相同的就是同一个现有分组，不要当作新分组；确实需要新建分组时，group 只写符合上述语言、大小写和连接符规律的主题词，不要自己编造编号或把编号当作主题的一部分，编号由程序按现有格式（如 {}）自动补上。",
            ser_text, last_ex, shape
        ));
    }

    // 3) 连接符
    if st.language == "en" || st.language == "mixed" {
        let mut parts: Vec<String> = Vec::new();
        let amp_ex = pick_examples(list, |n| n.contains('&') && !n.contains('/'), 2);
        if st.connectors["&"] > 0 {
            parts.push(format!(
                "用 \"&\" 连接两个主题{}",
                if amp_ex.is_empty() {
                    String::new()
                } else {
                    format!("（如 {}）", amp_ex.join("、"))
                }
            ));
        }
        let slash_ex = pick_examples(list, |n| n.contains('/'), 1);
        if st.connectors["/"] > 0 {
            parts.push(format!(
                "用 \" / \" 连接两个主题{}",
                if slash_ex.is_empty() {
                    String::new()
                } else {
                    format!("（如 {}）", slash_ex[0])
                }
            ));
        }
        if st.connectors["+"] > 0 {
            parts.push("用 \" + \" 连接两个主题".into());
        }
        if !parts.is_empty() {
            lines.push(format!(
                "- 组合方式：需要合并两个主题时，{}；不要用逗号、长破折号或「A of B」长句。",
                parts.join("；或")
            ));
        }
    }

    // 4) 特殊记号
    let mut marker_parts: Vec<String> = Vec::new();
    let tilde_ex = pick_examples(list, |n| tilde_re().is_match(n), 1);
    if st.tilde_prefix > 0 {
        marker_parts.push(format!(
            "\"~\" 前缀只用于待清理的杂项堆（如 {}），新主题分组不要用",
            tilde_ex.first().copied().unwrap_or("")
        ));
    }
    let digit_ex = pick_examples(list, |n| digit_prefix_re().is_match(n), 1);
    if st.digit_prefix > 0 {
        marker_parts.push(format!(
            "数字 + \"-\" 前缀只用于人数等属性限定（如 {}）",
            digit_ex.first().copied().unwrap_or("")
        ));
    }
    if !marker_parts.is_empty() {
        lines.push(format!("- 特殊记号：{}。", marker_parts.join("；")));
    }

    // 5) 命名内容与禁忌
    let content_ex = pick_examples(
        list,
        |n| plain_name(n) && !combined_re().is_match(n) && n.chars().count() <= 20,
        2,
    );
    lines.push(format!(
        "- 命名内容：直接写玩法/题材/模式的主题词{}，不要用「新分组 / 其他 / 未分类 / Group 1」这类占位名，不带引号、括号备注或 emoji；不要与现有分组重名，也不要为同一主题另起近义名。",
        if content_ex.is_empty() {
            String::new()
        } else {
            format!("（如 {}）", content_ex.join("、"))
        }
    ));

    lines.join("\n")
}

/// 判断一个新分组名是否违反现有命名规律；符合返回 None。
pub fn naming_issue(name: &str, style: &NamingStyle) -> Option<String> {
    let n = name.trim();
    if n.is_empty() || style.total == 0 {
        return None;
    }
    let core = strip_series_prefix(n);
    if core.is_empty() {
        return Some(format!("新分组名「{}」只有编号，缺少主题词", n));
    }
    let cjk = has_cjk(&core);
    let latin = has_latin(&core);
    if style.language == "en" {
        if cjk {
            return Some(format!("现有分组名均为英文，新分组名「{}」不应使用中文", n));
        }
    } else if style.language == "zh" {
        if cjk && latin {
            return Some(format!("现有分组名均为中文，新分组名「{}」不应中英混写", n));
        }
        if latin && !cjk {
            return Some(format!("现有分组名均为中文，新分组名「{}」不应使用英文", n));
        }
    }
    let bare = trailing_digits_re().replace(&core, "").trim().to_string();
    if placeholder_re().is_match(&core) || placeholder_re().is_match(&bare) {
        return Some(format!("新分组名「{}」是占位名，不能概括玩法或题材", n));
    }
    if style.language == "en" && latin && !cjk && style.casing == "title" {
        let c = case_of_name(&core);
        if c == Some("lower") {
            return Some(format!("现有分组名采用首字母大写（Title Case），新分组名「{}」请改成首字母大写", n));
        }
        if c == Some("upper") && latin_words(&core).len() >= 2 {
            return Some(format!(
                "现有分组名以首字母大写为主，全大写只留给系列名，新分组名「{}」请改成首字母大写",
                n
            ));
        }
    }
    None
}

/// 规则引擎按命名规律起新组名。
pub fn pick_new_group_name(
    genres: &[String],
    tags: &[String],
    existing_names: &[String],
    style: &NamingStyle,
) -> String {
    let names: Vec<String> = existing_names.iter().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect();
    let taken: Vec<String> = names.iter().map(|n| normalize_group_key(n)).collect();
    let is_taken = |n: &str| n.is_empty() || taken.iter().any(|k| *k == normalize_group_key(n));
    let genre_list: Vec<&str> = genres.iter().map(|g| g.trim()).filter(|g| !g.is_empty()).collect();
    let distinct_tags: Vec<&str> = tags
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .filter(|t| !is_generic_tag(t) && !has_cjk(t) && has_latin(t))
        .collect();

    let use_zh = style.language == "zh" || (style.language == "mixed" && style.pure_zh > style.pure_en);

    let with_series = |name: &str| -> String {
        match &style.series {
            Some(s) if !name.is_empty() => {
                let core = strip_series_prefix(name);
                let prefix = format_series_prefix(s, s.next);
                let cand = format!("{}{}", prefix, core);
                if is_taken(&cand) {
                    name.to_string()
                } else {
                    cand
                }
            }
            _ => name.to_string(),
        }
    };

    if use_zh || style.language == "unknown" {
        let base = if let Some(g) = genre_list.first() {
            format!("{}类", g)
        } else if let Some(t) = distinct_tags.first() {
            format!("{}类", t)
        } else {
            return String::new();
        };
        return with_series(&if is_taken(&base) { format!("{}（新）", base) } else { base });
    }

    // 英文（或混合但英文为主）
    let mut singles: Vec<String> = Vec::new();
    for t in &distinct_tags {
        singles.push(title_en(t));
    }
    for g in &genre_list {
        if let Some(e) = en_genre(g) {
            singles.push(e.to_string());
        }
    }
    let mut uniq: Vec<String> = Vec::new();
    for s in singles {
        if !s.is_empty() && !has_cjk(&s) && !uniq.contains(&s) {
            uniq.push(s);
        }
    }
    if uniq.is_empty() {
        return String::new();
    }
    if let Some(first) = uniq.iter().find(|s| !is_taken(s)) {
        return with_series(first);
    }
    let glue = if style.connectors["&"] > 0 {
        " & "
    } else if style.connectors["/"] > 0 {
        " / "
    } else if style.connectors["+"] > 0 {
        " + "
    } else {
        " "
    };
    for i in 0..uniq.len() {
        for j in (i + 1)..uniq.len() {
            let combo = format!("{}{}{}", uniq[i], glue, uniq[j]);
            if !is_taken(&combo) {
                return with_series(&combo);
            }
        }
    }
    for k in 2..10 {
        let cand = format!("{} {}", uniq[0], k);
        if !is_taken(&cand) {
            return with_series(&cand);
        }
    }
    with_series(&uniq[0])
}

/// 分组名分配器：把模型 / 规则给出的原始组名规范化到当前现有分组体系。
pub struct GroupNameAllocator {
    pub style: NamingStyle,
    pub existing_names: Vec<String>,
    allocated: HashMap<String, String>,
    serial: i64,
}

impl GroupNameAllocator {
    pub fn new(existing_names: &[String], restart_number: bool) -> Self {
        let mut real: Vec<String> = Vec::new();
        for n in existing_names {
            let t = n.trim().to_string();
            if !t.is_empty() && !real.contains(&t) {
                real.push(t);
            }
        }
        let style = analyze_naming_style(&real);
        let serial = match &style.series {
            Some(s) => {
                if restart_number {
                    1
                } else {
                    s.next
                }
            }
            None => 1,
        };
        Self {
            style,
            existing_names: real,
            allocated: HashMap::new(),
            serial,
        }
    }

    fn format_new(&mut self, core: &str) -> String {
        let mut body = core.to_string();
        let lang = self.style.language.as_str();
        if lang == "en" || (lang == "mixed" && self.style.pure_en >= self.style.pure_zh) {
            let c = case_of_name(&body);
            if self.style.casing == "title"
                && (c == Some("lower") || (c == Some("upper") && latin_words(&body).len() >= 2))
            {
                body = title_en(&body);
            } else if self.style.casing == "lower" {
                body = body.to_lowercase();
            }
        }
        match &self.style.series {
            Some(s) => {
                let num = self.serial;
                self.serial += 1;
                format!("{}{}", format_series_prefix(s, num), body)
            }
            None => body,
        }
    }

    /// 返回 (规范组名, 是否新分组)；空名原样返回。
    pub fn normalize(&mut self, raw: &str) -> (String, bool) {
        let raw_str = raw.trim();
        if raw_str.is_empty() {
            return (String::new(), false);
        }
        let canon = resolve_existing_group_name(raw_str, &self.existing_names);
        if !canon.is_empty() {
            return (canon, false);
        }
        let core = clean_group_core(&strip_series_prefix(raw_str));
        if core.is_empty() {
            return (String::new(), false);
        }
        let canon_core = resolve_existing_group_name(&core, &self.existing_names);
        if !canon_core.is_empty() {
            return (canon_core, false);
        }
        let key = normalize_group_key(&core);
        if let Some(v) = self.allocated.get(&key) {
            return (v.clone(), true);
        }
        let formatted = self.format_new(&core);
        self.allocated.insert(key, formatted.clone());
        (formatted, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn series_prefix_round_trip() {
        let sp = parse_series_prefix("08 | Co-op Party").unwrap();
        assert_eq!(sp.kind, "plain");
        assert_eq!(sp.num, 8);
        assert!(sp.padded);
        assert_eq!(sp.sep, " | ");
        assert_eq!(sp.rest, "Co-op Party");
        let sp = parse_series_prefix("[03] 解谜").unwrap();
        assert_eq!(sp.kind, "bracket");
        assert_eq!(sp.open, "[");
        assert_eq!(sp.close, "]");
        assert_eq!(sp.rest, "解谜");
        assert!(parse_series_prefix("Roguelike").is_none());
    }

    #[test]
    fn resolve_ignores_series_prefix_and_case() {
        let names = vec!["09 | Strategy & Sim".to_string(), "02 | Action".to_string()];
        assert_eq!(resolve_existing_group_name("Strategy & Sim", &names), "09 | Strategy & Sim");
        assert_eq!(resolve_existing_group_name("strategy & sim", &names), "09 | Strategy & Sim");
        assert_eq!(resolve_existing_group_name("Horror", &names), "");
    }

    #[test]
    fn allocator_formats_new_group_by_style() {
        let names = vec!["01 | Action".to_string(), "02 | Strategy".to_string()];
        let mut alloc = GroupNameAllocator::new(&names, false);
        assert_eq!(alloc.normalize("action"), ("01 | Action".to_string(), false));
        assert_eq!(alloc.normalize("puzzle gems"), ("03 | Puzzle Gems".to_string(), true));
        assert_eq!(alloc.normalize("Puzzle Gems"), ("03 | Puzzle Gems".to_string(), true));
        assert_eq!(alloc.normalize("horror"), ("04 | Horror".to_string(), true));
    }

    #[test]
    fn naming_issue_reports_language_and_placeholder() {
        let names = vec!["Action".to_string(), "Strategy".to_string()];
        let st = analyze_naming_style(&names);
        assert_eq!(st.language, "en");
        assert!(naming_issue("动作", &st).unwrap().contains("不应使用中文"));
        assert!(naming_issue("New Group", &st).unwrap().contains("占位名"));
        assert!(naming_issue("Puzzle", &st).is_none());
    }
}

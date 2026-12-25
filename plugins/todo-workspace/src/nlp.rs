//! Deterministic bilingual (Chinese + English) natural-language task parser.
//! Parses dates, times, priorities, #projects, @tags, recurrence, ~estimates, and * star
//! with zero network or AI dependencies.

use crate::date;
use crate::model::Priority;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedQuickAdd {
    pub title: String,
    pub scheduled_date: Option<String>,
    pub due_time: Option<String>,
    pub priority: Option<Priority>,
    pub starred: bool,
    pub list_name: Option<String>,
    pub tags: Vec<String>,
    pub recurrence: Option<String>,
    pub estimate_minutes: Option<u32>,
}

impl ParsedQuickAdd {
    /// Short human-readable summary chips for instant UI feedback.
    pub fn preview_chips(&self, today_days: i64) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(d) = &self.scheduled_date {
            let (label, _) = date::relative_date_label(d, self.due_time.as_deref(), today_days, false);
            out.push(label);
        } else if let Some(t) = &self.due_time {
            out.push(t.clone());
        }
        if let Some(p) = self.priority {
            out.push(p.label().to_string());
        }
        if let Some(l) = &self.list_name {
            out.push(format!("#{l}"));
        }
        for tag in &self.tags {
            out.push(format!("@{tag}"));
        }
        if let Some(rec) = &self.recurrence {
            out.push(format!("↻ {}", date::recurrence_label(rec)));
        }
        if let Some(m) = self.estimate_minutes {
            out.push(format!("{m}m"));
        }
        if self.starred {
            out.push("★ 重要".into());
        }
        out
    }
}

pub fn parse_quick_add(raw: &str, today_days: i64) -> ParsedQuickAdd {
    let mut res = ParsedQuickAdd::default();
    let mut kept_tokens: Vec<String> = Vec::new();
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    let mut i = 0;

    while i < tokens.len() {
        let token = tokens[i];
        // Handle two-token English phrases like "next mon" before single-token weekday matching
        if res.scheduled_date.is_none()
            && token.eq_ignore_ascii_case("next")
            && i + 1 < tokens.len()
        {
            if let Some(wd) = parse_en_weekday(tokens[i + 1]) {
                res.scheduled_date = Some(date::format_date(date::upcoming_weekday(today_days, wd, true)));
                i += 2;
                continue;
            }
        }
        i += 1;

        if token == "*" || token == "⭐" || token == "★" {
            res.starred = true;
            continue;
        }
        if let Some(p) = parse_priority_token(token) {
            res.priority = Some(p);
            continue;
        }
        // Skip URLs so #anchors or @handles inside links stay intact inside title
        if token.contains("://") || (token.contains('@') && token.contains('.') && !token.starts_with('@')) {
            kept_tokens.push(token.to_string());
            continue;
        }
        if let Some(name) = token.strip_prefix('#').filter(|s| !s.is_empty() && !s.starts_with('#')) {
            if res.list_name.is_none() {
                res.list_name = Some(trim_trailing_punct(name).to_string());
            } else {
                res.tags.push(trim_trailing_punct(name).to_string());
            }
            continue;
        }
        if let Some(tag) = token.strip_prefix('@').filter(|s| !s.is_empty() && !s.starts_with('@')) {
            let clean = trim_trailing_punct(tag);
            if !clean.is_empty() && !res.tags.iter().any(|t| t == clean) {
                res.tags.push(clean.to_string());
            }
            continue;
        }
        if let Some(rec) = parse_recurrence_token(token) {
            res.recurrence = Some(rec.to_string());
            continue;
        }
        if let Some(mins) = parse_estimate_token(token) {
            res.estimate_minutes = Some(mins);
            continue;
        }
        if res.due_time.is_none() {
            if let Some(t) = parse_time_token(token) {
                res.due_time = Some(t);
                continue;
            }
        }
        if res.scheduled_date.is_none() {
            if let Some(days) = parse_date_token(token, today_days) {
                res.scheduled_date = Some(date::format_date(days));
                continue;
            }
        }
        // Handle fused Chinese phrases like "今天下午3点" or "明天14:30"
        if let Some((d_opt, t_opt, leftover)) = split_inline_cn_datetime(token, today_days) {
            let mut matched = false;
            if res.scheduled_date.is_none() {
                if let Some(d) = d_opt {
                    res.scheduled_date = Some(date::format_date(d));
                    matched = true;
                }
            }
            if res.due_time.is_none() {
                if let Some(t) = t_opt {
                    res.due_time = Some(t);
                    matched = true;
                }
            }
            if matched {
                if !leftover.is_empty() {
                    kept_tokens.push(leftover);
                }
                continue;
            }
        }

        kept_tokens.push(token.to_string());
    }

    let joined = kept_tokens.join(" ").trim().to_string();

    // Never leave an empty title if user only typed tokens
    res.title = if joined.is_empty() {
        raw.trim().to_string()
    } else {
        joined
    };
    res
}

fn parse_en_weekday(token: &str) -> Option<u32> {
    match token.trim().to_ascii_lowercase().as_str() {
        "mon" | "monday" => Some(1),
        "tue" | "tuesday" => Some(2),
        "wed" | "wednesday" => Some(3),
        "thu" | "thursday" => Some(4),
        "fri" | "friday" => Some(5),
        "sat" | "saturday" => Some(6),
        "sun" | "sunday" => Some(7),
        _ => None,
    }
}

fn trim_trailing_punct(s: &str) -> &str {
    s.trim_end_matches(|c: char| matches!(c, ',' | '，' | ';' | '；' | '.' | '。'))
}

fn parse_priority_token(token: &str) -> Option<Priority> {
    match token.trim().to_ascii_lowercase().as_str() {
        "!1" | "p1" | "!!高" | "高优先级" => Some(Priority::P1),
        "!2" | "p2" | "中优先级" => Some(Priority::P2),
        "!3" | "p3" | "低优先级" => Some(Priority::P3),
        "!4" | "p4" => Some(Priority::P4),
        _ => None,
    }
}

fn parse_recurrence_token(token: &str) -> Option<&'static str> {
    match token.trim().to_ascii_lowercase().as_str() {
        "每天" | "每日" | "daily" => Some("daily"),
        "工作日" | "每个工作日" | "weekdays" | "weekday" => Some("weekdays"),
        "每周" | "每星期" | "weekly" => Some("weekly"),
        "每周一" | "每星期一" => Some("weekly:1"),
        "每周二" | "每星期二" => Some("weekly:2"),
        "每周三" | "每星期三" => Some("weekly:3"),
        "每周四" | "每星期四" => Some("weekly:4"),
        "每周五" | "每星期五" => Some("weekly:5"),
        "每周六" | "每星期六" => Some("weekly:6"),
        "每周日" | "每周天" | "每星期日" | "每星期天" => Some("weekly:7"),
        "每月" | "每个月" | "monthly" => Some("monthly"),
        _ => None,
    }
}

fn parse_estimate_token(token: &str) -> Option<u32> {
    let t = token.trim().to_ascii_lowercase();
    let stripped = t.strip_prefix('~');
    let body = stripped.unwrap_or(&t);
    if let Some(m) = body.strip_suffix("分钟") {
        let val: u32 = m.parse().ok()?;
        return (1..=480).contains(&val).then_some(val);
    }
    if let Some(h) = body.strip_suffix("小时") {
        let val: f64 = h.parse().ok()?;
        let mins = (val * 60.0).round() as u32;
        return (1..=480).contains(&mins).then_some(mins);
    }
    // Require `~` prefix for short `30m`/`1h` unless >= 2 chars like `min`
    if let Some(m) = body.strip_suffix("min") {
        let val: u32 = m.parse().ok()?;
        return (1..=480).contains(&val).then_some(val);
    }
    if stripped.is_some() {
        if let Some(m) = body.strip_suffix('m') {
            let val: u32 = m.parse().ok()?;
            return (1..=480).contains(&val).then_some(val);
        }
        if let Some(h) = body.strip_suffix('h') {
            let val: f64 = h.parse().ok()?;
            let mins = (val * 60.0).round() as u32;
            return (1..=480).contains(&mins).then_some(mins);
        }
    }
    None
}

fn parse_time_token(token: &str) -> Option<String> {
    let t = token.trim();
    if let Some(hhmm) = date::parse_time(t) {
        return Some(hhmm);
    }
    // Chinese phrases: 上午9点, 下午3点半, 晚上8点15
    for &(prefix, pm) in &[
        ("凌晨", false),
        ("早上", false),
        ("上午", false),
        ("中午", true),
        ("下午", true),
        ("晚上", true),
        ("今晚", true),
    ] {
        if let Some(rest) = t.strip_prefix(prefix) {
            if let Some((h, m)) = parse_cn_hm(rest) {
                let adj = if pm && h < 12 {
                    h + 12
                } else if !pm && h == 12 {
                    0
                } else {
                    h
                };
                if adj <= 23 && m <= 59 {
                    return Some(format!("{adj:02}:{m:02}"));
                }
            }
        }
    }
    if let Some((h, m)) = parse_cn_hm(t) {
        if h <= 23 && m <= 59 {
            return Some(format!("{h:02}:{m:02}"));
        }
    }
    None
}

fn parse_cn_hm(s: &str) -> Option<(u32, u32)> {
    let (h_part, rest) = s.split_once('点')?;
    let h: u32 = h_part.parse().ok()?;
    let rest = rest.trim_end_matches('分');
    let m = if rest.is_empty() || rest == "整" {
        0
    } else if rest == "半" {
        30
    } else {
        rest.parse().ok()?
    };
    Some((h, m))
}

fn parse_date_token(token: &str, today_days: i64) -> Option<i64> {
    let lower = token.trim().to_ascii_lowercase();
    match lower.as_str() {
        "今天" | "今日" | "today" | "td" => return Some(today_days),
        "明天" | "明日" | "tomorrow" | "tmr" => return Some(today_days + 1),
        "后天" => return Some(today_days + 2),
        "大后天" => return Some(today_days + 3),
        "下周" | "nextweek" => return Some(date::upcoming_weekday(today_days, 1, true)),
        "mon" | "monday" => return Some(date::upcoming_weekday(today_days, 1, false)),
        "tue" | "tuesday" => return Some(date::upcoming_weekday(today_days, 2, false)),
        "wed" | "wednesday" => return Some(date::upcoming_weekday(today_days, 3, false)),
        "thu" | "thursday" => return Some(date::upcoming_weekday(today_days, 4, false)),
        "fri" | "friday" => return Some(date::upcoming_weekday(today_days, 5, false)),
        "sat" | "saturday" => return Some(date::upcoming_weekday(today_days, 6, false)),
        "sun" | "sunday" => return Some(date::upcoming_weekday(today_days, 7, false)),
        _ => {}
    }

    if let Some(d) = parse_cn_weekday(token, today_days) {
        return Some(d);
    }
    if let Some(d) = date::parse_date(token) {
        return Some(d);
    }
    // MM-DD or MM/DD (defaults to current year, rolls to next year if > 30 days in past)
    let sep = if token.contains('/') {
        '/'
    } else if token.contains('-') {
        '-'
    } else {
        ' '
    };
    if sep != ' ' {
        let mut it = token.split(sep);
        if let (Some(ms), Some(ds), None) = (it.next(), it.next(), it.next()) {
            if let (Ok(m), Ok(d)) = (ms.parse::<u32>(), ds.parse::<u32>()) {
                return resolve_month_day(m, d, today_days);
            }
        }
    }
    // Chinese M月D日 / M月D号
    if let Some((ms, rest)) = token.split_once('月') {
        let ds = rest.trim_end_matches(['日', '号']);
        if !ds.is_empty() {
            if let (Ok(m), Ok(d)) = (ms.parse::<u32>(), ds.parse::<u32>()) {
                return resolve_month_day(m, d, today_days);
            }
        }
    }
    None
}

fn resolve_month_day(m: u32, d: u32, today_days: i64) -> Option<i64> {
    if !(1..=12).contains(&m) || d < 1 {
        return None;
    }
    let (year, _, _) = date::civil_from_days(today_days);
    if d <= date::days_in_month(year, m) {
        let candidate = date::days_from_civil(year, m, d);
        if candidate >= today_days - 30 {
            return Some(candidate);
        }
    }
    let next_y = year + 1;
    if d <= date::days_in_month(next_y, m) {
        return Some(date::days_from_civil(next_y, m, d));
    }
    None
}

fn parse_cn_weekday(token: &str, today_days: i64) -> Option<i64> {
    let (force_next, rest) = if let Some(r) = token.strip_prefix("下下周") {
        return parse_wd_char(r).map(|wd| date::upcoming_weekday(today_days, wd, true) + 7);
    } else if let Some(r) = token
        .strip_prefix("下周")
        .or_else(|| token.strip_prefix("下星期"))
        .or_else(|| token.strip_prefix("下礼拜"))
    {
        (true, r)
    } else if let Some(r) = token
        .strip_prefix("本周")
        .or_else(|| token.strip_prefix("这周"))
        .or_else(|| token.strip_prefix("周"))
        .or_else(|| token.strip_prefix("星期"))
        .or_else(|| token.strip_prefix("礼拜"))
    {
        (false, r)
    } else {
        return None;
    };
    let wd = parse_wd_char(rest)?;
    Some(date::upcoming_weekday(today_days, wd, force_next))
}

fn parse_wd_char(s: &str) -> Option<u32> {
    match s {
        "一" | "1" => Some(1),
        "二" | "2" => Some(2),
        "三" | "3" => Some(3),
        "四" | "4" => Some(4),
        "五" | "5" => Some(5),
        "六" | "6" => Some(6),
        "日" | "天" | "7" => Some(7),
        _ => None,
    }
}

fn split_inline_cn_datetime(token: &str, today_days: i64) -> Option<(Option<i64>, Option<String>, String)> {
    for &(prefix, offset) in &[("今天", 0), ("明天", 1), ("后天", 2), ("今晚", 0)] {
        if let Some(rest) = token.strip_prefix(prefix) {
            if rest.is_empty() {
                continue;
            }
            let time_input = if prefix == "今晚" && !rest.starts_with("晚") {
                format!("今晚{rest}")
            } else {
                rest.to_string()
            };
            if let Some(t) = parse_time_token(&time_input) {
                return Some((Some(today_days + offset), Some(t), String::new()));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rich_chinese_quick_add() {
        let today = date::days_from_civil(2026, 12, 25); // Friday
        let p = parse_quick_add("明天 14:30 提交Q4季度报告 !1 #工作 @紧急 @汇报 ~45m 每周 *", today);
        assert_eq!(p.title, "提交Q4季度报告");
        assert_eq!(p.scheduled_date.as_deref(), Some("2026-12-26"));
        assert_eq!(p.due_time.as_deref(), Some("14:30"));
        assert_eq!(p.priority, Some(Priority::P1));
        assert_eq!(p.list_name.as_deref(), Some("工作"));
        assert_eq!(p.tags, vec!["紧急", "汇报"]);
        assert_eq!(p.estimate_minutes, Some(45));
        assert_eq!(p.recurrence.as_deref(), Some("weekly"));
        assert!(p.starred);
    }

    #[test]
    fn parses_english_and_preserves_urls_and_emails() {
        let today = date::days_from_civil(2026, 12, 25); // Friday
        let p = parse_quick_add(
            "Review https://example.com/#section with alice@corp.com next mon p2 #dev daily ~1.5h",
            today,
        );
        assert_eq!(p.title, "Review https://example.com/#section with alice@corp.com");
        assert_eq!(p.scheduled_date.as_deref(), Some("2026-12-28"));
        assert_eq!(p.priority, Some(Priority::P2));
        assert_eq!(p.list_name.as_deref(), Some("dev"));
        assert_eq!(p.recurrence.as_deref(), Some("daily"));
        assert_eq!(p.estimate_minutes, Some(90));
    }

    #[test]
    fn parses_fused_chinese_date_time_and_month_day() {
        let today = date::days_from_civil(2026, 12, 25);
        let p1 = parse_quick_add("明天下午3点半 牙科复查", today);
        assert_eq!(p1.title, "牙科复查");
        assert_eq!(p1.scheduled_date.as_deref(), Some("2026-12-26"));
        assert_eq!(p1.due_time.as_deref(), Some("15:30"));

        let p2 = parse_quick_add("1月5日 续费域名", today);
        assert_eq!(p2.title, "续费域名");
        assert_eq!(p2.scheduled_date.as_deref(), Some("2027-01-05"));
    }
}

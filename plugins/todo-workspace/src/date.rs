//! Pure-Rust timezone-aware Gregorian date/time utilities (no external crates).
//! Uses Howard Hinnant's civil calendar algorithms for exact leap-year handling.

use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(test)]
use std::cell::Cell;

#[cfg(test)]
thread_local! {
    static TEST_NOW_UNIX: Cell<Option<i64>> = const { Cell::new(None) };
}

#[cfg(test)]
pub fn set_test_now_unix(ts: Option<i64>) {
    TEST_NOW_UNIX.with(|c| c.set(ts));
}

/// Returns current Unix timestamp in seconds (UTC).
pub fn now_unix_secs() -> i64 {
    #[cfg(test)]
    if let Some(ts) = TEST_NOW_UNIX.with(|c| c.get()) {
        return ts;
    }
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Converts a UTC Unix timestamp and UTC offset (in hours) to local day number since 1970-01-01.
pub fn local_days_from_unix(unix_secs: i64, offset_hours: i32) -> i64 {
    let local = unix_secs + (offset_hours as i64) * 3600;
    local.div_euclid(86_400)
}

/// Converts `(year, month 1..=12, day 1..=31)` to days since 1970-01-01.
pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = year as i64 - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let d = day as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// Converts days since 1970-01-01 to `(year, month 1..=12, day 1..=31)`.
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y as i32, m as u32, d as u32)
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Returns ISO weekday number: 1 = Monday, ..., 7 = Sunday.
/// 1970-01-01 was Thursday (4).
pub fn iso_weekday(days: i64) -> u32 {
    ((days + 3).rem_euclid(7) + 1) as u32
}

pub fn weekday_cn(iso_day: u32) -> &'static str {
    match iso_day {
        1 => "周一",
        2 => "周二",
        3 => "周三",
        4 => "周四",
        5 => "周五",
        6 => "周六",
        7 => "周日",
        _ => "",
    }
}

pub fn format_date(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn format_cn_full_date(days: i64) -> String {
    let (_, m, d) = civil_from_days(days);
    let wd = weekday_cn(iso_weekday(days));
    format!("{m}月{d}日 {wd}")
}

/// Parses strict `YYYY-MM-DD` into days since Unix epoch.
pub fn parse_date(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    let mut parts = trimmed.split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1970..=2100).contains(&y) || !(1..=12).contains(&m) {
        return None;
    }
    let max_d = days_in_month(y, m);
    if d < 1 || d > max_d {
        return None;
    }
    Some(days_from_civil(y, m, d))
}

/// Parses strict `HH:MM` (24-hour clock).
pub fn parse_time(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let mut parts = trimmed.split(':');
    let h: u32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || h > 23 || m > 59 {
        return None;
    }
    Some(format!("{h:02}:{m:02}"))
}

/// Returns `(display_label, badge_tone)` for a date relative to `today_days`.
pub fn relative_date_label(
    date_str: &str,
    time_opt: Option<&str>,
    today_days: i64,
    is_done: bool,
) -> (String, &'static str) {
    let Some(target) = parse_date(date_str) else {
        return (date_str.to_string(), "neutral");
    };
    let diff = target - today_days;
    let time_suffix = time_opt
        .filter(|t| !t.trim().is_empty())
        .map(|t| format!(" {}", t.trim()))
        .unwrap_or_default();

    if is_done {
        let (_, m, d) = civil_from_days(target);
        return (format!("{m}月{d}日{time_suffix}"), "neutral");
    }

    match diff {
        d if d < -1 => (format!("逾期 {} 天", -d), "danger"),
        -1 => (format!("昨天{time_suffix}"), "danger"),
        0 => (format!("今天{time_suffix}"), "accent"),
        1 => (format!("明天{time_suffix}"), "warning"),
        2 => (format!("后天{time_suffix}"), "neutral"),
        3..=6 => {
            let wd = weekday_cn(iso_weekday(target));
            (format!("{wd}{time_suffix}"), "neutral")
        }
        _ => {
            let (ty, _, _) = civil_from_days(today_days);
            let (y, m, d) = civil_from_days(target);
            if y == ty {
                (format!("{m}月{d}日{time_suffix}"), "neutral")
            } else {
                (format!("{y}-{m:02}-{d:02}{time_suffix}"), "neutral")
            }
        }
    }
}

/// Human-readable label for a recurrence rule.
pub fn recurrence_label(rule: &str) -> &'static str {
    match rule {
        "daily" => "每天",
        "weekdays" => "工作日",
        "weekly" => "每周",
        "weekly:1" => "每周一",
        "weekly:2" => "每周二",
        "weekly:3" => "每周三",
        "weekly:4" => "每周四",
        "weekly:5" => "每周五",
        "weekly:6" => "每周六",
        "weekly:7" => "每周日",
        "monthly" => "每月",
        _ => "不重复",
    }
}

pub fn normalize_recurrence(rule: &str) -> String {
    match rule.trim().to_ascii_lowercase().as_str() {
        "daily" | "weekdays" | "weekly" | "monthly" => rule.trim().to_ascii_lowercase(),
        "weekly:1" | "weekly:2" | "weekly:3" | "weekly:4" | "weekly:5" | "weekly:6" | "weekly:7" => {
            rule.trim().to_ascii_lowercase()
        }
        _ => String::new(),
    }
}

/// Computes the next occurrence day after `base_days` (strictly > `today_days` when `base_days <= today_days` for overdue catch-up).
pub fn next_occurrence(base_days: i64, today_days: i64, rule: &str) -> Option<i64> {
    let norm = normalize_recurrence(rule);
    if norm.is_empty() {
        return None;
    }
    let anchor = base_days.max(today_days);
    let next = match norm.as_str() {
        "daily" => anchor + 1,
        "weekdays" => {
            let mut d = anchor + 1;
            while iso_weekday(d) >= 6 {
                d += 1;
            }
            d
        }
        "weekly" => anchor + 7,
        "monthly" => {
            let (y, m, d) = civil_from_days(anchor);
            let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            let clamped_d = d.min(days_in_month(ny, nm));
            days_from_civil(ny, nm, clamped_d)
        }
        s if s.starts_with("weekly:") => {
            let target_wd: u32 = s[7..].parse().ok()?;
            if !(1..=7).contains(&target_wd) {
                return None;
            }
            let cur_wd = iso_weekday(anchor);
            let delta = if target_wd > cur_wd {
                target_wd - cur_wd
            } else {
                7 - (cur_wd - target_wd)
            };
            anchor + delta as i64
        }
        _ => return None,
    };
    Some(next)
}

/// Returns next occurrence for a named weekday (1=Mon..7=Sun) relative to `today_days`.
pub fn upcoming_weekday(today_days: i64, target_wd: u32, force_next_week: bool) -> i64 {
    let cur = iso_weekday(today_days) as i64;
    let tgt = target_wd as i64;
    if force_next_week {
        // Jump to Monday of next week, then offset to target weekday
        let days_to_next_mon = 8 - cur;
        today_days + days_to_next_mon + (tgt - 1)
    } else {
        let mut delta = tgt - cur;
        if delta < 0 {
            delta += 7;
        }
        today_days + delta
    }
}

/// Returns a short Chinese weekday label for the 7-day chart (`一`..`日` or `今`).
pub fn chart_day_label(days: i64, today_days: i64) -> &'static str {
    if days == today_days {
        return "今";
    }
    match iso_weekday(days) {
        1 => "一",
        2 => "二",
        3 => "三",
        4 => "四",
        5 => "五",
        6 => "六",
        7 => "日",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_roundtrip_and_leap_years() {
        for &(y, m, d) in &[
            (1970, 1, 1),
            (2024, 2, 29),
            (2026, 12, 25),
            (2026, 12, 31),
            (2027, 1, 1),
            (2000, 2, 29),
        ] {
            let days = days_from_civil(y, m, d);
            assert_eq!(civil_from_days(days), (y, m, d));
        }
        assert!(parse_date("2024-02-29").is_some());
        assert!(parse_date("2026-02-29").is_none());
        assert_eq!(iso_weekday(days_from_civil(2026, 12, 25)), 5); // Friday
    }

    #[test]
    fn timezone_offset_handles_early_morning_cst() {
        // 2026-12-25 18:30:00 UTC = 2026-12-26 02:30:00 UTC+8
        let utc_days = days_from_civil(2026, 12, 25);
        let ts = utc_days * 86_400 + 18 * 3600 + 30 * 60;
        assert_eq!(format_date(local_days_from_unix(ts, 0)), "2026-12-25");
        assert_eq!(format_date(local_days_from_unix(ts, 8)), "2026-12-26");
    }

    #[test]
    fn recurrence_clamps_month_end_and_skips_weekends() {
        let jan31 = days_from_civil(2026, 1, 31);
        assert_eq!(
            format_date(next_occurrence(jan31, jan31, "monthly").unwrap()),
            "2026-02-28"
        );
        let jan31_leap = days_from_civil(2024, 1, 31);
        assert_eq!(
            format_date(next_occurrence(jan31_leap, jan31_leap, "monthly").unwrap()),
            "2024-02-29"
        );
        // Friday 2026-12-25 -> Monday 2026-12-28
        let fri = days_from_civil(2026, 12, 25);
        assert_eq!(
            format_date(next_occurrence(fri, fri, "weekdays").unwrap()),
            "2026-12-28"
        );
        // Weekly specific weekday (Monday = 1) from Friday jumps to next Monday
        assert_eq!(
            format_date(next_occurrence(fri, fri, "weekly:1").unwrap()),
            "2026-12-28"
        );
    }

    #[test]
    fn relative_labels_match_tones() {
        let today = days_from_civil(2026, 12, 25);
        assert_eq!(relative_date_label("2026-12-23", None, today, false), ("逾期 2 天".into(), "danger"));
        assert_eq!(relative_date_label("2026-12-24", None, today, false), ("昨天".into(), "danger"));
        assert_eq!(relative_date_label("2026-12-25", Some("14:30"), today, false), ("今天 14:30".into(), "accent"));
        assert_eq!(relative_date_label("2026-12-26", None, today, false), ("明天".into(), "warning"));
        assert_eq!(relative_date_label("2026-12-28", None, today, false), ("周一".into(), "neutral"));
        assert_eq!(relative_date_label("2026-12-23", None, today, true), ("12月23日".into(), "neutral"));
    }
}

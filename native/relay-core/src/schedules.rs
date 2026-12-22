//! Named schedules (#526), the part boards and screens need: `app/schedules.py`'s `find`, `ref_id` and `is_open_local`. Is a named
//! schedule open at a local wall-clock time?
//!
//! Times are wall-clock in the one Relay zone (config `timezone`, a US zone), so "10:00 AM Sunday" stays 10:00 AM local on both sides of
//! a daylight-saving change. The US rule is the one in force since 2007: DST starts at 02:00 on the second Sunday of March and ends at
//! 02:00 DST on the first Sunday of November. A time that does not exist (the spring-forward gap) moves to the next minute that does;
//! one that happens twice (fall back) takes the first occurrence, as `app/schedules.py` does.
//!
//! The validation and the Schedules page's list are not here (the app's, until the page moves). The windows the engine's scheduler runs
//! on are (#723): `occurrences`, `windows`, `current_window`, `next_window`, with the Planning Center plan times a caller may pass.

use serde_json::Value;

use crate::timewin::{self, Date, DAY_MINUTES};

pub const REF_PREFIX: &str = "schedule:relay:";
pub const DEFAULT_TIMEZONE: &str = "America/New_York";

/// `(standard offset in minutes, observes DST)` of the zones Relay offers.
fn zone(name: &str) -> (i64, bool) {
    match name {
        "America/Chicago" => (-6 * 60, true),
        "America/Denver" => (-7 * 60, true),
        "America/Phoenix" => (-7 * 60, false),
        "America/Los_Angeles" => (-8 * 60, true),
        "America/Anchorage" => (-9 * 60, true),
        "Pacific/Honolulu" => (-10 * 60, false),
        _ => (-5 * 60, true),
    }
}

/// The Relay zone: `name` if it is one Relay offers, else Eastern.
pub fn clean_zone(name: &str) -> &str {
    if ["America/New_York", "America/Chicago", "America/Denver", "America/Phoenix", "America/Los_Angeles", "America/Anchorage", "Pacific/Honolulu"].contains(&name) { name } else { DEFAULT_TIMEZONE }
}

/// The date of the `n`th Sunday (1-based) of `month` in `year`.
fn nth_sunday(year: i64, month: i64, n: i64) -> Date {
    let first = Date::new(year, month, 1);
    first.plus((7 - first.weekday()).rem_euclid(7) + 7 * (n - 1))
}

/// DST, as wall-clock minutes since the epoch in standard time: starts at 02:00 on the second Sunday of March, ends at 02:00 DST
/// (01:00 standard) on the first Sunday of November.
fn dst_window(year: i64) -> (i64, i64) {
    (nth_sunday(year, 3, 2).days() * DAY_MINUTES + 2 * 60, nth_sunday(year, 11, 1).days() * DAY_MINUTES + 60)
}

/// UTC minutes of a wall-clock time that exists, `None` when `wall` (minutes since the epoch, local) falls in the spring-forward gap.
fn utc_of_wall(wall: i64, std: i64, dst: bool) -> Option<i64> {
    if !dst {
        return Some(wall - std);
    }
    let year = Date::from_days(wall.div_euclid(DAY_MINUTES)).y;
    let (start, end_std) = dst_window(year);
    // `wall` is local time. Standard-time wall clock before the change; DST wall clock after it; the repeated hour takes the first (DST).
    if wall >= start && wall < start + 60 {
        return None;
    }
    let in_dst = wall >= start + 60 && wall < end_std + 60;
    Some(wall - std - if in_dst { 60 } else { 0 })
}

/// Wall-clock minutes of a UTC instant in the zone.
fn wall_of_utc(utc: i64, std: i64, dst: bool) -> i64 {
    if !dst {
        return utc + std;
    }
    let year = Date::from_days((utc + std).div_euclid(DAY_MINUTES)).y;
    let (start, end_std) = dst_window(year);
    let (spring_utc, fall_utc) = (start - std, end_std - std);
    utc + std + if (spring_utc..fall_utc).contains(&utc) { 60 } else { 0 }
}

/// Wall-clock `date time` in the zone, as UTC minutes. A time that does not exist moves to the next minute that does.
pub fn localize(date: Date, minute: i64, tz: &str) -> i64 {
    let (std, dst) = zone(tz);
    let naive = date.days() * DAY_MINUTES + minute;
    for step in 0..=180 {
        let cand = naive + step;
        if let Some(utc) = utc_of_wall(cand, std, dst) {
            if wall_of_utc(utc, std, dst) == cand {
                return utc;
            }
        }
    }
    naive - std
}

/// The schedule id inside a ref, or `None` when `value` is not one.
pub fn ref_id(value: &str) -> Option<&str> {
    let id = value.strip_prefix(REF_PREFIX)?;
    (!id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')).then_some(id)
}

/// The schedule a ref (or a bare id) points at, or `None`.
pub fn find<'a>(scheds: &'a Value, value: &str) -> Option<&'a Value> {
    let sid = ref_id(value).unwrap_or(value);
    scheds.as_array()?.iter().find(|s| s["id"].as_str() == Some(sid))
}

/// Whether schedule `s` has a window covering `now`, a wall-clock `(date, minute)` in the Relay zone (boards and signage work in local
/// time). A window that is not valid is skipped; a schedule needs no `enabled` here, the caller decides.
pub fn is_open_local(s: &Value, now_date: Date, now_minute: i64, tz: &str) -> bool {
    let tz = clean_zone(tz);
    let at = localize(now_date, now_minute, tz);
    for w in s["windows"].as_array().map_or(&[][..], Vec::as_slice) {
        let (Some(start), Some(stop)) = (timewin::clean_clock(&w["start_time"], false), timewin::clean_clock(&w["stop_time"], false)) else { continue };
        let (start, stop) = (timewin::minutes(&start), timewin::minutes(&stop));
        let overnight = stop <= start;
        let first = w["start_date"].as_str().and_then(Date::parse);
        let last = w["end_date"].as_str().and_then(Date::parse);
        let dates: Vec<Date> = if w["repeat"] == "once" {
            first.into_iter().collect()
        } else {
            let days: Vec<i64> = w["days"].as_array().map_or_default(|a| a.iter().filter_map(Value::as_i64).collect());
            // One day back: an overnight window that began yesterday is live now.
            (-1..=1)
                .map(|n| now_date.plus(n))
                .filter(|d| days.contains(&d.weekday()) && first.is_none_or(|f| *d >= f) && last.is_none_or(|l| *d <= l))
                .collect()
        };
        for d in dates {
            let (a, b) = (localize(d, start, tz), localize(if overnight { d.plus(1) } else { d }, stop, tz));
            if b > a && (a..b).contains(&at) {
                return true;
            }
        }
    }
    false
}

/// US zones only, in the order the dropdown lists them (`app/schedules.py` `US_TIMEZONES`).
pub const US_TIMEZONES: [(&str, &str); 7] = [
    ("America/New_York", "Eastern"),
    ("America/Chicago", "Central"),
    ("America/Denver", "Mountain"),
    ("America/Phoenix", "Mountain – Arizona (no DST)"),
    ("America/Los_Angeles", "Pacific"),
    ("America/Anchorage", "Alaska"),
    ("Pacific/Honolulu", "Hawaii"),
];

/// The wall-clock `(date, minute)` in the zone at a UTC instant, given as epoch minutes.
pub fn local_of_utc(utc_minutes: i64, tz: &str) -> (Date, i64) {
    let (std, dst) = zone(clean_zone(tz));
    let wall = wall_of_utc(utc_minutes, std, dst);
    (Date::from_days(wall.div_euclid(DAY_MINUTES)), wall.rem_euclid(DAY_MINUTES))
}

/// `YYYY-MM-DD` as `MM/DD/YYYY`.
pub fn fmt_date(iso: &str) -> String {
    Date::parse(iso).map_or_else(String::new, |d| format!("{:02}/{:02}/{}", d.m, d.d, d.y))
}

const DAY_ABBR: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// One window as a line: `Every Sun, Wed · 10:00 AM – 12:00 PM`.
pub fn window_summary(w: &Value) -> String {
    let (start, stop) = (w["start_time"].as_str().unwrap_or(""), w["stop_time"].as_str().unwrap_or(""));
    let mut span = format!("{} – {}", timewin::us_clock(start), timewin::us_clock(stop));
    if timewin::minutes(stop) <= timewin::minutes(start) {
        span.push_str(" (next day)");
    }
    if w["repeat"] == "once" {
        return format!("Once on {} · {span}", fmt_date(w["start_date"].as_str().unwrap_or("")));
    }
    let days: Vec<usize> = w["days"].as_array().map_or_default(|a| a.iter().filter_map(|d| d.as_u64().map(|d| d as usize)).collect());
    let when = if days.len() == 7 { "Every day".to_owned() } else { format!("Every {}", days.iter().map(|d| DAY_ABBR[d % 7]).collect::<Vec<_>>().join(", ")) };
    let (from, to) = (w["start_date"].as_str().filter(|s| !s.is_empty()), w["end_date"].as_str().filter(|s| !s.is_empty()));
    let bounds = match (from, to) {
        (Some(a), Some(b)) => format!(", {} to {}", fmt_date(a), fmt_date(b)),
        (Some(a), None) => format!(", from {}", fmt_date(a)),
        (None, Some(b)) => format!(", until {}", fmt_date(b)),
        _ => String::new(),
    };
    format!("{when} · {span}{bounds}")
}

/// The schedule's windows in one line for the list.
pub fn summary(s: &Value) -> String {
    let mut parts: Vec<String> = s["windows"].as_array().into_iter().flatten().map(window_summary).collect();
    if s["plan_times"] == true {
        parts.push(format!("Planning Center service times ({} min before to {} min after)", s["plan_before"], s["plan_after"]));
    }
    parts.join("; ")
}

// ---------------------------------------------------------------------------------------------------------------- windows (#723)
// What the engine's scheduler needs (`app/schedules.py` `occurrences`, `windows`, `current_window`, `next_window`, `fmt_instant`): the
// windows of the enabled schedules around a moment, merged where they touch. Instants are UTC epoch seconds.

/// How far ahead the next start is looked for. A weekly schedule always recurs inside 8 days; a one-off can be further out, up to a year.
const LOOKAHEAD_DAYS: i64 = 8;
const ONCE_HORIZON_DAYS: i64 = 366;
const DAY_SECONDS: i64 = 86_400;

/// Today's Planning Center service starts in `[from, to)`, as UTC epoch seconds each; a caller with no plan passes none.
pub type PlanSource<'a> = Option<&'a dyn Fn(i64, i64) -> Vec<i64>>;

/// One stretch of time a schedule is open (or several that touch, merged), in UTC epoch seconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub start: i64,
    pub stop: i64,
    pub names: Vec<String>,
    pub ids: Vec<String>,
    /// The Relay zone, for labels.
    pub tz: String,
}

fn display_name(s: &Value) -> String {
    match s["name"].as_str().filter(|n| !n.is_empty()) {
        Some(n) => n.to_owned(),
        None => summary(s),
    }
}

/// The dates one window starts on that can overlap `[from, to)`.
fn window_dates(w: &Value, from: i64, to: i64, tz: &str) -> Vec<Date> {
    let first = w["start_date"].as_str().and_then(Date::parse);
    let last = w["end_date"].as_str().and_then(Date::parse);
    if w["repeat"] == "once" {
        return first.into_iter().collect();
    }
    let days: Vec<i64> = w["days"].as_array().map_or_default(|a| a.iter().filter_map(Value::as_i64).collect());
    // One day back: an overnight window that began yesterday is live now.
    let start = local_of_utc(from.div_euclid(60), tz).0.plus(-1);
    let end = local_of_utc(to.div_euclid(60), tz).0;
    let mut out = Vec::new();
    let mut d = start;
    while d <= end {
        if days.contains(&d.weekday()) && first.is_none_or(|f| d >= f) && last.is_none_or(|l| d <= l) {
            out.push(d);
        }
        d = d.plus(1);
    }
    out
}

/// Every window of one schedule that overlaps `[from, to)`, in the Relay zone. A window that is not valid is skipped.
pub fn occurrences(s: &Value, from: i64, to: i64, tz: &str, plan: PlanSource<'_>) -> Vec<Window> {
    let tz = clean_zone(tz);
    let (name, id) = (display_name(s), s["id"].as_str().unwrap_or("").to_owned());
    let mut out = Vec::new();
    let make = |a: i64, b: i64| Window { start: a, stop: b, names: vec![name.clone()], ids: vec![id.clone()], tz: tz.to_owned() };
    for w in s["windows"].as_array().map_or(&[][..], Vec::as_slice) {
        let (Some(start), Some(stop)) = (timewin::clean_clock(&w["start_time"], false), timewin::clean_clock(&w["stop_time"], false)) else { continue };
        let (start, stop) = (timewin::minutes(&start), timewin::minutes(&stop));
        let overnight = stop <= start;
        for d in window_dates(w, from, to, tz) {
            let a = localize(d, start, tz) * 60;
            let b = localize(if overnight { d.plus(1) } else { d }, stop, tz) * 60;
            if b > from && a < to && b > a {
                out.push(make(a, b));
            }
        }
    }
    if let (true, Some(plan)) = (s["plan_times"] == true, plan) {
        let before = s["plan_before"].as_i64().unwrap_or(30) * 60;
        let after = s["plan_after"].as_i64().unwrap_or(120) * 60;
        for at in plan(from - after, to + before) {
            let (a, b) = (at - before, at + after);
            if b > from && a < to {
                out.push(make(a, b));
            }
        }
    }
    out
}

/// The enabled schedules' windows over `[from, to)`, with overlapping or back-to-back ones merged: two services that touch run as one
/// session rather than stopping and restarting on the boundary.
pub fn windows(scheds: &[Value], from: i64, to: i64, tz: &str, plan: PlanSource<'_>) -> Vec<Window> {
    let mut raw: Vec<Window> = scheds.iter().filter(|s| s["enabled"] == true).flat_map(|s| occurrences(s, from, to, tz, plan)).collect();
    raw.sort_by_key(|w| (w.start, w.stop));
    let mut merged: Vec<Window> = Vec::new();
    for w in raw {
        match merged.last_mut() {
            Some(m) if w.start <= m.stop => {
                m.stop = m.stop.max(w.stop);
                for (n, i) in w.names.into_iter().zip(w.ids) {
                    if !m.ids.contains(&i) {
                        m.names.push(n);
                        m.ids.push(i);
                    }
                }
            }
            _ => merged.push(w),
        }
    }
    merged
}

/// The window that covers `now`, if any.
pub fn current_window(scheds: &[Value], now: i64, tz: &str, plan: PlanSource<'_>) -> Option<Window> {
    windows(scheds, now - 2 * DAY_SECONDS, now + 2 * DAY_SECONDS, tz, plan).into_iter().find(|w| w.start <= now && now < w.stop)
}

/// The first window that starts after `now`.
pub fn next_window(scheds: &[Value], now: i64, tz: &str, plan: PlanSource<'_>) -> Option<Window> {
    let mut horizon = LOOKAHEAD_DAYS;
    let today = now.div_euclid(DAY_SECONDS);
    for s in scheds.iter().filter(|s| s["enabled"] == true) {
        for w in s["windows"].as_array().into_iter().flatten() {
            // A window that begins later than the usual horizon: look a week past its first day.
            if let Some(date) = w["start_date"].as_str().and_then(Date::parse) {
                let past = if w["repeat"] == "once" { 2 } else { LOOKAHEAD_DAYS };
                horizon = horizon.max((date.days() - today + past).min(ONCE_HORIZON_DAYS));
            }
        }
    }
    windows(scheds, now, now + horizon * DAY_SECONDS, tz, plan).into_iter().find(|w| w.start > now)
}

/// The zone's abbreviation at a UTC instant: `CST` or `CDT`.
fn zone_abbr(tz: &str, daylight: bool) -> &'static str {
    match (clean_zone(tz), daylight) {
        ("America/Chicago", false) => "CST",
        ("America/Chicago", true) => "CDT",
        ("America/Denver", false) | ("America/Phoenix", _) => "MST",
        ("America/Denver", true) => "MDT",
        ("America/Los_Angeles", false) => "PST",
        ("America/Los_Angeles", true) => "PDT",
        ("America/Anchorage", false) => "AKST",
        ("America/Anchorage", true) => "AKDT",
        ("Pacific/Honolulu", _) => "HST",
        (_, false) => "EST",
        (_, true) => "EDT",
    }
}

/// A UTC instant as US wall-clock in the zone: `Sun 09/27/2026 10:00 AM CDT`.
pub fn fmt_instant(utc_seconds: i64, tz: &str) -> String {
    let tz = clean_zone(tz);
    let minutes = utc_seconds.div_euclid(60);
    let (date, minute) = local_of_utc(minutes, tz);
    let (std, _) = zone(tz);
    let daylight = minutes + std != date.days() * DAY_MINUTES + minute;
    format!(
        "{} {:02}/{:02}/{} {} {}",
        DAY_ABBR[date.weekday().rem_euclid(7) as usize],
        date.m,
        date.d,
        date.y,
        timewin::us_clock(&format!("{:02}:{:02}", minute / 60, minute % 60)),
        zone_abbr(tz, daylight)
    )
}

// ---------------------------------------------------------------------------------------------------------------- validation (#723)
// What the Schedules page's routes check (`app/schedules.py` `validate` and `validate_window`): a refusal is a key with a fixed sentence,
// never an exception's own text.

pub const NAME_MAX: usize = 60;
pub const MAX_WINDOWS: usize = 20;
pub const PLAN_BEFORE: i64 = 30;
pub const PLAN_AFTER: i64 = 120;
pub const PLAN_MAX: i64 = 6 * 60;

/// The fixed sentence for a refusal key, as `schedules.MESSAGES`.
pub fn message(key: &str) -> &'static str {
    match key {
        "not_object" => "A schedule must be an object.",
        "repeat" => "Repeat must be weekly or once.",
        "zone" => "Pick a US time zone.",
        "same_time" => "Start and stop time must differ.",
        "days_range" => "Days must be 0 (Sunday) to 6 (Saturday).",
        "no_days" => "Pick at least one day of the week.",
        "end_before_start" => "End date is before the start date.",
        "once_needs_date" => "A one-time window needs a date.",
        "bad_start_time" => "Start time is not a valid time.",
        "bad_stop_time" => "Stop time is not a valid time.",
        "bad_start_date" => "Start date is not a valid date.",
        "bad_end_date" => "End date is not a valid date.",
        "no_windows" => "Add a window, or use the Planning Center plan times.",
        "too_many_windows" => "A schedule can have at most 20 windows.",
        "plan_minutes" => "Minutes before and after a service time are whole numbers from 0 to 360.",
        "no_name" => "Give the schedule a name.",
        "in_use" => "That schedule is still used; pick another one there first.",
        "not_found" => "That schedule is gone.",
        _ => "That schedule is not valid.",
    }
}

/// Python's truthiness of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `str(raw or "")`.
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        v if truthy(v) => v.to_string(),
        _ => String::new(),
    }
}

fn parse_date(raw: &Value, bad: &'static str) -> Result<Option<Date>, &'static str> {
    if raw.is_null() || raw.as_str() == Some("") {
        return Ok(None);
    }
    Date::parse(&text_of(raw)).map(Some).ok_or(bad)
}

fn parse_time(raw: &Value, bad: &'static str) -> Result<String, &'static str> {
    timewin::clean_clock_str(&text_of(raw), false).ok_or(bad)
}

/// A clean window, or the key of why not.
pub fn validate_window(raw: &Value) -> Result<Value, &'static str> {
    if !raw.is_object() {
        return Err("not_object");
    }
    let repeat = if truthy(&raw["repeat"]) { text_of(&raw["repeat"]).to_lowercase() } else { "weekly".to_owned() };
    if repeat != "weekly" && repeat != "once" {
        return Err("repeat");
    }
    let start_time = parse_time(&raw["start_time"], "bad_start_time")?;
    let stop_time = parse_time(&raw["stop_time"], "bad_stop_time")?;
    if start_time == stop_time {
        return Err("same_time");
    }
    let start_date = parse_date(&raw["start_date"], "bad_start_date")?;
    let mut end_date = parse_date(&raw["end_date"], "bad_end_date")?;
    let mut days: Vec<i64> = Vec::new();
    if repeat == "weekly" {
        for d in raw["days"].as_array().map_or(&[][..], Vec::as_slice) {
            let n = match d {
                Value::Bool(b) => i64::from(*b),
                Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)).ok_or("days_range")?,
                Value::String(s) => s.trim().parse::<i64>().map_err(|_| "days_range")?,
                _ => return Err("days_range"),
            };
            days.push(n);
        }
        days.sort_unstable();
        days.dedup();
        if days.is_empty() {
            return Err("no_days");
        }
        if days[0] < 0 || days[days.len() - 1] > 6 {
            return Err("days_range");
        }
        if let (Some(a), Some(b)) = (start_date, end_date) {
            if b < a {
                return Err("end_before_start");
            }
        }
    } else {
        if start_date.is_none() {
            return Err("once_needs_date");
        }
        end_date = None;
    }
    let iso = |d: Date| format!("{:04}-{:02}-{:02}", d.y, d.m, d.d);
    Ok(serde_json::json!({
        "repeat": repeat, "days": days, "start_date": start_date.map(iso), "end_date": end_date.map(iso),
        "start_time": start_time, "stop_time": stop_time,
    }))
}

fn plan_minutes(raw: &Value, default: i64) -> Result<i64, &'static str> {
    if raw.is_null() || raw.as_str() == Some("") {
        return Ok(default);
    }
    match raw.as_i64() {
        Some(n) if raw.is_i64() || raw.is_u64() => (0..=PLAN_MAX).contains(&n).then_some(n).ok_or("plan_minutes"),
        _ => Err("plan_minutes"),
    }
}

/// A clean schedule, or the key of why not. `sid` is the id it keeps (a PUT's); with none the payload's own is kept when it is a
/// valid id, else `new_id()` makes one.
pub fn validate(raw: &Value, sid: Option<&str>, new_id: impl FnOnce() -> String) -> Result<Value, &'static str> {
    if !raw.is_object() {
        return Err("not_object");
    }
    let valid = |s: &str| !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    let given = sid.map_or_else(|| text_of(&raw["id"]), str::to_owned);
    let id = if valid(&given) { given } else { new_id() };
    let name: String = text_of(&raw["name"]).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(NAME_MAX).collect();
    if name.is_empty() {
        return Err("no_name");
    }
    let wins = raw["windows"].as_array().map_or(&[][..], Vec::as_slice);
    if wins.len() > MAX_WINDOWS {
        return Err("too_many_windows");
    }
    let windows = wins.iter().map(validate_window).collect::<Result<Vec<_>, _>>()?;
    let plan = truthy(&raw["plan_times"]);
    if windows.is_empty() && !plan {
        return Err("no_windows");
    }
    Ok(serde_json::json!({
        "id": id, "name": name, "enabled": raw.get("enabled").is_none_or(truthy), "windows": windows, "plan_times": plan,
        "plan_before": plan_minutes(&raw["plan_before"], PLAN_BEFORE)?, "plan_after": plan_minutes(&raw["plan_after"], PLAN_AFTER)?,
    }))
}

/// Whether the schedule has no window left to run (a plan-times schedule never expires).
pub fn is_expired(s: &Value, now: i64, tz: &str) -> bool {
    if s["plan_times"] == true {
        return false;
    }
    let mut lasts = Vec::new();
    for w in s["windows"].as_array().map_or(&[][..], Vec::as_slice) {
        let last = if w["repeat"] == "once" { &w["start_date"] } else { &w["end_date"] };
        match last.as_str().filter(|l| !l.is_empty()).and_then(Date::parse) {
            Some(d) => lasts.push(d),
            None => return false,
        }
    }
    let Some(max) = lasts.into_iter().max() else { return false };
    let to = ((max.days() + 2) * DAY_SECONDS).max(now + LOOKAHEAD_DAYS * DAY_SECONDS);
    occurrences(s, now, to, tz, None).is_empty()
}

/// Whether the schedule `value` (a ref or an id) names is switched on and open at `now`, by its windows or the plan's service times. What a
/// screen, a board, a rule or a module that depends on a named schedule asks.
pub fn is_open_ref(scheds: &Value, value: &str, now: i64, tz: &str, plan: PlanSource<'_>) -> bool {
    find(scheds, value).is_some_and(|s| s["enabled"] == true && is_open(s, now, tz, plan))
}

/// Whether schedule `s` (enabled or not, the caller decides) has a window covering `now`.
pub fn is_open(s: &Value, now: i64, tz: &str, plan: PlanSource<'_>) -> bool {
    let mut on = s.clone();
    on["enabled"] = Value::Bool(true);
    current_window(&[on], now, tz, plan).is_some()
}

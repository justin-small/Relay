//! The YouTube settings and what an admin's or the browser's JSON is cleaned into (`service.py`'s `clean_settings` and `public`, `schedule.py`'s
//! `clean_schedule`, `clean_links` and `clean_created`). An existing `config.json` loads unchanged: the same keys, limits and defaults, and the same
//! renumbering of rule days saved before #522 (Monday = 0) to Sunday = 0.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

use relay_core::timewin::clean_clock;
use serde_json::{json, Map, Value};

/// `(least, most, default)` seconds between checks while something is on air.
pub const LIVE_S: (i64, i64, i64) = (30, 600, 60);
/// And otherwise.
pub const IDLE_S: (i64, i64, i64) = (120, 3600, 600);
/// `(least, most, default)` days ahead to create broadcasts.
pub const DAYS: (i64, i64, i64) = (1, 14, 7);
pub const PRIVACY: [&str; 3] = ["public", "unlisted", "private"];
pub const MATCHES: [&str; 3] = ["date", "next", "manual"];
pub const TITLE: &str = "{name} · {date}";
pub const MAX_RULES: usize = 20;
pub const MAX_LINKS: usize = 10;
pub const MAX_TYPES: usize = 10;
/// Rule days count from Sunday = 0 (#522). Settings saved before that counted from Monday = 0 and have no `days_from`, so their days are renumbered as
/// they are read; the next save stores them renumbered with the key.
pub const DAYS_FROM: &str = "sunday";

/// Python's `int(v)` for the values a config file can hold: a number (cut toward zero), a boolean, or a string of digits. `None` where Python raises.
pub fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite() && f.abs() < 9.0e18).map(|f| f.trunc() as i64)),
        Value::Bool(b) => Some(i64::from(*b)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// A number that is not a boolean, as `float(v)` reads it (`isinstance(v, (int, float)) and not isinstance(v, bool)`).
fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn clamp(v: &Value, (lo, hi, default): (i64, i64, i64)) -> i64 {
    py_int(v).map_or(default, |n| n.clamp(lo, hi))
}

/// Stripped and cut to `n` characters; `""` when it is not text.
pub fn text(v: &Value, n: usize) -> String {
    v.as_str().map_or_default(|s| s.trim().chars().take(n).collect())
}

/// A Planning Center id: 1 to 20 digits.
pub fn pid(v: &Value) -> String {
    match v.as_str() {
        Some(s) if is_pid(s) => s.to_owned(),
        _ => String::new(),
    }
}

pub fn is_pid(s: &str) -> bool {
    (1..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

/// A YouTube video or broadcast id: 6 to 20 of letters, digits, `_` and `-`.
pub fn vid(v: &Value) -> String {
    match v.as_str() {
        Some(s) if is_vid(s) => s.to_owned(),
        _ => String::new(),
    }
}

pub fn is_vid(s: &str) -> bool {
    (6..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A rule's or link's own id: 1 to 16 of lower-case letters and digits.
pub fn is_rid(s: &str) -> bool {
    (1..=16).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// Eight random hex digits (`uuid.uuid4().hex[:8]`): the process's random hasher keyed by a counter and the clock.
pub fn new_id() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let mut h = RandomState::new().build_hasher();
    h.write_u64(COUNT.fetch_add(1, Ordering::Relaxed));
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    format!("{:08x}", h.finish() as u32)
}

fn rid(v: &Value) -> String {
    match v.as_str() {
        Some(s) if is_rid(s) => s.to_owned(),
        _ => new_id(),
    }
}

/// `schedule` as stored, cleaned.
pub fn clean_schedule(raw: &Value) -> Value {
    let empty = Map::new();
    let raw = raw.as_object().unwrap_or(&empty);
    let get = |k: &str| raw.get(k).unwrap_or(&Value::Null);
    let monday_first = get("days_from") != &json!(DAYS_FROM);
    let days = py_int(get("days_ahead")).map_or(DAYS.2, |d| d.clamp(DAYS.0, DAYS.1));
    let mut rules = Vec::new();
    for r in get("rules").as_array().map_or(&[][..], Vec::as_slice).iter().take(MAX_RULES) {
        let Some(r) = r.as_object() else { continue };
        let clock = clean_clock(r.get("time").unwrap_or(&Value::Null), true);
        let Some(day) = r.get("day").and_then(py_int) else { continue };
        let Some(clock) = clock else { continue };
        if !(0..=6).contains(&day) {
            continue;
        }
        let name = text(r.get("name").unwrap_or(&Value::Null), 80);
        rules.push(json!({"id": rid(r.get("id").unwrap_or(&Value::Null)), "name": if name.is_empty() { "Service".to_owned() } else { name },
                          "day": if monday_first { (day + 1) % 7 } else { day }, "time": clock}));
    }
    let stream = match get("stream_id") {
        Value::String(s) if s.trim().chars().count() <= 80 && s.trim().chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-')) => s.trim().to_owned(),
        _ => String::new(),
    };
    let title = text(get("title"), 100);
    let plan_types: Vec<Value> = get("plan_types").as_array().map_or(&[][..], Vec::as_slice).iter().filter(|p| !pid(p).is_empty()).take(MAX_TYPES).cloned().collect();
    json!({
        "on": get("on") == &json!(true),
        "privacy": match get("privacy").as_str() { Some(p) if PRIVACY.contains(&p) => p, _ => "public" },
        "stream_id": stream,
        "stream_name": text(get("stream_name"), 120),
        "title": if title.is_empty() { TITLE.to_owned() } else { title },
        "description": text(get("description"), 1000),
        "days_ahead": days,
        "plan_types": plan_types,
        "rules": rules,
        "days_from": DAYS_FROM,
    })
}

/// The default schedule: off until the operator turns it on.
pub fn default_schedule() -> Value {
    clean_schedule(&Value::Null)
}

/// The Publishing episodes Relay keeps the stream link in.
pub fn clean_links(raw: &Value) -> Value {
    let mut out = Vec::new();
    for r in raw.as_array().map_or(&[][..], Vec::as_slice).iter().take(MAX_LINKS) {
        let Some(r) = r.as_object() else { continue };
        let get = |k: &str| r.get(k).unwrap_or(&Value::Null);
        let (channel, episode) = (pid(get("channel_id")), pid(get("episode_id")));
        if channel.is_empty() || episode.is_empty() {
            continue;
        }
        let slot = number(get("slot")).filter(|s| *s > 0.0).unwrap_or(0.0);
        out.push(json!({
            "id": rid(get("id")),
            "channel_id": channel, "channel": text(get("channel"), 120),
            "episode_id": episode, "episode": text(get("episode"), 200),
            "slot": slot,
            "match": match get("match").as_str() { Some(m) if MATCHES.contains(&m) => m, _ => "date" },
            "video": vid(get("video")),
            "auto": get("auto") != &json!(false),
            "pushed": vid(get("pushed")),
            "pushed_at": number(get("pushed_at")).unwrap_or(0.0),
        }));
    }
    Value::Array(out)
}

/// A key of `created`: `rule:<id>:<yyyy-mm-dd>` or `plan:<digits>`.
fn is_created_key(k: &str) -> bool {
    if let Some(id) = k.strip_prefix("plan:") {
        return is_pid(id);
    }
    let Some(rest) = k.strip_prefix("rule:") else { return false };
    let Some((id, date)) = rest.split_once(':') else { return false };
    let b = date.as_bytes();
    is_rid(id) && b.len() == 10 && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
}

/// What Relay created or found for each service: `{"rule:<id>:<date>" or "plan:<id>": {"id", "at", "made", "unbound"?}}`.
pub fn clean_created(raw: &Value) -> Value {
    let mut out = Map::new();
    for (k, v) in raw.as_object().into_iter().flatten() {
        let (Some(o), true) = (v.as_object(), is_created_key(k)) else { continue };
        let id = vid(o.get("id").unwrap_or(&Value::Null));
        let Some(at) = number(o.get("at").unwrap_or(&Value::Null)) else { continue };
        if !id.is_empty() {
            let mut entry = json!({"id": id, "at": at, "made": o.get("made") == Some(&json!(true))});
            // Relay made it and could not bind it to the stream key yet (#1060).
            if o.get("unbound") == Some(&json!(true)) {
                entry["unbound"] = json!(true);
            }
            out.insert(k.clone(), entry);
        }
    }
    Value::Object(out)
}

/// The stream the operator expects to go live and the encoder paired with it (#1224); without a stream, nothing.
pub fn clean_expected(raw: &Value) -> Value {
    let id = vid(&raw["id"]);
    if id.is_empty() {
        return json!({"id": "", "title": "", "start": 0.0, "encoder": ""});
    }
    let encoder = raw["encoder"].as_str().filter(|e| e.len() <= 60 && e.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')).unwrap_or("");
    json!({"id": id, "title": text(&raw["title"], 200), "start": number(&raw["start"]).filter(|s| *s > 0.0).unwrap_or(0.0), "encoder": encoder})
}

/// What the module keeps under `"youtube"`, cleaned: right types, in range, unknown keys dropped.
pub fn clean_settings(raw: &Value) -> Value {
    let empty = Map::new();
    let raw = raw.as_object().unwrap_or(&empty);
    let get = |k: &str| raw.get(k).unwrap_or(&Value::Null);
    json!({
        "account": get("account").as_str().unwrap_or(""),
        "client_id": text(get("client_id"), 200),
        "client_secret": text(get("client_secret"), 200),
        "live_s": clamp(get("live_s"), LIVE_S),
        "idle_s": clamp(get("idle_s"), IDLE_S),
        "schedule": clean_schedule(get("schedule")),
        "links": clean_links(get("links")),
        "created": clean_created(get("created")),
        "expected": clean_expected(get("expected")),
    })
}

/// The settings as the page may see them: no secret and no account (tokens); the schedule, the links and the expected stream have their own read.
pub fn public(s: &Value) -> Value {
    let mut out = s.as_object().cloned().unwrap_or_default();
    for k in ["account", "schedule", "links", "created", "expected"] {
        out.remove(k);
    }
    let set = out.remove("client_secret").and_then(|v| v.as_str().map(|s| !s.is_empty())).unwrap_or(false);
    out.insert("client_secret_set".into(), json!(set));
    Value::Object(out)
}

/// The module's default settings (`service.DEFAULTS`).
pub fn defaults() -> Value {
    clean_settings(&Value::Null)
}

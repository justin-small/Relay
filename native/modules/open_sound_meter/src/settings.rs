//! The settings (`listener.py` `clean_settings`): where Open Sound Meter is heard, and what a bare number in its packets means. Read from `config.json`
//! unchanged.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::{json, Value};

pub const DEFAULT_PORT: i64 = 9999;

pub fn defaults() -> Value {
    json!({"group": "", "port": DEFAULT_PORT, "weighting": "A", "response": "slow", "warn_db": 85.0, "limit_db": 95.0})
}

/// Python's `str.strip()`: Unicode white space, and the four separators `\x1c`..`\x1f` Rust's `trim` leaves.
pub fn strip(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// `(22[4-9]|23\d)\.\d{1,3}\.\d{1,3}\.\d{1,3}` matched against the whole text: a multicast address, 224 to 239.
pub fn is_group(text: &str) -> bool {
    static GROUP: OnceLock<Regex> = OnceLock::new();
    GROUP.get_or_init(|| Regex::new(r"^(?:(?:22[4-9]|23\d)\.\d{1,3}\.\d{1,3}\.\d{1,3})$").unwrap_or_else(|_| unreachable!("a fixed pattern"))).is_match(text)
}

/// Python's `float(v)` of a JSON value, as far as a setting can be one.
fn py_float(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::String(s) => strip(s).parse().ok(),
        _ => None,
    }
}

/// `_num`: a number clamped to `lo..=hi` and rounded to a tenth, or `default` for anything that is not one.
pub fn num(v: Option<&Value>, lo: f64, hi: f64, default: f64) -> f64 {
    match v.and_then(py_float) {
        Some(n) if !n.is_nan() => (n.clamp(lo, hi) * 10.0).round() / 10.0,
        _ => default,
    }
}

pub fn clean_settings(raw: &Value) -> Value {
    let group = raw.get("group").and_then(Value::as_str).map_or("", strip);
    let group = if group.is_empty() || is_group(group) { group } else { "" };
    let port = match raw.get("port") {
        Some(Value::Number(n)) => n.as_i64().filter(|p| (1..=65535).contains(p)).unwrap_or(DEFAULT_PORT),
        _ => DEFAULT_PORT,
    };
    let warn = num(raw.get("warn_db"), 40.0, 140.0, 85.0);
    let weighting = raw.get("weighting").and_then(Value::as_str).filter(|w| matches!(*w, "A" | "C")).unwrap_or("A");
    let response = raw.get("response").and_then(Value::as_str).filter(|r| matches!(*r, "fast" | "slow")).unwrap_or("slow");
    json!({"group": group, "port": port, "weighting": weighting, "response": response, "warn_db": warn, "limit_db": warn.max(num(raw.get("limit_db"), 40.0, 140.0, 95.0))})
}

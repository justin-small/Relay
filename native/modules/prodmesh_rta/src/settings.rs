//! The settings (`client.py` `clean_settings`): the analyser's WebSocket address and the levels a board warns at. Read from `config.json` unchanged.

use serde_json::{json, Value};

pub const URL_MAX: usize = 300;

pub fn defaults() -> Value {
    json!({"url": "", "warn_db": 85.0, "limit_db": 95.0})
}

/// Python's `str.strip()`: Unicode white space, and the four separators `\x1c`..`\x1f` Rust's `trim` leaves.
pub fn strip(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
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

/// What Python's `urlsplit` makes of `ws://host:port/path` that the check reads: a `ws` or `wss` scheme, a host name, no user name, at most 300 characters.
pub fn url_ok(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    if !scheme.eq_ignore_ascii_case("ws") && !scheme.eq_ignore_ascii_case("wss") {
        return false;
    }
    let netloc = rest.split(['/', '?', '#']).next().unwrap_or("");
    let (userinfo, hostport) = netloc.rsplit_once('@').map_or(("", netloc), |(u, h)| (u, h));
    if !userinfo.is_empty() && !userinfo.starts_with(':') {
        return false;
    }
    let host = match hostport.strip_prefix('[') {
        Some(inner) => inner.split(']').next().unwrap_or(""),
        None => hostport.split(':').next().unwrap_or(""),
    };
    url.chars().count() <= URL_MAX && !host.is_empty()
}

pub fn clean_settings(raw: &Value) -> Value {
    let url = raw.get("url").and_then(Value::as_str).map_or("", strip);
    let warn = num(raw.get("warn_db"), 40.0, 140.0, 85.0);
    json!({"url": if url_ok(url) { url } else { "" }, "warn_db": warn, "limit_db": warn.max(num(raw.get("limit_db"), 40.0, 140.0, 95.0))})
}

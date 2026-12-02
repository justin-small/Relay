//! The settings (`listener.py` `clean_settings`): the server's address and port. Read from `config.json` unchanged.

use serde_json::{json, Value};

pub const DEFAULT_PORT: i64 = 4455;
pub const HOST_MAX: usize = 253;

pub fn defaults() -> Value {
    json!({"host": "", "port": DEFAULT_PORT})
}

/// Python's `str.strip()`: Unicode white space, and the four separators `\x1c`..`\x1f` Rust's `trim` leaves.
pub fn strip(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// The pattern `[A-Za-z0-9]([A-Za-z0-9.\-]{0,251}[A-Za-z0-9])?` matched against the whole text.
pub fn host_ok(host: &str) -> bool {
    let b = host.as_bytes();
    let (Some(first), Some(last)) = (b.first(), b.last()) else { return false };
    b.len() <= HOST_MAX && first.is_ascii_alphanumeric() && last.is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'.' || *c == b'-')
}

pub fn clean_settings(raw: &Value) -> Value {
    let host = raw.get("host").and_then(Value::as_str).map_or("", strip);
    let host = if host_ok(host) { host } else { "" };
    let port = match raw.get("port").and_then(Value::as_i64) {
        Some(p) if (1..=65535).contains(&p) => p,
        _ => DEFAULT_PORT,
    };
    json!({"host": host, "port": port})
}

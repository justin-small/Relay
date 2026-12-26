//! The settings (`listener.py` `clean_settings`): the server's address and port, and the camera numbers fixed to a device (#1226). Read from
//! `config.json` unchanged.

use serde_json::{json, Value};

use crate::proto::{Pin, MAX_DEVICES};

pub const DEFAULT_PORT: i64 = 4455;
pub const HOST_MAX: usize = 253;
/// The highest camera number that can be fixed: as many as Relay reads devices.
pub const MAX_PIN: u64 = MAX_DEVICES as u64;
pub const DEVICE_MAX: usize = 128;
pub const NAME_MAX: usize = 80;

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
    let mut out = json!({"host": host, "port": port});
    // Only when there are some, so settings that never used them are stored as they always were.
    let pins = pins_of(raw);
    if !pins.is_empty() {
        out["pins"] = pins.iter().map(|p| json!({"n": p.n, "device": p.device, "name": p.name})).collect();
    }
    out
}

/// The camera numbers fixed to a device: at most one device per number, in number order.
pub fn pins_of(raw: &Value) -> Vec<Pin> {
    let mut out: Vec<Pin> = Vec::new();
    for p in raw.get("pins").and_then(Value::as_array).into_iter().flatten() {
        let (Some(n), Some(device)) = (p["n"].as_u64().filter(|n| (1..=MAX_PIN).contains(n)), p["device"].as_str().filter(|d| device_ok(d))) else { continue };
        if !out.iter().any(|have| have.n == n) {
            out.push(Pin { n, device: device.to_owned(), name: p["name"].as_str().unwrap_or("").chars().take(NAME_MAX).collect() });
        }
    }
    out.sort_by_key(|p| p.n);
    out
}

pub fn device_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= DEVICE_MAX
}

//! The REAPER settings (`service.py`'s `clean_*`): up to four computers, each with its address, ports, what it records with, its checks and its alert
//! buttons. Nothing is secret. An existing `config.json` loads unchanged.

use relay_core::text::squeeze;
use serde_json::{json, Value};

pub const DEFAULT_PORT: i64 = 8000;
pub const DEFAULT_LISTEN: i64 = 9001;
/// The most tracks Relay follows.
pub const TRACKS: i64 = 64;
/// REAPER's bank is set to this on open unless the computer's setting says otherwise.
pub const DEFAULT_TRACKS: i64 = 16;
pub const MAX_MACHINES: usize = 4;
pub const MAX_EXPECT: usize = 16;
pub const STOP_DELAY_MAX: i64 = 3600;
pub const SILENT_MIN: i64 = 5;
pub const SILENT_MAX: i64 = 600;
pub const MARKER_MAX: usize = 60;

/// Whether Python would print `c` (`str.isprintable`): a space is, other whitespace and control and format characters are not.
fn printable(c: char) -> bool {
    if c == ' ' {
        return true;
    }
    let format = matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{feff}');
    !(c.is_control() || c.is_whitespace() || format)
}

/// Printable characters only, whitespace made one space, cut to `limit` characters; `""` when it is not text.
pub fn text(value: &Value, limit: usize) -> String {
    let Some(s) = value.as_str() else { return String::new() };
    let kept: String = s.chars().filter(|c| printable(*c)).collect();
    squeeze(&kept).chars().take(limit).collect()
}

/// A marker's name as REAPER is given it.
pub fn clean_marker(name: &str) -> String {
    text(&json!(name), MARKER_MAX)
}

fn int(value: &Value, default: i64, lo: i64, hi: i64) -> i64 {
    value.as_i64().filter(|v| (lo..=hi).contains(v)).unwrap_or(default)
}

fn is_id(s: &str) -> bool {
    (1..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

fn is_button(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// What may stand for a host: letters, digits, dots, hyphens and colons, starting and ending with a letter or digit.
pub fn is_host(s: &str) -> bool {
    let b = s.as_bytes();
    let edge = |c: u8| c.is_ascii_alphanumeric();
    let ok = |c: u8| c.is_ascii_alphanumeric() || c == b'.' || c == b'-' || c == b':';
    match b.len() {
        0 => false,
        1 => edge(b[0]),
        n if n <= 253 => edge(b[0]) && edge(b[n - 1]) && b.iter().all(|c| ok(*c)),
        _ => false,
    }
}

/// A new computer id: eight lowercase hex digits.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_owned()
}

pub fn clean_machine(m: &Value, seen: &mut Vec<String>, ports: &mut Vec<i64>) -> Option<Value> {
    let m = m.as_object()?;
    let mut id = m.get("id").and_then(Value::as_str).filter(|s| is_id(s)).unwrap_or("").to_owned();
    if id.is_empty() || seen.contains(&id) {
        id = new_id();
    }
    seen.push(id.clone());
    let host = m.get("host").and_then(Value::as_str).map(str::trim).filter(|h| is_host(h)).unwrap_or("").to_owned();
    let mut listen = int(m.get("listen_port").unwrap_or(&Value::Null), DEFAULT_LISTEN, 1024, 65535);
    while ports.contains(&listen) {
        // Each computer answers on its own port.
        listen = if listen < 65535 { listen + 1 } else { 1024 };
    }
    ports.push(listen);
    let button = |k: &str| m.get(k).and_then(Value::as_str).filter(|s| is_button(s)).unwrap_or("").to_owned();
    let mut expect: Vec<String> = Vec::new();
    for name in m.get("expect").and_then(Value::as_array).into_iter().flatten() {
        let t = text(name, 60);
        if !t.is_empty() && !expect.iter().any(|e| e.to_lowercase() == t.to_lowercase()) {
            expect.push(t);
        }
    }
    expect.truncate(MAX_EXPECT);
    let get = |k: &str| m.get(k).unwrap_or(&Value::Null).clone();
    let name = text(&get("name"), 24);
    Some(json!({
        "id": id,
        "name": if name.is_empty() { "REAPER".to_owned() } else { name },
        "host": host,
        "port": int(&get("port"), DEFAULT_PORT, 1, 65535),
        "listen_port": listen,
        "tracks": int(&get("tracks"), DEFAULT_TRACKS, 1, TRACKS),
        "follow_stream": get("follow_stream") == Value::Bool(true),
        "follow_start": get("follow_start") == Value::Bool(true),
        "follow_schedule": get("follow_schedule") == Value::Bool(true),
        "stop_delay": int(&get("stop_delay"), 60, 0, STOP_DELAY_MAX),
        "song_markers": get("song_markers") != Value::Bool(false),
        "message_markers": get("message_markers") == Value::Bool(true),
        "check_armed": get("check_armed") != Value::Bool(false),
        "expect": expect,
        "silent_s": int(&get("silent_s"), 30, 0, SILENT_MAX),
        "alert_error": button("alert_error"),
        "alert_warn": button("alert_warn"),
    }))
}

pub fn clean_settings(raw: &Value) -> Value {
    let (mut seen, mut ports) = (Vec::new(), Vec::new());
    let mut machines: Vec<Value> = raw["machines"].as_array().into_iter().flatten().take(MAX_MACHINES).filter_map(|m| clean_machine(m, &mut seen, &mut ports)).collect();
    for m in &mut machines {
        let s = m["silent_s"].as_i64().unwrap_or(0);
        if s != 0 && s < SILENT_MIN {
            m["silent_s"] = json!(SILENT_MIN);
        }
    }
    let mut out = json!({"machines": machines});
    // Only once the operator has saved it, so an install that never did keeps the block it had.
    if raw["projects"].is_object() {
        out["projects"] = crate::projects::clean(&raw["projects"]);
    }
    out
}

pub fn default_settings() -> Value {
    json!({"machines": []})
}

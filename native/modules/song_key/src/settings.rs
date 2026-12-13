//! The `song_key` block of config.json, normalised.

use serde_json::{json, Value};

/// The longest host, port name or service type kept.
const MAX_TEXT: usize = 128;
/// rtpMIDI's usual control port (the data port is the next one).
pub const RTP_PORT: u16 = 5004;

pub fn defaults() -> Value {
    clean(&Value::Null)
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").trim().chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect()
}

/// A host name or address, `""` when it could not be one.
fn host(v: &Value) -> String {
    let h = text(v);
    if h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_')) {
        h
    } else {
        String::new()
    }
}

fn int(v: &Value, lo: i64, hi: i64) -> Option<i64> {
    v.as_i64().filter(|n| (lo..=hi).contains(n))
}

pub fn clean(raw: &Value) -> Value {
    json!({
        "service_type": text(&raw["service_type"]),
        "planning_center": raw["planning_center"].as_bool().unwrap_or(true),
        "propresenter": raw["propresenter"].as_bool().unwrap_or(true),
        "osc_host": host(&raw["osc_host"]),
        "osc_port": int(&raw["osc_port"], 1, 65_535).unwrap_or(9000),
        "midi_port": text(&raw["midi_port"]),
        "rtp_host": host(&raw["rtp_host"]),
        "rtp_port": int(&raw["rtp_port"], 1, 65_534).unwrap_or(i64::from(RTP_PORT)),
        "channel": int(&raw["channel"], 1, 16).unwrap_or(1),
        "cc": int(&raw["cc"], 0, 119),
    })
}

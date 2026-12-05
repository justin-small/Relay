//! Main-bus lanes heard in a channel's remote mix (#616): what the operator saved (`feeds.py`). A feed is carried only while a remote phone listens to
//! its channel (the mixer for a channel exists only then). The audio runs Rust to Rust (`mixbus.rs`); this only says which lane goes where.

use std::collections::HashSet;

use serde_json::{json, Value};

pub const MAX_FEEDS: usize = 32;
pub const GAIN_MIN: f64 = -60.0;
pub const GAIN_MAX: f64 = 12.0;
/// The main bus's lanes, and the mixer's own limit.
pub const LANES: i64 = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feed {
    pub channel: i64,
    pub lane: i64,
    pub gain_db: f64,
}

impl Feed {
    pub fn json(&self) -> Value {
        json!({"channel": self.channel, "lane": self.lane, "gain_db": self.gain_db})
    }
}

/// As Python's `int(...)`: a whole number, a fraction cut off, or digits in a string.
fn whole(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::String(s) => s.trim().parse().ok(),
        #[allow(clippy::cast_possible_truncation)] // out of range is refused by the caller's bounds
        _ => v.as_i64().or_else(|| v.as_f64().filter(|f| f.is_finite()).map(|f| f.trunc() as i64)),
    }
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::String(s) => s.trim().parse().ok(),
        _ => v.as_f64(),
    }
}

/// A saved list made safe: whole numbers in range, one entry per channel and lane, the first one kept.
pub fn clean_list(raw: &Value) -> Vec<Feed> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in raw.as_array().map(Vec::as_slice).unwrap_or_default() {
        if !item.is_object() {
            continue;
        }
        let gain = match item.get("gain_db") {
            None => Some(0.0),
            Some(v) => number(v),
        };
        let (Some(channel), Some(lane), Some(gain)) = (item.get("channel").and_then(whole), item.get("lane").and_then(whole), gain) else { continue };
        if channel < 1 || !(1..=LANES).contains(&lane) || gain.is_nan() || out.len() >= MAX_FEEDS || !seen.insert((channel, lane)) {
            continue;
        }
        out.push(Feed { channel, lane, gain_db: (gain.clamp(GAIN_MIN, GAIN_MAX) * 10.0).round() / 10.0 });
    }
    out
}

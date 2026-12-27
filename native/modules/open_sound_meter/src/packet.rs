//! What a packet says (`listener.py`): the shape varies between Open Sound Meter releases, so the parser is tolerant. A packet is JSON (an object, or an
//! object of objects) or text of `key=value` / `key: value` pairs. A key names its own weighting and response when it can (LAF, LAS, LCF, LCS, dBA, dBC,
//! LAeq); a bare value (`spl`, `db`, `level`, `value`) takes the weighting and response chosen in the module's settings.
//!
//! Open Sound Meter's own packets (recorded from 1.5.2 in `tests/fixtures/osm-1.5.2.jsonl`) say `"api": "Open Sound Meter"`. Its remote **Server** sends
//! them to 239.255.42.42, port 49007: a `levels` message about twelve times a second, with every weighting and response in it, and others that hold no
//! level (`hello` each second, `readyRead`, `changed`).

use std::sync::OnceLock;

use regex::Regex;
use serde_json::{Map, Value};

pub const MAX_PACKET: usize = 4096;
const MAX_KEYS: usize = 64;
const MAX_DEPTH: usize = 3;
const AMBIGUOUS: [&str; 8] = ["spl", "db", "level", "value", "leq", "dbspl", "sound", "noise"];
const API: &str = "Open Sound Meter";
/// Open Sound Meter sends levels against full scale, and adds this to them to show dB SPL (its `SPL_OFFSET`). It is calibrated against the sum.
const SPL_OFFSET: f64 = 140.0;
/// The lowest level core's meters show. Digital silence is far below it, or `null` where the level is minus infinity.
const FLOOR: f64 = -20.0;
const CEILING: f64 = 200.0;

/// What a packet amounts to.
#[derive(Debug, Clone, PartialEq)]
pub enum Packet {
    /// It holds a level (`{"a_fast": ...}`).
    Reading(Map<String, Value>),
    /// One of Open Sound Meter's own messages that holds no level, such as its `hello`.
    NoLevel,
    /// Relay finds no level in it, and does not know what it is.
    Unknown,
}

/// The levels in one of Open Sound Meter's own messages: `{"message": "levels", "data": {"A": {"Fast": -35.5, "Slow": null}, ...}}`.
fn own_message(message: &Map<String, Value>) -> Packet {
    let data = message.get("data").filter(|_| message.get("message").and_then(Value::as_str) == Some("levels"));
    let mut out = Map::new();
    for (curve, time, slot) in [("A", "Fast", "a_fast"), ("A", "Slow", "a_slow"), ("C", "Fast", "c_fast"), ("C", "Slow", "c_slow")] {
        let level = match data.and_then(|d| d.get(curve)).and_then(|c| c.get(time)) {
            Some(Value::Null) => Some(FLOOR),
            Some(v) => v.as_f64().map(|full_scale| (full_scale + SPL_OFFSET).max(FLOOR)),
            None => None,
        };
        if let Some(level) = level.filter(|l| *l <= CEILING) {
            out.insert(slot.into(), Value::from(level));
        }
    }
    if out.is_empty() {
        Packet::NoLevel
    } else {
        Packet::Reading(out)
    }
}

/// What one packet says. The weighting and response are for a bare value: Open Sound Meter's own messages name theirs.
pub fn read_packet(data: &[u8], weighting: &str, response: &str) -> Packet {
    if let Ok(Value::Object(message)) = serde_json::from_slice(data) {
        if message.get("api").and_then(Value::as_str) == Some(API) {
            return own_message(&message);
        }
    }
    parse_packet(data, weighting, response).map_or(Packet::Unknown, Packet::Reading)
}

/// `(key, number)` in the order they were found. A key found twice keeps its first place and takes the last value, as a Python dict does.
type Pairs = Vec<(String, f64)>;

fn put(out: &mut Pairs, key: String, value: f64) {
    match out.iter_mut().find(|(k, _)| *k == key) {
        Some(slot) => slot.1 = value,
        None => out.push((key, value)),
    }
}

fn flatten(obj: &Value, prefix: &str, depth: usize, out: &mut Pairs) {
    if depth > MAX_DEPTH || out.len() > MAX_KEYS {
        return;
    }
    match obj {
        Value::Object(map) => {
            for (k, v) in map {
                let key = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
                flatten(v, &key, depth + 1, out);
            }
        }
        Value::Array(items) => {
            for (i, v) in items.iter().take(MAX_KEYS).enumerate() {
                flatten(v, &format!("{prefix}.{i}"), depth + 1, out);
            }
        }
        Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                put(out, prefix.to_owned(), f);
            }
        }
        _ => {}
    }
}

fn pair_pattern() -> &'static Regex {
    static PAIR: OnceLock<Regex> = OnceLock::new();
    PAIR.get_or_init(|| Regex::new(r"([A-Za-z][A-Za-z0-9_.\-]{0,40})\s*[=:]\s*(-?\d+(?:\.\d+)?)").unwrap_or_else(|_| unreachable!("a fixed pattern")))
}

fn pairs(data: &[u8]) -> Pairs {
    let text = String::from_utf8_lossy(&data[..data.len().min(MAX_PACKET)]).into_owned();
    let text = crate::settings::strip(&text);
    let mut out = Pairs::new();
    if text.is_empty() || text.starts_with(['{', '[']) {
        if let Ok(v) = serde_json::from_str::<Value>(text) {
            flatten(&v, "", 0, &mut out);
            return out;
        }
    }
    for m in pair_pattern().captures_iter(text) {
        if let Ok(n) = m[2].parse::<f64>() {
            put(&mut out, m[1].to_owned(), n);
        }
    }
    out
}

/// The reading a key stands for: `a_fast`, `a_slow`, `c_fast`, `c_slow`, `leq_a`, or `None` when it is not a level.
pub fn slot(key: &str, weighting: &str, response: &str) -> Option<String> {
    let last = key.rsplit('.').next().unwrap_or("");
    let k: String = last.to_lowercase().chars().filter(char::is_ascii_lowercase).collect();
    if matches!(k.as_str(), "laeq" | "aeq" | "leqa" | "dbaeq") {
        return Some("leq_a".into());
    }
    // (?:l|db)?(a|c)(f|s|fast|slow), the whole key.
    let rest = k.strip_prefix("db").or_else(|| k.strip_prefix('l')).unwrap_or(&k);
    for candidate in [rest, k.as_str()] {
        let mut chars = candidate.chars();
        if let (Some(w @ ('a' | 'c')), tail) = (chars.next(), chars.as_str()) {
            if matches!(tail, "f" | "s" | "fast" | "slow") {
                return Some(format!("{w}_{}", if tail.starts_with('f') { "fast" } else { "slow" }));
            }
        }
    }
    if matches!(k.as_str(), "dba" | "dbc" | "la" | "lc") {
        return Some(format!("{}_{response}", &k[k.len() - 1..]));
    }
    if AMBIGUOUS.contains(&k.as_str()) {
        return match (k.as_str(), weighting) {
            ("leq", "A") => Some("leq_a".into()),
            ("leq", _) => None,
            _ => Some(format!("{}_{response}", weighting.to_lowercase())),
        };
    }
    None
}

/// A reading from a packet that is not one of Open Sound Meter's own messages, or `None` when nothing in it is a level.
pub fn parse_packet(data: &[u8], weighting: &str, response: &str) -> Option<Map<String, Value>> {
    let mut out = Map::new();
    for (key, val) in pairs(data) {
        if let Some(slot) = slot(&key, weighting, response) {
            if (FLOOR..=CEILING).contains(&val) && !out.contains_key(&slot) {
                out.insert(slot, Value::from(val));
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

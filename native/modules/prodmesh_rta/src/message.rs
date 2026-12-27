//! What an analyser's message says (`client.py` `parse_message`): JSON, and which fields it has varies, so the parser looks (case-insensitively, at any
//! depth up to three) for the level as `spl` / `dba` / `laeq`, loudness as `lufs` / `loudness`, a signal state as `signal` / `state`, and the analyser as a
//! list of 31 numbers under `bands` / `rta` / `analyser` / `spectrum`. A real ProdMesh install (checked 2026-12-21) sends `slow_db`, `fast_db`, `leq_db`,
//! `weighting`, `bands_db` and the signal as `{"signal": {"state": "ok"}}`, ten times a second. It has two modes (both recorded from 0.8.0 in
//! `tests/fixtures/prodmesh-0.8.0.jsonl`): `acoustic` measures a room in dB SPL, and `program` measures a digital bus against full scale.

use serde_json::{Map, Value};

pub const BAND_N: usize = 31;
const SPL: [&str; 5] = ["spl", "dba", "laeq", "la", "level"];
const BANDS: [&str; 6] = ["bands", "bands_db", "rta", "analyser", "analyzer", "spectrum"];
const MAX_DEPTH: usize = 3;
const SIGNAL_MAX: usize = 20;

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    /// `a_slow` and `a_fast` (the level), and `bands`, when the message has them.
    pub reading: Map<String, Value>,
    pub lufs: Option<f64>,
    pub signal: String,
}

/// The value of the first key at this level named like one of `names`, else the first such value found in a nested object. A key that is there with a `null`
/// ends the search at that level, as it does in Python.
fn find<'a>(obj: &'a Value, names: &[&str], depth: usize) -> Option<&'a Value> {
    let map = obj.as_object().filter(|_| depth <= MAX_DEPTH)?;
    if let Some((_, v)) = map.iter().find(|(k, _)| names.iter().any(|n| k.eq_ignore_ascii_case(n))) {
        return Some(v);
    }
    map.values().find_map(|v| find(v, names, depth + 1).filter(|got| !got.is_null()))
}

fn number(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_number).and_then(serde_json::Number::as_f64)
}

/// A message, or `None` when it is not JSON, not an object, or has nothing recognisable in it.
pub fn parse_message(text: &str) -> Option<Message> {
    let obj: Value = serde_json::from_str(text).ok()?;
    if !obj.is_object() {
        return None;
    }
    // ProdMesh announces the start and end of a silence with an event. The readings around it say the same, so it is known and adds nothing.
    if obj.get("type").and_then(Value::as_str) == Some("event") {
        return Some(Message { reading: Map::new(), lufs: None, signal: String::new() });
    }
    // A program bus is measured in dBFS: neither its levels nor its spectrum is the sound in a room, which is what core's meters show.
    let program = obj.get("mode").and_then(Value::as_str).is_some_and(|m| m.eq_ignore_ascii_case("program"));
    let reading = if program { Map::new() } else { room_reading(&obj) };
    // ProdMesh's `loudness` holds its targets. What it measures over the last three seconds is `metrics.lufsS`, which is `null` in silence.
    let lufs = number(find(&obj, &["lufs", "loudness"], 0)).or_else(|| number(find(&obj, &["lufsS"], 0)));
    let signal: String = find(&obj, &["signal", "state", "signalstate"], 0)
        .and_then(|v| v.as_str().or_else(|| v.get("state").and_then(Value::as_str)))
        .map_or_default(|s| s.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-')).take(SIGNAL_MAX).collect());
    if reading.is_empty() && lufs.is_none() && signal.is_empty() {
        return None;
    }
    Some(Message { reading, lufs, signal })
}

/// The level and the spectrum in a message about a room.
fn room_reading(obj: &Value) -> Map<String, Value> {
    let mut reading = Map::new();
    if let Some(spl) = number(find(obj, &SPL, 0)) {
        reading.insert("a_slow".into(), Value::from(spl));
        reading.insert("a_fast".into(), Value::from(spl));
    } else if find(obj, &["weighting"], 0).and_then(Value::as_str).is_none_or(|w| w.eq_ignore_ascii_case("a")) {
        // ProdMesh's own fields are in whatever weighting it is set to; only A-weighted ones are dBA.
        for (key, name) in [("a_slow", "slow_db"), ("a_fast", "fast_db"), ("leq_a", "leq_db")] {
            if let Some(v) = number(find(obj, &[name], 0)) {
                reading.insert(key.into(), Value::from(v));
            }
        }
    }
    if let Some(bands) = find(obj, &BANDS, 0).and_then(Value::as_array).filter(|b| b.len() == BAND_N) {
        let all: Option<Vec<f64>> = bands.iter().map(|b| number(Some(b))).collect();
        if let Some(all) = all {
            reading.insert("bands".into(), Value::from(all));
        }
    }
    reading
}

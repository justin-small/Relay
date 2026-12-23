//! The settings (`service.py` `clean_settings` and `validate`): receivers, manual mics and packs, the positions they are tied to, and the two thresholds. Read from
//! `config.json` unchanged.

use std::sync::OnceLock;

use regex::Regex;
use relay_core::caps::{parse_item, Directory};
use serde_json::{json, Map, Value};

use crate::shure::DEFAULT_PORT;

pub const MAX_RECEIVERS: usize = 16;
pub const MAX_MANUAL: usize = 64;
pub const MOST_NOTIFY: usize = 16;
pub const KINDS: [&str; 2] = ["mic", "iem"];
pub const LOW_BATTERY: i64 = 20;
pub const WEAK_RF_DBM: i64 = -85;

pub fn defaults() -> Value {
    json!({"receivers": [], "manual": [], "assign": {}, "button": "", "notify": [], "low_battery": LOW_BATTERY, "weak_rf_dbm": WEAK_RF_DBM})
}

/// A setting the operator typed is wrong: `message` is a fixed sentence for the page.
#[derive(Debug, PartialEq, Eq)]
pub struct Invalid(pub &'static str);

/// Python's `str.isspace`: Unicode white space and the four separators `\x1c`..`\x1f` that Rust's leave out.
fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Python's `str.strip()`.
pub fn strip(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// `_text`: the words of a string joined by single spaces and cut to `limit` characters; `""` for anything that is not a string.
/// A cut that lands after a space drops it, so cleaning twice is cleaning once.
pub fn text(value: Option<&Value>, limit: usize) -> String {
    match value.and_then(Value::as_str) {
        Some(s) => {
            let mut out: String = s.split(is_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ").chars().take(limit).collect();
            out.truncate(out.trim_end_matches(is_space).len());
            out
        }
        None => String::new(),
    }
}

/// `_int`: a whole number within `lo..=hi`, else `default` (a float, a bool or a string is not one).
fn int(value: Option<&Value>, lo: i64, hi: i64, default: i64) -> i64 {
    match value {
        Some(Value::Number(n)) => n.as_i64().filter(|v| (lo..=hi).contains(v)).unwrap_or(default),
        _ => default,
    }
}

fn host_ok(host: &str) -> bool {
    static HOST: OnceLock<Regex> = OnceLock::new();
    HOST.get_or_init(|| Regex::new(r"^[A-Za-z0-9](?:[A-Za-z0-9.\-]{0,251}[A-Za-z0-9])?$").unwrap_or_else(|_| unreachable!("a fixed pattern"))).is_match(host)
}

fn id_ok(id: &str) -> bool {
    (1..=12).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

fn list<'a>(raw: &'a Value, key: &str) -> &'a [Value] {
    raw.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn clean_assign(raw: Option<&Value>) -> Value {
    let mut out = Map::new();
    for (key, v) in raw.and_then(Value::as_object).into_iter().flatten() {
        if let Some(reference) = v.get("position_ref").and_then(Value::as_str).filter(|r| parse_item(r).is_some()) {
            out.insert(key.clone(), json!({"position_ref": reference, "position_name": text(v.get("position_name"), 80)}));
        }
    }
    Value::Object(out)
}

pub fn clean_settings(raw: &Value) -> Value {
    let mut receivers: Vec<Value> = Vec::new();
    for r in list(raw, "receivers") {
        if !r.is_object() || receivers.len() >= MAX_RECEIVERS {
            continue;
        }
        let id = r.get("id").and_then(Value::as_str).unwrap_or("");
        let host = r.get("host").and_then(Value::as_str).map_or("", strip);
        if !id_ok(id) || receivers.iter().any(|x| x["id"] == id) || !host_ok(host) {
            continue;
        }
        let name = text(r.get("name"), 40);
        receivers.push(json!({"id": id, "name": if name.is_empty() { host.to_owned() } else { name }, "host": host,
                              "port": int(r.get("port"), 1, 65535, DEFAULT_PORT), "channels": int(r.get("channels"), 1, 4, 4)}));
    }
    let mut manual: Vec<Value> = Vec::new();
    for m in list(raw, "manual") {
        if !m.is_object() || manual.len() >= MAX_MANUAL {
            continue;
        }
        let id = m.get("id").and_then(Value::as_str).unwrap_or("");
        let name = text(m.get("name"), 40);
        if !id_ok(id) || manual.iter().any(|x| x["id"] == id) || name.is_empty() {
            continue;
        }
        let kind = m.get("kind").and_then(Value::as_str).filter(|k| KINDS.contains(k)).unwrap_or("mic");
        manual.push(json!({"id": id, "name": name, "kind": kind}));
    }
    let button: String = raw.get("button").and_then(Value::as_str).map_or("", strip).chars().take(40).collect();
    let notify: Vec<i64> = list(raw, "notify").iter().filter_map(Value::as_i64).filter(|u| *u > 0).take(MOST_NOTIFY).collect();
    json!({"receivers": receivers, "manual": manual, "assign": clean_assign(raw.get("assign")), "button": button, "notify": notify,
           "low_battery": int(raw.get("low_battery"), 1, 99, LOW_BATTERY), "weak_rf_dbm": int(raw.get("weak_rf_dbm"), -120, -20, WEAK_RF_DBM)})
}

/// Python's truthiness of a JSON value (`x or []`): what is empty, zero, false or null is skipped.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// The settings an admin sent, checked strictly (cleaning alone would drop a mistake silently). A position is checked against `directory` and
/// its name saved as the directory spells it.
pub fn validate(raw: &Value, directory: Option<&dyn Directory>) -> Result<Value, Invalid> {
    if !raw.is_object() {
        return Err(Invalid("Send the settings as an object."));
    }
    let mut raw = raw.clone();
    if raw.get("receivers").is_some_and(truthy) {
        let ok = raw["receivers"].as_array().is_some_and(|rs| rs.iter().all(|r| r.get("host").and_then(Value::as_str).is_some_and(|h| host_ok(strip(h)))));
        if !ok {
            return Err(Invalid("A receiver needs an address: its IP address or name."));
        }
    }
    if raw.get("manual").is_some_and(truthy) {
        let ok = raw["manual"].as_array().is_some_and(|ms| ms.iter().all(|m| m.is_object() && !text(m.get("name"), 40).is_empty()));
        if !ok {
            return Err(Invalid("Give each manual mic or pack a name."));
        }
    }
    if let Some(assign) = raw.get_mut("assign").and_then(Value::as_object_mut) {
        for (_, v) in assign.iter_mut() {
            let Some(reference) = v.get("position_ref").filter(|r| truthy(r)).cloned() else { continue };
            let found = reference.as_str().and_then(|r| directory.and_then(|d| d.item(r)));
            let Some(found) = found else { return Err(Invalid("Choose the position from the list.")) };
            v["position_name"] = json!(found.name);
        }
    }
    Ok(clean_settings(&raw))
}

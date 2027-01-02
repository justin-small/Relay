//! The settings (`service.py` `clean_settings`): the desks (up to eight), the watchdog, its saved baselines, the patches read from show files and how mic
//! names are written. Read from `config.json` unchanged.

use serde_json::{json, Map, Value};

use crate::models::{has_strip, model};
use crate::showfile;

pub const MAX_DESKS: usize = 8;
pub const NAME_MAX: usize = 40;
pub const MAX_WATCHED: usize = 64;

pub fn defaults() -> Value {
    json!({"desks": [], "watchdog": {"on": false, "user_id": 0, "names": true, "scene": true, "mutes": []}, "baselines": {}, "patches": {}, "names": {"style": "first"}})
}

/// Python's `str.strip()`: Unicode white space, and the four separators `\x1c`..`\x1f` Rust's `trim` leaves.
pub fn strip(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

fn host(v: &Value) -> String {
    let h = v.as_str().map_or("", strip);
    if (1..=253).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':')) { h.to_owned() } else { String::new() }
}

/// Python's `int(v)` on a JSON value; `None` where it would raise.
fn to_int(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => n.as_i64().or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok())).or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64)),
        Value::String(s) => strip(s).replace('_', "").parse().ok(),
        _ => None,
    }
}

fn int_in(v: &Value, lo: i64, hi: i64, default: i64) -> i64 {
    to_int(v).filter(|n| (lo..=hi).contains(n)).unwrap_or(default)
}

pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn valid_id(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=24).contains(&b.len()) && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) && b[1..].iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// One desk as saved, or `None` for a model Relay does not know. `n` is its place in the list (from 1), the id it gets when it has none.
pub fn clean_desk(raw: &Value, n: usize) -> Option<Value> {
    let obj = raw.as_object()?;
    let m = model(obj.get("model")?.as_str()?)?;
    let id = obj.get("id").and_then(Value::as_str).filter(|i| valid_id(i)).map_or_else(|| format!("desk{n}"), str::to_owned);
    let name: String = obj.get("name").and_then(Value::as_str).map_or_default(|s| strip(s).chars().take(NAME_MAX).collect());
    Some(json!({
        "id": id,
        "name": if name.is_empty() { m.label.to_owned() } else { name },
        "model": m.id,
        "host": host(obj.get("host").unwrap_or(&Value::Null)),
        "port": int_in(obj.get("port").unwrap_or(&Value::Null), 0, 65535, 0),
        // An Avantis leaves the factory on channels 12 to 16; on the wrong one it connects and says nothing.
        "midi_channel": int_in(obj.get("midi_channel").unwrap_or(&Value::Null), 1, m.midi_channels().max(12), if m.id == "avantis" { 12 } else { 1 }),
        "ahnet": obj.get("ahnet").is_some_and(truthy) && m.id == "avantis",
        "scene_names": int_in(obj.get("scene_names").unwrap_or(&Value::Null), 0, 500, 0),
    }))
}

fn strip_ref(v: &Value, desks: &Map<String, Value>) -> Option<String> {
    let (did, key) = v.as_str()?.split_once(':')?;
    let m = model(desks.get(did)?["model"].as_str()?)?;
    has_strip(m, key).then(|| v.as_str().unwrap_or("").to_owned())
}

fn is_int(v: &Value) -> bool {
    matches!(v, Value::Number(n) if n.is_i64() || n.is_u64())
}

pub fn clean_settings(raw: &Value) -> Value {
    let empty = Value::Object(Map::new());
    let raw = if raw.is_object() { raw } else { &empty };
    let mut desks: Vec<Value> = Vec::new();
    for (i, d) in raw["desks"].as_array().into_iter().flatten().enumerate() {
        if let Some(c) = clean_desk(d, i + 1) {
            if !desks.iter().any(|x| x["id"] == c["id"]) && desks.len() < MAX_DESKS {
                desks.push(c);
            }
        }
    }
    let by_id: Map<String, Value> = desks.iter().map(|d| (d["id"].as_str().unwrap_or("").to_owned(), d.clone())).collect();
    let w = if raw["watchdog"].is_object() { &raw["watchdog"] } else { &empty };
    let mut mutes: Vec<String> = Vec::new();
    for m in w["mutes"].as_array().into_iter().flatten() {
        if let Some(r) = strip_ref(m, &by_id) {
            if !mutes.contains(&r) && mutes.len() < MAX_WATCHED {
                mutes.push(r);
            }
        }
    }
    let watchdog = json!({"on": truthy(&w["on"]), "user_id": int_in(&w["user_id"], 0, 1_000_000_000, 0), "names": w["names"] != json!(false), "scene": w["scene"] != json!(false), "mutes": mutes});
    let mut baselines = Map::new();
    for (did, b) in raw["baselines"].as_object().into_iter().flatten() {
        let (Some(d), true) = (by_id.get(did), b.is_object()) else { continue };
        let Some(m) = d["model"].as_str().and_then(model) else { continue };
        let mut names = Map::new();
        for (k, v) in b["names"].as_object().into_iter().flatten() {
            if let (true, Some(t)) = (has_strip(m, k), v.as_str()) {
                names.insert(k.clone(), json!(t.chars().take(64).collect::<String>()));
            }
        }
        let mut mutes = Map::new();
        for (k, v) in b["mutes"].as_object().into_iter().flatten() {
            if let (true, Some(t)) = (has_strip(m, k), v.as_bool()) {
                mutes.insert(k.clone(), json!(t));
            }
        }
        let scene = if is_int(&b["scene"]) { b["scene"].clone() } else { Value::Null };
        let saved = if matches!(b["saved_at"], Value::Number(_)) { b["saved_at"].clone() } else { json!(0) };
        baselines.insert(did.clone(), json!({"names": names, "mutes": mutes, "scene": scene, "saved_at": saved}));
    }
    let mut patches = Map::new();
    for (did, v) in raw["patches"].as_object().into_iter().flatten() {
        let ok = by_id.get(did).and_then(|d| d["model"].as_str()).is_some_and(|m| showfile::MODELS.contains(&m));
        if let (true, Some(c)) = (ok, showfile::clean_patch(v)) {
            patches.insert(did.clone(), c);
        }
    }
    let style = raw["names"]["style"].as_str().filter(|s| matches!(*s, "first" | "full" | "last")).unwrap_or("first");
    let mut out = json!({"desks": desks, "watchdog": watchdog, "baselines": baselines, "patches": patches, "names": {"style": style}});
    // The touch panels paired with a desk (#1276). Absent until one is, so an older file reads as it was.
    let panels = crate::pairing::clean(&raw["panels"], &by_id);
    if !panels.is_empty() {
        out["panels"] = Value::Object(panels);
    }
    out
}

/// What a browser or a network snapshot may hold: everything but the paired panels. A pairing that was taken back must not return with an
/// older snapshot.
pub fn public(s: &Value) -> Value {
    let mut out = s.clone();
    if let Some(o) = out.as_object_mut() {
        o.remove("panels");
    }
    out
}

/// A new desk's id: `d` and seven characters of a UUID.
pub fn new_id() -> String {
    format!("d{}", &uuid::Uuid::new_v4().simple().to_string()[..7])
}

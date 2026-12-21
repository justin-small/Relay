//! What Python rewrote in an older config.json each time it loaded it (`app/config.py`), done once to the file (#664): an
//! old install's saved audio input becomes a bus lane (#599), an old `blocklist` array becomes the blocklist file, and a
//! flat schedule (v2.0) becomes a named one that still starts the captions. Run at start-up and after an import. The old
//! keys are removed, so a second run changes nothing.

use std::path::Path;

use relay_core::schedules;
use serde_json::{json, Map, Value};

const WINDOW_KEYS: [&str; 6] = ["repeat", "days", "start_date", "end_date", "start_time", "stop_time"];
const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

const INPUT_KEYS: [&str; 3] = ["audio_source", "audio_device", "input_channel"];

fn blocklist_target(config: &Path, cfg: &Value) -> std::path::PathBuf {
    let set = std::env::var("RELAY_BLOCKLIST").ok().filter(|v| !v.is_empty());
    let name = set.or_else(|| cfg["blocklist_file"].as_str().filter(|v| !v.is_empty()).map(str::to_owned)).unwrap_or_else(|| "blocklist.txt".into());
    // An absolute name replaces the folder.
    config.parent().map_or_default(Path::to_path_buf).join(name)
}

/// The name a flat schedule saved without one gets (`app/schedules.py` `_legacy_name`).
fn flat_name(item: &Map<String, Value>) -> String {
    let mut days: Vec<usize> = item.get("days").and_then(Value::as_array).into_iter().flatten().filter_map(|d| usize::try_from(d.as_u64()?).ok()).collect();
    days.sort_unstable();
    let names: Vec<&str> = days.iter().filter_map(|d| DAYS.get(*d).copied()).collect();
    if names.is_empty() || item.get("repeat").and_then(Value::as_str) == Some("once") {
        "One-time schedule".to_owned()
    } else {
        format!("Every {}", names.join(", "))
    }
}

/// A v2.0 schedule (one time range and a zone of its own) as a named schedule with one window.
fn named(item: &Map<String, Value>) -> Value {
    let mut out: Map<String, Value> = item.iter().filter(|(k, _)| *k != "timezone" && !WINDOW_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    if out.get("name").and_then(Value::as_str).is_none_or(|n| n.trim().is_empty()) {
        out.insert("name".into(), json!(flat_name(item)));
    }
    let window: Map<String, Value> = WINDOW_KEYS.iter().filter_map(|k| item.get(*k).map(|v| ((*k).to_owned(), v.clone()))).collect();
    out.insert("windows".into(), json!([window]));
    let out = Value::Object(out);
    let id = out["id"].as_str().map(str::to_owned);
    // One the check refuses is kept as converted, so the operator can see and mend it rather than lose it.
    schedules::validate(&out, id.as_deref(), || id.clone().unwrap_or_default()).unwrap_or(out)
}

/// Carry v2.0's schedules forward: named, on the one Relay time zone (the first one's), and all of them starting the captions,
/// as v2.0 did. Whether anything was flat.
fn schedules_forward(cfg: &mut Value) -> bool {
    let Some(items) = cfg.get_mut("schedules").and_then(Value::as_array_mut) else { return false };
    let mut zone = None;
    let mut converted = Vec::new();
    for item in items.iter_mut() {
        let Some(object) = item.as_object().filter(|o| !o.contains_key("windows") && o.contains_key("start_time")) else { continue };
        zone = zone.or_else(|| object.get("timezone").and_then(Value::as_str).filter(|z| schedules::clean_zone(z) == *z).map(str::to_owned));
        *item = named(object);
        converted.extend(item["id"].as_str().map(|id| json!(format!("{}{id}", schedules::REF_PREFIX))));
    }
    if converted.is_empty() {
        return false;
    }
    if let (Some(zone), Some(object)) = (zone, cfg.as_object_mut()) {
        if object.get("timezone").and_then(Value::as_str).is_none_or(str::is_empty) {
            object.insert("timezone".into(), json!(zone));
        }
    }
    if let Some(object) = cfg.as_object_mut() {
        object.entry("engine_schedules").or_insert(Value::Array(converted));
    }
    true
}

/// Rewrite `config` if it still holds an old key. A file that is missing or not a JSON object is left for the loader to refuse.
pub fn config(config: &Path) -> Result<(), String> {
    let Ok(text) = std::fs::read_to_string(config) else { return Ok(()) };
    let Ok(mut cfg) = serde_json::from_str::<Value>(&text) else { return Ok(()) };
    if !cfg.is_object() {
        return Ok(());
    }
    let mut changed = schedules_forward(&mut cfg);
    let terms: Vec<String> = cfg["blocklist"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_owned)).collect();
    if !terms.is_empty() {
        let target = blocklist_target(config, &cfg);
        if !target.exists() {
            relay_captions::redact::write_blocklist_file(&target, &terms).map_err(|e| format!("the old blocklist could not be written: {e}"))?;
        }
    }
    if INPUT_KEYS.iter().any(|k| cfg.get(k).is_some()) {
        relay_audio::normalize::migrate_legacy_input(&mut cfg);
        changed = true;
    }
    if let Some(object) = cfg.as_object_mut() {
        changed |= object.remove("blocklist").is_some();
        for key in INPUT_KEYS {
            object.remove(key);
        }
    }
    if !changed {
        return Ok(());
    }
    let text = serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
    relay_config::private::write_private(config, &relay_core::config::temp_path(config), &text).map_err(|e| format!("config.json could not be rewritten: {e}"))
}

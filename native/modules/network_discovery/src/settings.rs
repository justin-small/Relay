//! What is searched and how often, and what was found (kept across restarts). The community string is sealed on disk and
//! never sent to a browser.

use serde_json::{json, Value};

use crate::{found, scope};

pub const MOST_RANGES: usize = 8;

/// `ranges` are asked over SNMP on a timer. `scan_ranges` are looked at only when someone presses Find devices, besides the
/// networks this computer is on.
pub fn defaults() -> Value {
    json!({"ranges": [], "community": "", "every_min": 30, "scan_ranges": [], "found": []})
}

fn ranges(raw: &Value) -> Vec<&str> {
    raw.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::trim).filter(|r| scope::range(r).is_some()).take(MOST_RANGES).collect()
}

pub fn clean(raw: &Value) -> Value {
    let community: String = raw["community"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(64).collect();
    // Written only by a search, and every field was bounded then.
    let kept: Vec<Value> = raw["found"].as_array().into_iter().flatten().filter(|d| d.is_object()).take(found::MOST).cloned().collect();
    json!({"ranges": ranges(&raw["ranges"]), "community": community, "every_min": raw["every_min"].as_u64().map_or(30, |n| n.clamp(5, 1440)),
           "scan_ranges": ranges(&raw["scan_ranges"]), "found": kept})
}

/// What the general settings views show: not the list of devices, which has its own page.
pub fn public(stored: &Value) -> Value {
    let mut out = clean(stored);
    if let Some(map) = out.as_object_mut() {
        map.remove("found");
    }
    out
}

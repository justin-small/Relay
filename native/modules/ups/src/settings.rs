//! Which UPSs are watched and how. The community string is sealed on disk and never sent to a browser.

use serde_json::{json, Value};

pub const MOST_UNITS: usize = 16;

pub fn defaults() -> Value {
    json!({"units": [], "community": "", "interval_s": 15, "low_pct": 30, "button": "Power"})
}

/// A name or address Relay can look up: letters, digits, dots and hyphens.
pub fn good_host(host: &str) -> bool {
    !host.is_empty() && host.len() <= 253 && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

fn text(v: &Value, most: usize) -> String {
    v.as_str().map_or_else(String::new, |s| s.trim().chars().filter(|c| !c.is_control()).take(most).collect())
}

fn within(v: &Value, low: i64, high: i64, or: i64) -> i64 {
    v.as_i64().map_or(or, |n| n.clamp(low, high))
}

pub fn clean(raw: &Value) -> Value {
    let units: Vec<Value> = raw["units"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| {
            let host = text(&u["host"], 253);
            let name = text(&u["name"], 60);
            let port = u["port"].as_u64().filter(|p| (1..=65535).contains(p)).unwrap_or(161);
            good_host(&host).then(|| json!({"name": if name.is_empty() { host.clone() } else { name }, "host": host, "port": port}))
        })
        .take(MOST_UNITS)
        .collect();
    let button = text(&raw["button"], 40);
    json!({
        "units": units,
        "community": text(&raw["community"], 64),
        "interval_s": within(&raw["interval_s"], 5, 300, 15),
        "low_pct": within(&raw["low_pct"], 5, 95, 30),
        "button": if raw["button"].is_string() { button } else { "Power".to_owned() },
    })
}

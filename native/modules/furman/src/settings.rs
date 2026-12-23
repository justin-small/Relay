//! The module's saved settings: which saved connection the chain is on, how often to ask, and the alert button.

use serde_json::{json, Value};

pub const EVERY_S: u64 = 10;

pub fn defaults() -> Value {
    json!({"connection": 0, "interval_s": EVERY_S, "button": ""})
}

pub fn clean(raw: &Value) -> Value {
    let connection = raw["connection"].as_i64().filter(|n| *n > 0).unwrap_or(0);
    let every = raw["interval_s"].as_u64().unwrap_or(EVERY_S).clamp(5, 120);
    let button: String = raw["button"].as_str().unwrap_or("").trim().chars().filter(|c| !c.is_control()).take(60).collect();
    json!({"connection": connection, "interval_s": every, "button": button})
}

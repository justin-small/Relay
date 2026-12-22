//! How often Relay asks Live, and whether a change of marker goes in the log. Nothing here is secret.

use serde_json::{json, Value};

pub fn defaults() -> Value {
    json!({"poll_s": 2, "announce": true})
}

pub fn clean(raw: &Value) -> Value {
    json!({
        "poll_s": raw["poll_s"].as_i64().map_or(2, |n| n.clamp(1, 30)),
        "announce": raw["announce"].as_bool().unwrap_or(true),
    })
}

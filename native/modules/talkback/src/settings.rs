//! The settings (`service.py` `clean_settings`): a bus lane (0 is none), a backend (`""` follows the captions') and a source language (`""` follows the
//! captions'). Read from `config.json` unchanged.

use relay_core::languages;
use serde_json::{json, Value};

/// The bus has 32 lanes.
pub const MAX_LANES: i64 = 32;
const MAX_BACKEND: usize = 40;

pub fn defaults() -> Value {
    json!({"lane": 0, "backend": "", "source_language": ""})
}

/// A backend id as saved: trimmed, lower case, at most 40 characters, and trimmed again because the cut can land after a space. Cleaning what is already
/// clean changes nothing. (Python's `strip()` also took `\x1c`..`\x1f`, which no backend id has; they are not trimmed now.)
fn clean_backend(raw: &str) -> String {
    let cut: String = raw.trim().to_lowercase().chars().take(MAX_BACKEND).collect();
    cut.trim().to_owned()
}

pub fn clean_settings(raw: &Value) -> Value {
    let lane = match raw.get("lane") {
        Some(Value::Number(n)) => n.as_i64().filter(|l| (1..=MAX_LANES).contains(l)).unwrap_or(0),
        _ => 0,
    };
    let backend: String = raw.get("backend").and_then(Value::as_str).map_or_default(clean_backend);
    let language = raw.get("source_language").and_then(Value::as_str).filter(|l| languages::is_source(l)).unwrap_or("");
    json!({"lane": lane, "backend": backend, "source_language": language})
}

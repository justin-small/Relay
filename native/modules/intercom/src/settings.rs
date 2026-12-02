//! The module's settings (`__init__.clean`, `watchdog.clean_thresholds`): the media server's path and address, how long the log is kept and the
//! watchdog's thresholds. Anything missing, mistyped or out of range goes back to its default.

use serde_json::{json, Map, Value};

pub const KEY: &str = "intercom";
pub const LOG_DAYS: i64 = 30;

/// key, default, low, high: every threshold is a module setting with the issue's default (#276).
pub const THRESHOLDS: [(&str, f64, f64, f64); 14] = [
    ("lag_warn_ms", 50.0, 5.0, 5000.0),
    ("lag_error_ms", 250.0, 10.0, 10000.0),
    ("lag_error_s", 15.0, 1.0, 300.0),
    ("rss_warn_mb", 1024.0, 64.0, 65536.0),
    ("db_write_warn_ms", 50.0, 1.0, 5000.0),
    ("wal_warn_mb", 64.0, 1.0, 4096.0),
    ("backup_warn_h", 26.0, 1.0, 720.0),
    ("bridge_error_s", 120.0, 10.0, 3600.0),
    ("loss_warn_pct", 2.0, 0.1, 100.0),
    ("loss_error_pct", 5.0, 0.1, 100.0),
    ("jitter_warn_ms", 30.0, 1.0, 1000.0),
    ("jitter_error_ms", 60.0, 1.0, 1000.0),
    ("latency_warn_ms", 150.0, 10.0, 5000.0),
    ("grant_warn_ms", 100.0, 5.0, 5000.0),
];

/// A whole number stays one (`50`), anything else is a float (`0.5`).
fn number(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 9e15 { json!(v as i64) } else { json!(v) }
}

/// The saved thresholds with anything missing, mistyped or out of range put back to its default.
pub fn clean_thresholds(raw: &Value) -> Value {
    let mut out = Map::new();
    for (key, default, low, high) in THRESHOLDS {
        let v = raw.get(key).filter(|v| v.is_number()).and_then(Value::as_f64).filter(|v| (low..=high).contains(v));
        out.insert(key.to_owned(), number(v.unwrap_or(default)));
    }
    Value::Object(out)
}

pub fn defaults() -> Value {
    json!({"binary_path": "", "node_ip": "", "log_days": LOG_DAYS, "thresholds": {}})
}

fn text(v: &Value, limit: usize) -> String {
    v.as_str().map(|s| s.trim().chars().take(limit).collect()).unwrap_or_default()
}

pub fn clean(raw: &Value) -> Value {
    let days = raw.get("log_days").filter(|v| v.is_i64() || v.is_u64()).and_then(Value::as_i64).filter(|d| (1..=365).contains(d)).unwrap_or(LOG_DAYS);
    json!({"binary_path": text(raw.get("binary_path").unwrap_or(&Value::Null), 500), "node_ip": text(raw.get("node_ip").unwrap_or(&Value::Null), 64),
           "log_days": days, "thresholds": clean_thresholds(raw.get("thresholds").unwrap_or(&Value::Null))})
}

/// How many days of the log to keep, from the saved settings.
pub fn log_days(settings: &Value) -> i64 {
    clean(settings).get("log_days").and_then(Value::as_i64).unwrap_or(LOG_DAYS)
}

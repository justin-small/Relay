//! The Boards widget (#362): the roster's live levels, read only, for a crew board or a signage screen showing one. A board
//! may be public, so it says each mic's name, level and status and nothing else.

use serde_json::{json, Map, Value};

pub const WIDGET: &str = "rf_monitor.levels";
/// Cells in a bar, and the level over the floor that fills it (the admin page's meters stop at the same).
const CELLS: f32 = 10.0;
const FULL_DB: f32 = 60.0;

pub fn definitions() -> Vec<Value> {
    vec![json!({"type": WIDGET, "name": "Wireless mic levels", "group": "RF monitor", "kind": "lines", "w": 4, "h": 3, "style": {"label": "Mics"},
        "fields": [{"key": "_", "type": "note", "label": "Each mic on the RF monitor's roster, live: its name, level and status."}]})]
}

fn line(name: &str, over: Option<f32>, status: &str) -> String {
    let full = over.map_or(0, |o| (o.clamp(0.0, FULL_DB) / FULL_DB * CELLS).round() as usize);
    let word = match status {
        "on" => "on air",
        "dropout" => "DROPOUT",
        "nosignal" => "no reading",
        other => other,
    };
    let short: String = name.chars().take(14).collect();
    format!("{short:<14} {}{} {word}", "▮".repeat(full), "▯".repeat((CELLS as usize).saturating_sub(full)))
}

/// What each level item on a board shows now: `{item id: {"lines"}}`. `mics` is `Service::meters`.
pub fn data(items: &[Value], mics: &[(String, Option<f32>, &str)]) -> Value {
    let mut lines: Vec<String> = mics.iter().map(|(name, over, status)| line(name, *over, status)).collect();
    if lines.is_empty() {
        lines.push("No mic is watched".to_owned());
    }
    let mut out = Map::new();
    for item in items.iter().filter(|i| i["type"] == WIDGET) {
        out.insert(item["id"].as_str().unwrap_or("").to_owned(), json!({"lines": lines}));
    }
    Value::Object(out)
}

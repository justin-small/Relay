//! Shared keyword alerts as the rest of Relay picks them (#883): the cues a schedule or the rundown can choose, and the board widget that shows when one was
//! last heard. Only the alert's name, the lane and the time leave here, since a board or a screen may be seen by anyone: never the words that were said.

use serde_json::{json, Value};

use crate::alerts::Alert;
use crate::KEY;

/// The board widget's type.
pub const WIDGET: &str = "talkback.heard";

fn cue_id(alert_id: &str) -> String {
    format!("{KEY}:{alert_id}")
}

/// The alerts that are on and shared.
fn shared(alerts: &[Alert]) -> impl Iterator<Item = &Alert> {
    alerts.iter().filter(|a| a.enabled && a.share)
}

/// What can be picked.
pub fn offered(alerts: &[Alert]) -> Vec<Value> {
    shared(alerts).map(|a| json!({"id": cue_id(&a.id), "name": format!("Talkback keyword: {}", a.name)})).collect()
}

/// The cue of a hit as [`crate::outward::payload`] gives it.
pub fn heard(hit: &Value) -> Value {
    json!({"id": cue_id(hit["alert_id"].as_str().unwrap_or_default()), "name": hit["alert"], "where": hit["lane"], "at": hit["at"]})
}

pub fn widgets(alerts: &[Alert]) -> Vec<Value> {
    let options: Vec<Value> = shared(alerts).map(|a| json!([a.id, a.name])).collect();
    vec![json!({"type": WIDGET, "name": "Keyword heard", "group": "Talkback", "kind": "lines", "w": 3, "h": 2, "style": {"label": "Heard"},
        "fields": [{"key": "alert", "label": "Keyword alert (only shared ones are listed)", "type": "select", "options": options, "open": true}]})]
}

fn ago(seconds: f64) -> String {
    match seconds {
        s if s < 60.0 => "just now".to_owned(),
        s if s < 3600.0 => format!("{:.0} min ago", (s / 60.0).floor()),
        s => format!("{:.0} h ago", (s / 3600.0).floor()),
    }
}

/// What each keyword widget shows: `{item id: {"lines": [...]}}`. `hits` are the shared ones, oldest first.
pub fn board_data(items: &[Value], alerts: &[Alert], hits: &[Value], now: f64) -> Value {
    let mut out = serde_json::Map::new();
    for item in items.iter().filter(|i| i["type"] == WIDGET) {
        let Some(id) = item["id"].as_str() else { continue };
        let picked = item["props"]["alert"].as_str().unwrap_or_default();
        let lines = match shared(alerts).find(|a| a.id == picked) {
            None => vec!["Pick a shared keyword alert".to_owned()],
            Some(alert) => match hits.iter().rev().find(|h| h["alert_id"] == picked) {
                None => vec![alert.name.clone(), "Not heard yet".to_owned()],
                Some(hit) => vec![alert.name.clone(), format!("{} · {}", hit["lane"].as_str().unwrap_or_default(),ago(now - hit["at"].as_f64().unwrap_or(now)))],
            },
        };
        out.insert(id.to_owned(), json!({"lines": lines}));
    }
    Value::Object(out)
}

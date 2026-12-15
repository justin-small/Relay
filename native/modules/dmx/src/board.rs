//! The board button: house lights, blackout, a snapshot or release. A recall asks for a second tap (`confirm`), and core checks `dmx.control`.

use relay_core::caps::Pressing;
use serde_json::{json, Value};

use crate::routes::{recall_as, release_as, Ctx};
use crate::service::Service;

pub const WIDGET: &str = "dmx.button";

pub fn widgets(service: &Service) -> Vec<Value> {
    let settings = service.settings();
    let mut options = vec![json!(["house", "House lights"]), json!(["blackout", "Blackout"]), json!(["release", "Release to the console"])];
    options.extend(settings["snapshots"].as_array().into_iter().flatten().map(|s| json!([s["id"], s["name"]])));
    let style = |bg: &str, label: &str| json!({"shape": "rounded", "bg": bg, "pressed": "#3b5bdb", "label": label});
    let presets: Vec<Value> = [("house", "House lights", "#92400e"), ("blackout", "Blackout", "#7f1d1d"), ("release", "Release lights", "#374151")]
        .iter()
        .map(|(action, label, bg)| json!({"name": label, "props": {"action": action}, "style": style(bg, label)}))
        .collect();
    vec![json!({"type": WIDGET, "name": "DMX look", "group": "DMX", "kind": "button", "w": 2, "h": 1, "style": style("#374151", "DMX look"),
        "press_permission": "dmx.control", "confirm": "Tap again to change the lights.",
        "fields": [{"key": "action", "label": "Does", "type": "select", "options": options}],
        "presets": presets})]
}

/// Lit while the button's look is being sent.
pub fn data(service: &Service, items: &[Value]) -> Value {
    let sending = service.sending();
    Value::Object(items.iter().map(|i| (i["id"].as_str().unwrap_or("").to_owned(), json!({"lit": sending.as_deref().is_some_and(|s| i["props"]["action"] == s)}))).collect())
}

pub async fn press(c: &Ctx, p: Pressing) -> Value {
    match p.item["props"]["action"].as_str().unwrap_or("") {
        "" => json!({"ok": false, "error": "Choose what this button does."}),
        "release" => {
            release_as(c, Some(&p.parts)).await;
            json!({"ok": true})
        }
        what => match recall_as(c, Some(&p.parts), what).await {
            Ok(_) => json!({"ok": true}),
            Err(why) => json!({"ok": false, "error": why}),
        },
    }
}

//! The Boards widget and the signage source. The widget plays a camera for people signed in on this network. Signage screens need no
//! sign-in, so only a camera whose share link is on can be put on one.

use relay_core::screens::SignageSource;
use serde_json::{json, Map, Value};

use crate::settings::{self, Camera};
use crate::share::PREFIX;

pub const WIDGET: &str = "cameras.view";

pub fn definitions(cameras: &[Camera]) -> Vec<Value> {
    let options: Vec<Value> = cameras.iter().map(|c| json!([c.id, c.name])).collect();
    let style = |label: &str| json!({"bg": "#1d2a3a", "fg": "#ffffff", "pressed": "#2f81f7", "shape": "rounded", "icon": "cam", "label": label});
    let moves = cameras.iter().filter(|c| !c.ptz.kind.is_empty());
    let shots: Vec<(String, String)> = moves.flat_map(|c| c.ptz.presets.iter().map(move |p| (format!("{}:{}", c.id, p.number), format!("{} / {}", c.name, p.name)))).collect();
    let ready: Vec<Value> = shots.iter().map(|(shot, label)| json!({"name": label, "props": {"shot": shot}, "style": style(label)})).collect();
    let choices: Vec<Value> = shots.iter().map(|(shot, label)| json!([shot, label])).collect();
    vec![
        json!({"type": WIDGET, "name": "Camera picture", "group": "Cameras", "kind": "frame", "w": 4, "h": 3, "style": {"icon": "cam"},
            "fields": [{"key": "camera", "label": "Camera", "type": "select", "options": options, "default": ""},
                       {"key": "_", "type": "note", "label": "Plays the camera live. Only people signed in on this network see it. A red or green border follows the tally when the camera has a switcher input on the Cameras page."}]}),
        json!({"type": "cameras.preset", "name": "Camera preset", "group": "Cameras", "kind": "button", "w": 2, "h": 1, "style": style("Preset"), "press_permission": "cameras.control",
            "fields": [{"key": "shot", "label": "Camera and preset", "type": "select", "options": choices, "default": ""},
                       {"key": "_", "type": "note", "label": "Moves a PTZ camera to a saved preset. A camera on Program is not moved unless its interlock allows it."}],
            "presets": ready}),
    ]
}

/// What each item shows now; `tally` is the shared switcher state.
pub fn data(items: &[Value], cameras: &[Camera], tally: &[Value]) -> Value {
    let mut out = Map::new();
    for item in items.iter().filter(|i| i["type"] == WIDGET) {
        let chosen = item["props"]["camera"].as_str().unwrap_or("");
        let shown = match cameras.iter().find(|c| c.id == chosen) {
            Some(cam) => {
                let state = tally.iter().find(|t| cam.tally > 0 && t["n"].as_i64() == Some(cam.tally));
                let state = match state {
                    Some(t) if t["program"] == true => "program",
                    Some(t) if t["preview"] == true => "preview",
                    _ => "",
                };
                json!({"page": format!("/cameras/view/{}", cam.id), "note": "", "tally": state})
            }
            None => json!({"page": "", "note": if chosen.is_empty() { "Choose a camera" } else { "Not found" }, "tally": ""}),
        };
        out.insert(item["id"].as_str().unwrap_or("").to_owned(), shown);
    }
    Value::Object(out)
}

/// Signage's "Camera" items: `ref` is the camera's id. The screen loads the share page from the share port.
pub fn source(saved: impl Fn() -> Value + Clone + Send + Sync + 'static) -> SignageSource {
    let (s1, s2, s3) = (saved.clone(), saved.clone(), saved);
    SignageSource {
        label: "Camera (with a share link)".to_owned(),
        resolve: Box::new(move |id| {
            let saved = s1();
            let token = settings::share(&saved, id)?;
            let port = saved["share_port"].as_i64().unwrap_or_else(|| i64::from(settings::SHARE_PORT));
            Some(json!({"type": "page", "url": format!("{PREFIX}/{token}"), "port": port}))
        }),
        describe: Box::new(move |id| {
            let saved = s2();
            match settings::cameras(&saved).into_iter().find(|c| c.id == id) {
                Some(c) => json!({"name": c.name, "thumb": "", "missing": settings::share(&saved, id).is_none()}),
                None => json!({"name": id, "thumb": "", "missing": true}),
            }
        }),
        choices: Box::new(move || {
            let saved = s3();
            settings::cameras(&saved).into_iter().filter(|c| settings::share(&saved, &c.id).is_some()).map(|c| json!({"ref": c.id, "name": c.name, "thumb": "", "kind": ""})).collect()
        }),
    }
}

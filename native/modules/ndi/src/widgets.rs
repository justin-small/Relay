//! The Boards widgets NDI offers (`board_widgets` and `board_data` of `__init__.py`): a count of sources, the source list, one source's
//! details and a live picture. Pure on the list of sources, so a test passes one in.

use serde_json::{json, Map, Value};

fn size(s: &Value) -> String {
    let (w, h) = (s["width"].as_i64().unwrap_or(0), s["height"].as_i64().unwrap_or(0));
    if w == 0 {
        return String::new();
    }
    let fps = s["fps"].as_f64().unwrap_or(0.0);
    if fps > 0.0 { format!("{w}x{h} {} fps", format_g(fps)) } else { format!("{w}x{h}") }
}

/// `{:g}`: no trailing zeros.
fn format_g(n: f64) -> String {
    let t = format!("{n:.6}");
    t.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn line(s: &Value) -> String {
    let parts = [s["name"].as_str().unwrap_or("").to_owned(), size(s), if s["online"] == true { String::new() } else { "(offline)".to_owned() }];
    let joined = parts.iter().filter(|p| !p.is_empty()).cloned().collect::<Vec<_>>().join(" ");
    joined.chars().take(120).collect()
}

/// The widget definitions; `names` are the sources a widget can be pointed at.
pub fn definitions(sources: &[Value]) -> Vec<Value> {
    let names: Vec<Value> = sources.iter().map(|s| json!([s["name"], s["name"]])).collect();
    vec![
        json!({"type": "ndi.summary", "name": "NDI sources", "group": "NDI", "kind": "lines", "w": 3, "h": 2, "style": {"icon": "cam", "label": "NDI"},
               "fields": [{"key": "_", "type": "note", "label": "How many NDI sources are online."}]}),
        json!({"type": "ndi.sources", "name": "NDI source list", "group": "NDI", "kind": "list", "w": 4, "h": 3, "style": {"icon": "cam", "label": "NDI sources"},
               "fields": [{"key": "_", "type": "note", "label": "Every NDI source found: its name, size and rate. Offline ones are marked."}]}),
        json!({"type": "ndi.source", "name": "NDI source", "group": "NDI", "kind": "lines", "w": 3, "h": 2, "style": {"icon": "cam"},
               "fields": [{"key": "source", "label": "Source", "type": "select", "options": names, "default": ""}]}),
        json!({"type": "ndi.view", "name": "NDI picture", "group": "NDI", "kind": "frame", "w": 4, "h": 3, "style": {"icon": "cam"},
               "fields": [{"key": "source", "label": "Source", "type": "select", "options": names, "default": ""},
                          {"key": "_", "type": "note", "label": "Plays the source live. Only people signed in on this network see it (a public board shows nothing). A red or green border follows the tally when the source has a camera number on the NDI page."}]}),
    ]
}

/// Python's `urllib.parse.quote(name, safe="")`: everything but letters, digits and `_.-~` is percent-encoded.
fn quote(name: &str) -> String {
    name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

fn picture(name: &str, sources: &[Value], tally: &Value, cameras: &[Value]) -> Value {
    let s = if name.is_empty() { None } else { sources.iter().find(|x| x["name"] == name) };
    let Some(s) = s else { return json!({"image": "", "note": if name.is_empty() { "Choose a source" } else { "Not found" }, "tally": ""}) };
    if s["online"] != true {
        return json!({"image": "", "note": "Offline", "tally": ""});
    }
    let cam = tally[name].as_i64().unwrap_or(0);
    let c = if cam > 0 { cameras.iter().find(|x| x["n"].as_i64() == Some(cam)) } else { None };
    let state = match c {
        Some(c) if c["program"] == true => "program",
        Some(c) if c["preview"] == true => "preview",
        _ => "",
    };
    json!({"image": format!("/ndi/stream/{}", quote(name)), "note": "", "tally": state})
}

/// What each item shows now. `tally` is the saved camera numbers, `cameras` the shared tally state.
pub fn data(items: &[Value], sources: &[Value], tally: &Value, cameras: &[Value]) -> Value {
    let mut out = Map::new();
    for it in items {
        let id = it["id"].as_str().unwrap_or("").to_owned();
        let chosen = it["props"]["source"].as_str().unwrap_or("");
        let shown = match it["type"].as_str().unwrap_or("") {
            "ndi.summary" => {
                let on = sources.iter().filter(|s| s["online"] == true).count();
                if sources.is_empty() {
                    json!({"lines": ["No sources found"]})
                } else {
                    json!({"lines": [format!("{on} online"), if sources.len() > on { format!("{} offline", sources.len() - on) } else { "None offline".to_owned() }]})
                }
            }
            "ndi.sources" => {
                let rows: Vec<Value> = sources.iter().map(|s| json!({"text": line(s), "current": s["online"]})).collect();
                json!({"rows": if rows.is_empty() { vec![json!({"text": "No sources found"})] } else { rows }})
            }
            "ndi.view" => picture(chosen, sources, tally, cameras),
            "ndi.source" => match sources.iter().find(|x| x["name"] == chosen) {
                Some(s) => {
                    let who = if s["source"].as_str().is_some_and(|x| !x.is_empty()) { s["source"].clone() } else { s["machine"].clone() };
                    json!({"lines": [who, if s["online"] == true { "Online" } else { "Offline" }, size(s)]})
                }
                None => json!({"lines": [if chosen.is_empty() { "Choose a source" } else { "Not found" }]}),
            },
            _ => continue,
        };
        out.insert(id, shown);
    }
    Value::Object(out)
}

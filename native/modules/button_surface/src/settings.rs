//! The settings: where Companion is, and the buttons in the order a panel draws them.
//!
//! ```json
//! {"companion": "http://192.168.1.20:8000",
//!  "buttons": [{"id": "b1", "label": "House lights", "colour": "green", "type": "companion", "page": 1, "row": 0, "column": 2},
//!              {"id": "b2", "label": "Record", "colour": "red", "type": "webhook", "url": "https://..."}]}
//! ```

use serde_json::{json, Value};
use url::Url;

/// A panel draws at most this many.
pub const MAX_BUTTONS: usize = 12;
pub const LABEL_MAX: usize = 24;
pub const URL_MAX: usize = 500;
pub const COLOURS: [&str; 5] = ["", "green", "amber", "red", "blue"];

pub fn defaults() -> Value {
    json!({"companion": "", "buttons": []})
}

/// An `http://` or `https://` address with a host.
pub fn url_ok(text: &str) -> bool {
    text.len() <= URL_MAX && Url::parse(text).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
}

fn id_ok(text: &str) -> bool {
    !text.is_empty() && text.len() <= 16 && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

fn number(raw: &Value, key: &str, low: i64, high: i64) -> Option<i64> {
    raw[key].as_i64().filter(|n| (low..=high).contains(n))
}

/// One button without its id, or what is wrong with it.
fn button(raw: &Value, companion: &str) -> Result<Value, &'static str> {
    let label: String = raw["label"].as_str().unwrap_or("").trim().chars().filter(|c| !c.is_control()).collect();
    if label.is_empty() || label.chars().count() > LABEL_MAX {
        return Err("Give each button a name of up to 24 characters.");
    }
    let colour = raw["colour"].as_str().unwrap_or("");
    if !COLOURS.contains(&colour) {
        return Err("Pick a colour from the list.");
    }
    match raw["type"].as_str() {
        Some("companion") => {
            if companion.is_empty() {
                return Err("Give Companion's address for a Companion button.");
            }
            let (Some(page), Some(row), Some(column)) = (number(raw, "page", 1, 99), number(raw, "row", 0, 31), number(raw, "column", 0, 31)) else {
                return Err("A Companion button needs a page from 1 to 99, and a row and column from 0 to 31.");
            };
            Ok(json!({"label": label, "colour": colour, "type": "companion", "page": page, "row": row, "column": column}))
        }
        Some("webhook") => {
            let url = raw["url"].as_str().unwrap_or("").trim();
            if !url_ok(url) {
                return Err("A webhook button needs an address starting with http:// or https://.");
            }
            Ok(json!({"label": label, "colour": colour, "type": "webhook", "url": url}))
        }
        _ => Err("A button is either a Companion button or a webhook."),
    }
}

/// Companion's address without a trailing slash, `""` for none, or `None` when it is not one.
fn companion(raw: &Value) -> Option<String> {
    let text = raw["companion"].as_str().unwrap_or("").trim().trim_end_matches('/');
    (text.is_empty() || url_ok(text)).then(|| text.to_owned())
}

/// `id` if it is free, else the first `b<n>` that is.
fn free_id(id: Option<&str>, used: &[Value]) -> String {
    let taken = |id: &str| used.iter().any(|b| b["id"] == id);
    match id.filter(|i| id_ok(i) && !taken(i)) {
        Some(i) => i.to_owned(),
        // `used` holds under MAX_BUTTONS, so one of these is free.
        None => (1..=MAX_BUTTONS).map(|n| format!("b{n}")).find(|i| !taken(i)).unwrap_or_default(),
    }
}

/// What a save sends, checked: the stored settings, or a sentence for the page.
pub fn validate(raw: &Value) -> Result<Value, &'static str> {
    let companion = companion(raw).ok_or("Companion's address must start with http:// or https://.")?;
    let rows = raw["buttons"].as_array().ok_or("The buttons must be a list.")?;
    if rows.len() > MAX_BUTTONS {
        return Err("A panel shows at most 12 buttons.");
    }
    // Ids a button already has are kept first, so a new button never takes one over.
    let kept: Vec<Option<&str>> = rows.iter().map(|r| r["id"].as_str().filter(|i| id_ok(i))).collect();
    let mut out: Vec<Value> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let mut one = button(row, &companion)?;
        let mut used = out.clone();
        if kept[i].is_none() {
            used.extend(kept.iter().flatten().map(|id| json!({"id": id})));
        }
        one["id"] = json!(free_id(kept[i], &used));
        out.push(one);
    }
    Ok(json!({"companion": companion, "buttons": out}))
}

/// What config.json holds, tidied: a button that is not right is dropped, never the rest.
pub fn clean_stored(raw: &Value) -> Value {
    let companion = companion(raw).unwrap_or_default();
    let mut out: Vec<Value> = Vec::new();
    for row in raw["buttons"].as_array().into_iter().flatten() {
        if out.len() == MAX_BUTTONS {
            break;
        }
        if let Ok(mut one) = button(row, &companion) {
            one["id"] = json!(free_id(row["id"].as_str(), &out));
            out.push(one);
        }
    }
    json!({"companion": companion, "buttons": out})
}

/// What a panel is given: never where a button goes.
pub fn offered(settings: &Value) -> Vec<Value> {
    settings["buttons"].as_array().into_iter().flatten().map(|b| json!({"id": b["id"], "label": b["label"], "colour": b["colour"]})).collect()
}

/// The address one press calls, and the body it sends.
pub fn target(settings: &Value, button: &Value, panel: &str) -> (String, Vec<u8>) {
    if button["type"] == "companion" {
        let base = settings["companion"].as_str().unwrap_or("");
        (format!("{base}/api/location/{}/{}/{}/press", button["page"], button["row"], button["column"]), Vec::new())
    } else {
        let body = json!({"event": "button.pressed", "id": button["id"], "button": button["label"], "panel": panel});
        (button["url"].as_str().unwrap_or("").to_owned(), body.to_string().into_bytes())
    }
}

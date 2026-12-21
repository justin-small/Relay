//! The Blackmagic settings (`service.py`'s `clean_*`): a list of up to 16 devices (an ATEM switcher, a HyperDeck or a Videohub), each with its address, port and
//! switch, and the cables between connectors Relay cannot see. Nothing is secret. An existing `config.json` loads unchanged: a setting from before #386
//! (`{"host", "port"}`) is the first switcher, and a device saved before #432 has no kind and is a switcher.
//!
//! A device's name, model, drawing, place, connector notes, cables and Videohub presets are core's gear, ports, cables and routes, as in Python
//! (`book.rs`). `config.json` holds them only without core (no database), until they move.

use std::collections::BTreeSet;
use std::net::IpAddr;

use relay_core::text::squeeze;
use serde_json::{json, Map, Value};

pub const KINDS: [&str; 3] = ["atem", "hyperdeck", "videohub"];
pub const ATEM_PORT: i64 = 9910;
pub const HYPERDECK_PORT: i64 = 9993;
pub const VIDEOHUB_PORT: i64 = 9990;
pub const MAX_PRESETS: usize = 20;
pub const MAX_DEVICES: usize = 16;
pub const NAME_MAX: usize = 40;
pub const MAX_OFFSET: i64 = 900;
pub const MAX_PORTS: i64 = 288;
pub const LABEL_MAX: usize = 60;
pub const NOTE_MAX: usize = 300;
pub const MAX_NOTES: usize = 96;
pub const MAX_CABLES: usize = 200;
/// Input ids 1..40 are the switcher's physical inputs.
pub const MAX_CAMERA_INPUT: i64 = 40;
pub const PLACES: [&str; 2] = ["rack", "shelf"];
/// The drawings, in the order the page lists them, and what the page calls each.
pub const DRAWINGS: [(&str, &str); 6] = [
    ("tvs-hd8", "ATEM Television Studio HD8"),
    ("atem-rack", "ATEM rack switcher"),
    ("mini-extreme", "ATEM Mini Extreme"),
    ("mini-pro", "ATEM Mini / Mini Pro"),
    ("hyperdeck-studio", "HyperDeck Studio"),
    ("videohub", "Videohub"),
];
/// What identifies a device to the people looking at it; core's gear holds these.
pub const IDENTITY: [&str; 4] = ["name", "model", "drawing", "place"];

pub fn kind_name(kind: &str) -> &'static str {
    match kind {
        "hyperdeck" => "HyperDeck",
        "videohub" => "Videohub",
        _ => "ATEM switcher",
    }
}

pub fn kind_tag(kind: &str) -> &'static str {
    match kind {
        "hyperdeck" => "HyperDeck",
        "videohub" => "Videohub",
        _ => "ATEM",
    }
}

pub fn default_name(kind: &str) -> &'static str {
    match kind {
        "hyperdeck" => "HyperDeck",
        "videohub" => "Videohub",
        _ => "Switcher",
    }
}

pub fn default_port(kind: &str) -> i64 {
    match kind {
        "hyperdeck" => HYPERDECK_PORT,
        "videohub" => VIDEOHUB_PORT,
        _ => ATEM_PORT,
    }
}

/// Whether Python would print `c` (`str.isprintable`): a space is, other whitespace and control and format characters are not.
fn printable(c: char) -> bool {
    if c == ' ' {
        return true;
    }
    let format = matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{feff}');
    !(c.is_control() || c.is_whitespace() || format)
}

/// Whitespace made one space, cut to `limit` characters; `""` when it is not text.
pub fn text(value: &Value, limit: usize) -> String {
    value.as_str().map_or_default(|s| squeeze(s).chars().take(limit).collect())
}

/// A label as the protocol can carry it: one line, no control characters, 60 characters at most.
pub fn clean_label(value: &Value) -> String {
    let Some(s) = value.as_str() else { return String::new() };
    squeeze(s).chars().filter(|c| printable(*c)).take(LABEL_MAX).collect()
}

fn is_id(s: &str) -> bool {
    (1..=16).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

fn is_uid(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'.' | b'_' | b'-'))
}

/// A connector's id on a drawing: `in1`, `out3`, `eth`.
pub fn is_port_key(s: &str) -> bool {
    (1..=12).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

/// A host name or address: letters, digits, dots and hyphens, starting and ending with a letter or digit.
pub fn is_host(s: &str) -> bool {
    let b = s.as_bytes();
    let edge = |c: u8| c.is_ascii_alphanumeric();
    match b.len() {
        0 => false,
        1 => edge(b[0]),
        n if n <= 253 => edge(b[0]) && edge(b[n - 1]) && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'.' || *c == b'-'),
        _ => false,
    }
}

pub fn clean_host(value: &Value) -> String {
    value.as_str().map(str::trim).filter(|h| is_host(h)).unwrap_or("").to_owned()
}

pub fn clean_kind(value: &Value) -> &'static str {
    KINDS.iter().find(|k| value.as_str() == Some(k)).copied().unwrap_or("atem")
}

/// A port from 1 to 65535, else the kind's own.
pub fn clean_port(value: &Value, kind: &str) -> i64 {
    value.as_i64().filter(|p| (1..=65535).contains(p)).unwrap_or_else(|| default_port(kind))
}

pub fn clean_offset(value: &Value) -> i64 {
    value.as_i64().filter(|o| (0..=MAX_OFFSET).contains(o)).unwrap_or(0)
}

/// A new device or preset id: eight lowercase hex digits.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_owned()
}

/// A Videohub's saved route presets: a name and the input each listed output takes (outputs and inputs from 0).
pub fn clean_presets(raw: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for item in raw.as_array().into_iter().flatten() {
        let Some(id) = item["id"].as_str().filter(|i| is_id(i)) else { continue };
        let name = clean_label(&item["name"]);
        let mut routes = Map::new();
        for (o, i) in item["routes"].as_object().into_iter().flatten() {
            let Some(o) = Some(o).filter(|o| !o.is_empty() && o.bytes().all(|b| b.is_ascii_digit())).and_then(|o| o.parse::<i64>().ok()).filter(|o| (0..MAX_PORTS).contains(o)) else { continue };
            if let Some(i) = i.as_i64().filter(|i| (0..MAX_PORTS).contains(i)) {
                routes.insert(o.to_string(), json!(i));
            }
        }
        if !name.is_empty() && !routes.is_empty() && !seen.contains(id) && out.len() < MAX_PRESETS {
            seen.insert(id.to_owned());
            out.push(json!({"id": id, "name": name, "routes": routes}));
        }
    }
    out
}

/// The operator's note on each connector of one device, by the drawing's connector id.
pub fn clean_notes(raw: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, v) in raw.as_object().into_iter().flatten() {
        let t = text(v, NOTE_MAX);
        if is_port_key(k) && !t.is_empty() && out.len() < MAX_NOTES {
            out.insert(k.clone(), json!(t));
        }
    }
    out
}

fn end(raw: &Value) -> Option<(String, String)> {
    let a = raw.as_array().filter(|a| a.len() == 2)?;
    let (d, p) = (a[0].as_str()?, a[1].as_str()?);
    (is_id(d) && is_port_key(p)).then(|| (d.to_owned(), p.to_owned()))
}

/// Cables between two connectors, each end `[device id, connector id]`. A cable to a device no longer in the list goes, and so does a second cable on the
/// same pair of connectors.
pub fn clean_cables(raw: &Value, ids: &BTreeSet<String>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen: BTreeSet<((String, String), (String, String))> = BTreeSet::new();
    for item in raw.as_array().into_iter().flatten() {
        let Some(id) = item["id"].as_str().filter(|i| is_id(i)) else { continue };
        let (Some(a), Some(b)) = (end(&item["a"]), end(&item["b"])) else { continue };
        if a == b || !ids.contains(&a.0) || !ids.contains(&b.0) {
            continue;
        }
        let pair = if a <= b { (a.clone(), b.clone()) } else { (b.clone(), a.clone()) };
        if seen.contains(&pair) || out.len() >= MAX_CABLES {
            continue;
        }
        seen.insert(pair);
        out.push(json!({"id": id, "a": [a.0, a.1], "b": [b.0, b.1]}));
    }
    out
}

/// One device, or `None` when it has no usable id.
pub fn clean_device(raw: &Value, fallback_id: &str) -> Option<Value> {
    let raw = raw.as_object()?;
    let id = raw.get("id").and_then(Value::as_str).unwrap_or(fallback_id);
    if !is_id(id) {
        return None;
    }
    let get = |k: &str| raw.get(k).unwrap_or(&Value::Null);
    let kind = clean_kind(get("kind"));
    let uid = get("uid").as_str().filter(|u| is_uid(u)).unwrap_or("");
    let name = text(get("name"), NAME_MAX);
    let drawing = get("drawing").as_str().filter(|d| DRAWINGS.iter().any(|(k, _)| k == d)).unwrap_or("");
    let place = get("place").as_str().filter(|p| PLACES.contains(p)).unwrap_or("");
    let mut out = json!({
        "id": id, "kind": kind, "name": if name.is_empty() { default_name(kind).to_owned() } else { name },
        "host": clean_host(get("host")), "port": clean_port(get("port"), kind),
        "enabled": get("enabled") != &Value::Bool(false), "uid": uid, "model": text(get("model"), 60),
        "drawing": drawing, "place": place, "notes": clean_notes(get("notes")),
    });
    // The building it is in (`building:relay:<id>`, #1028); none means the whole church.
    if let Some(building) = get("building").as_str().filter(|b| relay_core::screens::building_uid(b).is_some()) {
        out["building"] = json!(building);
    }
    if kind == "atem" {
        out["tally"] = json!(get("tally") != &Value::Bool(false));
        out["tally_offset"] = json!(clean_offset(get("tally_offset")));
    } else if kind == "videohub" {
        out["presets"] = json!(clean_presets(get("presets")));
    }
    Some(out)
}

/// The settings with every device and cable cleaned.
pub fn clean_settings(raw: &Value) -> Value {
    let mut devices: Vec<Value> = Vec::new();
    if let Some(list) = raw["devices"].as_array() {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for item in list {
            if let Some(dev) = clean_device(item, "") {
                let id = dev["id"].as_str().unwrap_or("").to_owned();
                if !seen.contains(&id) && devices.len() < MAX_DEVICES {
                    seen.insert(id);
                    devices.push(dev);
                }
            }
        }
    } else if !clean_host(&raw["host"]).is_empty() {
        // Before #386: one switcher, {"host", "port"}. It becomes the first in the list.
        devices.extend(clean_device(&json!({"host": raw["host"], "port": raw["port"], "name": "Switcher"}), "main"));
    }
    let ids: BTreeSet<String> = devices.iter().filter_map(|d| d["id"].as_str().map(str::to_owned)).collect();
    json!({"devices": devices, "cables": clean_cables(&raw["cables"], &ids)})
}

/// `clean_settings` for the config file: a device that was saved with no name, model, drawing or place stays without, and empty notes and cables are left out.
pub fn clean_config(raw: &Value) -> Value {
    let mut out = clean_settings(raw);
    let given: Vec<&Map<String, Value>> = raw["devices"].as_array().into_iter().flatten().filter_map(Value::as_object).collect();
    for dev in out["devices"].as_array_mut().into_iter().flatten() {
        let id = dev["id"].as_str().unwrap_or("").to_owned();
        let said = given.iter().find(|g| g.get("id").and_then(Value::as_str) == Some(&id));
        let Some(obj) = dev.as_object_mut() else { continue };
        for k in IDENTITY {
            if !said.is_some_and(|g| g.contains_key(k)) {
                obj.remove(k);
            }
        }
        if obj.get("notes").and_then(Value::as_object).is_some_and(Map::is_empty) {
            obj.remove("notes");
        }
    }
    if out["cables"].as_array().is_some_and(Vec::is_empty) {
        if let Some(o) = out.as_object_mut() {
            o.remove("cables");
        }
    }
    out
}

pub fn default_settings() -> Value {
    json!({"devices": []})
}

/// A configured address as the network map's `ip` (when it is one) or `host` (a name).
pub fn addr(host: &str) -> Value {
    let h = host.trim();
    match h.parse::<IpAddr>() {
        Ok(ip) => json!({"ip": ip.to_string()}),
        Err(_) if h.is_empty() => json!({}),
        Err(_) => json!({"host": h}),
    }
}

/// Sentences for switchers whose tally numbers collide (both drive tally and their 1..40 ranges overlap).
pub fn overlaps(items: &[Value]) -> Vec<String> {
    let live: Vec<&Value> = items.iter().filter(|d| d["kind"].as_str().unwrap_or("atem") == "atem" && d["enabled"] == json!(true) && d["tally"] == json!(true)).collect();
    let mut out = Vec::new();
    for (i, a) in live.iter().enumerate() {
        for b in &live[i + 1..] {
            let (oa, ob) = (a["tally_offset"].as_i64().unwrap_or(0), b["tally_offset"].as_i64().unwrap_or(0));
            if (oa - ob).abs() < MAX_CAMERA_INPUT {
                let (na, nb) = (a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or(""));
                out.push(format!("{na} and {nb} both drive tally with overlapping camera numbers: camera {} means a camera on either one. Give one of them a different first camera number.", oa + 1));
            }
        }
    }
    out
}

/// `"2.29"` for a protocol version.
pub fn version_text(version: u32) -> String {
    if version == 0 {
        String::new()
    } else {
        format!("{}.{}", version >> 16, version & 0xFFFF)
    }
}

//! What leaves Relay for an alert event (`events.py`): the webhook body, the OSC packet, and the settings that say where. Every error text is a fixed
//! sentence, never an exception's own, since it reaches the admin page. An existing `config.json` loads unchanged.

use jiff::Timestamp;
use serde_json::{json, Map, Value};

pub const URL_MAX: usize = 500;
pub const HOST_MAX: usize = 253;
pub const DEFAULT_PORT: i64 = 8000;
pub const EVENTS: [&str; 4] = ["alert.sent", "alert.acknowledged", "alert.ended", "message.sent"];
/// A keyword heard on a talkback lane, sent only while the operator has it on.
pub const KEYWORD_HEARD: &str = "keyword.heard";

pub fn defaults() -> Value {
    json!({"webhook": {"enabled": false, "url": ""}, "osc": {"enabled": false, "host": "", "port": DEFAULT_PORT}})
}

/// An `http://` or `https://` address with a host, at most [`URL_MAX`] characters (what `urlsplit` gave Python a `hostname` for).
pub fn url_ok(url: &str) -> bool {
    if url.chars().count() > URL_MAX {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("http://").or_else(|| lower.strip_prefix("https://")) else { return false };
    let netloc = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = netloc.rsplit('@').next().unwrap_or("");
    match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().is_some_and(|h| !h.is_empty()) && v6.contains(']'),
        None => !host.split(':').next().unwrap_or("").is_empty(),
    }
}

fn port_ok(v: &Value) -> Option<i64> {
    v.as_i64().filter(|p| (1..=65535).contains(p))
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").trim().to_owned()
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The saved settings, malformed parts dropped so a hand edit cannot stop Relay starting.
pub fn clean_stored(raw: &Value) -> Value {
    let (hook, osc) = (&raw["webhook"], &raw["osc"]);
    let url = text(&hook["url"]);
    let host = text(&osc["host"]);
    with_keywords(raw, json!({
        "webhook": {"enabled": hook["enabled"] == json!(true) && url_ok(&url), "url": cut(&url, URL_MAX)},
        "osc": {"enabled": osc["enabled"] == json!(true) && !host.is_empty(), "host": cut(&host, HOST_MAX), "port": port_ok(&osc["port"]).unwrap_or(DEFAULT_PORT)},
    }))
}

/// `keywords: true` says to send keyword hits too (#840); it is written only when on, so a config without it is unchanged.
fn with_keywords(raw: &Value, mut clean: Value) -> Value {
    if raw["keywords"] == json!(true) {
        clean["keywords"] = json!(true);
    }
    clean
}

/// Python's `str(value or "")` for the one place it matters: nothing is "", a string is itself, a number is its digits, anything else is refused.
fn as_text(v: &Value) -> Option<String> {
    match v {
        Value::Null | Value::Bool(false) => Some(String::new()),
        Value::String(s) => Some(s.trim().to_owned()),
        Value::Number(n) if n.as_f64() == Some(0.0) => Some(String::new()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(true) => Some("True".to_owned()),
        Value::Array(a) if a.is_empty() => Some(String::new()),
        Value::Object(o) if o.is_empty() => Some(String::new()),
        _ => None,
    }
}

/// Settings from admin, refused with a sentence when something is wrong.
pub fn validate(raw: &Value) -> Result<Value, &'static str> {
    if !raw.is_object() {
        return Err("The settings must be an object.");
    }
    let empty = json!({});
    let hook = if raw["webhook"].is_object() { &raw["webhook"] } else { &empty };
    let osc = if raw["osc"].is_object() { &raw["osc"] } else { &empty };
    let url = as_text(&hook["url"]).unwrap_or_else(|| "?".to_owned());
    if !url.is_empty() && !url_ok(&url) {
        return Err("The webhook address must start with http:// or https://.");
    }
    if hook["enabled"] == json!(true) && url.is_empty() {
        return Err("Enter the webhook address, or switch the webhook off.");
    }
    let host = as_text(&osc["host"]).unwrap_or_else(|| "a b".to_owned());
    if host.chars().count() > HOST_MAX || host.chars().any(|c| c.is_whitespace() || c == '/' || c == '\\') {
        return Err("The OSC address must be a host name or an IP address.");
    }
    if osc["enabled"] == json!(true) && host.is_empty() {
        return Err("Enter the OSC address, or switch OSC off.");
    }
    let port = match osc.get("port") {
        None => DEFAULT_PORT,
        Some(p) => port_ok(p).ok_or("The OSC port must be 1 to 65535.")?,
    };
    Ok(with_keywords(raw, json!({"webhook": {"enabled": hook["enabled"] == json!(true), "url": url}, "osc": {"enabled": osc["enabled"] == json!(true), "host": host, "port": port}})))
}

pub fn test_event() -> Value {
    json!({"event": "test", "id": "test", "button": "Test", "level": "info", "from": "Relay", "targets": []})
}

/// The webhook's JSON: the event as core gave it, plus when.
pub fn body(event: &Value) -> Vec<u8> {
    body_at(event, &Timestamp::now())
}

pub fn body_at(event: &Value, at: &Timestamp) -> Vec<u8> {
    let mut o: Map<String, Value> = event.as_object().cloned().unwrap_or_default();
    o.insert("at".to_owned(), Value::String(at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()));
    serde_json::to_vec(&Value::Object(o)).unwrap_or_default()
}

// ------------------------------------------------------------------ OSC
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Str(String),
    Int(i32),
    Float(f32),
}

impl From<&str> for Arg {
    fn from(s: &str) -> Self {
        Arg::Str(s.to_owned())
    }
}

fn pad(mut raw: Vec<u8>) -> Vec<u8> {
    raw.push(0);
    while !raw.len().is_multiple_of(4) {
        raw.push(0);
    }
    raw
}

/// An OSC 1.0 message with string, int and float arguments.
pub fn osc_message(address: &str, args: &[Arg]) -> Vec<u8> {
    let mut tags = String::from(",");
    let mut data = Vec::new();
    for a in args {
        match a {
            Arg::Int(i) => {
                tags.push('i');
                data.extend_from_slice(&i.to_be_bytes());
            }
            Arg::Float(f) => {
                tags.push('f');
                data.extend_from_slice(&f.to_be_bytes());
            }
            Arg::Str(s) => {
                tags.push('s');
                data.extend(pad(s.as_bytes().to_vec()));
            }
        }
    }
    let mut out = pad(address.as_bytes().to_vec());
    out.extend(pad(tags.into_bytes()));
    out.extend(data);
    out
}

/// A field of the event as Python's `event.get(key, "")` then `str()`/int/float made it an argument.
fn arg(event: &Value, key: &str) -> Arg {
    match event.get(key) {
        None => Arg::Str(String::new()),
        Some(Value::String(s)) => Arg::Str(s.clone()),
        Some(Value::Bool(b)) => Arg::Int(i32::from(*b)),
        Some(Value::Null) => Arg::from("None"),
        Some(Value::Number(n)) => match (n.as_i64().and_then(|i| i32::try_from(i).ok()), n.as_f64()) {
            (Some(i), _) => Arg::Int(i),
            (None, Some(f)) if !n.is_i64() && !n.is_u64() => Arg::Float(f as f32),
            _ => Arg::Str(n.to_string()),
        },
        Some(other) => Arg::Str(other.to_string()),
    }
}

/// `/relay/alert/sent <button> <from> <level>`, `/relay/alert/acknowledged <button> <seen_on> <reply>`, `/relay/alert/ended <button> <state>`,
/// `/relay/message/sent <text> <from> <level>`, `/relay/keyword/heard <alert> <lane> <matched>`; anything else is `/relay/test <from>`.
pub fn osc_for(event: &Value) -> Vec<u8> {
    let a = |keys: &[&str]| -> Vec<Arg> { keys.iter().map(|k| arg(event, k)).collect() };
    match event["event"].as_str().unwrap_or("") {
        "alert.sent" => osc_message("/relay/alert/sent", &a(&["button", "from", "level"])),
        "alert.acknowledged" => osc_message("/relay/alert/acknowledged", &a(&["button", "seen_on", "reply"])),
        "alert.ended" => osc_message("/relay/alert/ended", &a(&["button", "state"])),
        "message.sent" => osc_message("/relay/message/sent", &a(&["text", "from", "level"])),
        KEYWORD_HEARD => osc_message("/relay/keyword/heard", &a(&["alert", "lane", "matched"])),
        _ => osc_message("/relay/test", &a(&["from"])),
    }
}

/// A name for Companion: lowercase letters and digits joined by `_` (underscores, unlike other slugs: these names are already saved in Companion and
/// Stream Deck buttons), or `button` when nothing is left.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !out.is_empty() {
                out.push('_');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    if out.is_empty() {
        "button".to_owned()
    } else {
        out
    }
}

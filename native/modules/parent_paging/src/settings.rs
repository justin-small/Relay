//! The saved setup (`parent_paging` in config.json, read unchanged) and the rooms' links (`paging.py`: `clean_stored`, `clean_room`, `new_room`).

use base64::Engine;
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{json, Map, Value};

pub const MODES: [&str; 3] = ["queue", "fill", "auto"];
pub const MAX_ROOMS: usize = 40;
pub const TIMEOUT_MAX_MIN: i64 = 120;

pub fn defaults() -> Value {
    json!({"mode": "queue", "message": "Parent Page", "token": "code", "timeout_min": 10, "rooms": []})
}

/// `str(raw or "")` as Python would have it for a JSON value.
fn py_str(raw: &Value) -> String {
    match raw {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".to_owned(),
        Value::Number(n) if n.as_f64() != Some(0.0) => n.to_string(),
        _ => String::new(),
    }
}

/// Words joined by one space, cut to `n` characters (`_text`).
pub fn text(raw: &Value, n: usize) -> String {
    py_str(raw).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(n).collect()
}

pub fn text_str(raw: &str, n: usize) -> String {
    text(&Value::String(raw.to_owned()), n)
}

pub fn is_id(s: &str) -> bool {
    s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn is_location(s: &str) -> bool {
    (1..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

pub fn is_secret(s: &str) -> bool {
    (20..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn get<'a>(o: &'a Value, key: &str) -> &'a Value {
    o.get(key).unwrap_or(&Value::Null)
}

pub fn clean_room(raw: &Value) -> Option<Value> {
    if !raw.is_object() {
        return None;
    }
    let (id, loc, sec) = (py_str(get(raw, "id")), py_str(get(raw, "location_id")), py_str(get(raw, "secret")));
    if !is_id(&id) || !is_location(&loc) || !is_secret(&sec) {
        return None;
    }
    let name = text(get(raw, "name"), 80);
    Some(json!({"id": id, "name": if name.is_empty() { "Room".to_owned() } else { name }, "location_id": loc, "event": text(get(raw, "event"), 80), "secret": sec}))
}

/// Python's `int(x)`: `None` where it would raise.
fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f.trunc() as i64)),
        Value::Bool(b) => Some(i64::from(*b)),
        Value::String(s) => s.trim().replace('_', "").parse().ok(),
        _ => None,
    }
}

pub fn clean_stored(raw: &Value) -> Value {
    let mut s = defaults();
    let none = Value::Null;
    let raw = if raw.is_object() { raw } else { &none };
    if let Some(mode) = raw.get("mode").and_then(Value::as_str).filter(|m| MODES.contains(m)) {
        s["mode"] = json!(mode);
    }
    let message = text(get(raw, "message"), 100);
    if !message.is_empty() {
        s["message"] = json!(message);
    }
    let token = text(get(raw, "token"), 60);
    if !token.is_empty() {
        s["token"] = json!(token);
    }
    if let Some(n) = raw.get("timeout_min").and_then(py_int) {
        s["timeout_min"] = json!(n.clamp(0, TIMEOUT_MAX_MIN));
    }
    let mut rooms: Vec<Value> = Vec::new();
    for r in raw.get("rooms").and_then(Value::as_array).into_iter().flatten() {
        if let Some(r) = clean_room(r) {
            if !rooms.iter().any(|x| x["id"] == r["id"]) && rooms.len() < MAX_ROOMS {
                rooms.push(r);
            }
        }
    }
    s["rooms"] = Value::Array(rooms);
    // The panels paired with a room (#313). Absent until one is, so an older file reads as it was.
    let panels: Map<String, Value> = raw
        .get("panels")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(id, p)| {
            let (room, sha) = (py_str(get(p, "room")), py_str(get(p, "key_sha")));
            (crate::panels::is_key(id) && is_id(&room) && sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit())).then(|| (id.clone(), json!({"room": room, "key_sha": sha})))
        })
        .take(crate::panels::PENDING_MAX)
        .collect();
    if !panels.is_empty() {
        s["panels"] = Value::Object(panels);
    }
    s
}

pub fn public_room(room: &Value) -> Value {
    let mut o: Map<String, Value> = room.as_object().cloned().unwrap_or_default();
    o.remove("secret");
    Value::Object(o)
}

/// What the admin page may see: everything but the rooms' link secrets (each has its own route).
pub fn public(s: &Value) -> Value {
    let mut out = s.clone();
    out["rooms"] = Value::Array(s["rooms"].as_array().into_iter().flatten().map(public_room).collect());
    if let Some(o) = out.as_object_mut() {
        o.remove("panels");
    }
    out
}

fn random(n: usize) -> Vec<u8> {
    let mut bytes = vec![0_u8; n];
    // The system's generator cannot fail on a machine that is running Relay; a link made from zeros would not match any other room's.
    if SystemRandom::new().fill(&mut bytes).is_err() {
        tracing::error!("parent paging: no random bytes for a link");
    }
    bytes
}

pub fn token_hex(n: usize) -> String {
    random(n).iter().map(|b| format!("{b:02x}")).collect()
}

/// A link's secret: 18 random bytes, 24 URL-safe characters.
pub fn token_secret() -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random(18))
}

pub fn new_room(rooms: &[Value], name: &str, location_id: &str, event: &str) -> Value {
    let mut id = token_hex(4);
    while rooms.iter().any(|r| r["id"] == id) {
        id = token_hex(4);
    }
    let name = text_str(name, 80);
    json!({"id": id, "name": if name.is_empty() { "Room".to_owned() } else { name }, "location_id": location_id, "event": text_str(event, 80), "secret": token_secret()})
}

/// The room whose link holds `secret`. Compared in constant time; a malformed secret matches nothing.
pub fn room_by_secret<'a>(rooms: &'a [Value], secret: &str) -> Option<&'a Value> {
    if !is_secret(secret) {
        return None;
    }
    rooms.iter().find(|r| {
        let s = r["secret"].as_str().unwrap_or("");
        same(s.as_bytes(), secret.as_bytes())
    })
}

/// Equal bytes, compared without stopping at the first difference.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0_u8, |d, (x, y)| d | (x ^ y)) == 0
}

pub fn room_by_id<'a>(rooms: &'a [Value], rid: &str) -> Option<&'a Value> {
    rooms.iter().find(|r| r["id"] == rid)
}

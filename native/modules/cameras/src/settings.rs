//! The saved cameras. A camera's password is kept apart, under `passwords`, which core seals at rest and never sends to a browser.

use serde_json::{json, Map, Value};

pub const MAX_CAMERAS: usize = 32;
const MAX_NAME: usize = 80;
const MAX_URL: usize = 500;
const MAX_CREDENTIAL: usize = 120;
/// A sealed password is longer than the password.
const MAX_SEALED: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Camera {
    pub id: String,
    pub name: String,
    /// `rtsp://host[:port]/path`, never with a password in it.
    pub url: String,
    pub username: String,
}

/// An RTSP address Relay will keep: the scheme, a host, and no user or password in it.
pub fn rtsp_url(text: &str) -> Option<url::Url> {
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_URL {
        return None;
    }
    let url = url::Url::parse(text).ok()?;
    let plain = url.scheme() == "rtsp" && url.host_str().is_some_and(|h| !h.is_empty()) && url.username().is_empty() && url.password().is_none();
    plain.then_some(url)
}

fn text(v: &Value, key: &str, max: usize) -> String {
    let kept: String = v[key].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).collect();
    kept.trim().chars().take(max).collect::<String>().trim_end().to_owned()
}

fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub fn camera(v: &Value) -> Option<Camera> {
    let id = text(v, "id", 40);
    let url = rtsp_url(v["url"].as_str().unwrap_or(""))?;
    let mut name = text(v, "name", MAX_NAME);
    if name.is_empty() {
        url.host_str().unwrap_or("Camera").clone_into(&mut name);
    }
    id_ok(&id).then(|| Camera { id, name, url: url.into(), username: text(v, "username", MAX_CREDENTIAL) })
}

pub fn cameras(settings: &Value) -> Vec<Camera> {
    let mut out: Vec<Camera> = Vec::new();
    for c in settings["cameras"].as_array().into_iter().flatten().filter_map(camera) {
        if out.len() < MAX_CAMERAS && !out.iter().any(|o| o.id == c.id) {
            out.push(c);
        }
    }
    out
}

/// The password as stored: sealed with this computer's key (`core.secrets`).
pub fn password(settings: &Value, id: &str) -> String {
    settings["passwords"][id].as_str().unwrap_or("").to_owned()
}

/// Settings as stored: bad cameras dropped, and passwords only for cameras that exist.
pub fn clean(raw: &Value) -> Value {
    let list = cameras(raw);
    let mut passwords = Map::new();
    for c in &list {
        let p: String = password(raw, &c.id).chars().take(MAX_SEALED).collect();
        if !p.is_empty() {
            passwords.insert(c.id.clone(), Value::String(p));
        }
    }
    let list: Vec<Value> = list.iter().map(|c| json!({"id": c.id, "name": c.name, "url": c.url, "username": c.username})).collect();
    json!({"cameras": list, "passwords": passwords})
}

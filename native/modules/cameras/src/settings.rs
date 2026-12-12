//! The saved cameras. A camera's password is kept apart, under `passwords`, which core seals at rest and never sends to a browser.

use serde_json::{json, Map, Value};

pub const MAX_CAMERAS: usize = 32;
/// The plain-HTTP port share links are served on.
pub const SHARE_PORT: u16 = 8096;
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
    /// The switcher input this camera is, for the tally border; 0 is none.
    pub tally: i64,
}

/// An RTSP address Relay will keep: the scheme, a host, and no user or password in it.
pub fn rtsp_url(text: &str) -> Option<url::Url> {
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_URL {
        return None;
    }
    let url = url::Url::parse(text).ok()?;
    // Measured again as kept: percent-encoding can make it longer than what was typed, and a saved camera must still load.
    let plain = url.as_str().len() <= MAX_URL && url.scheme() == "rtsp" &&url.host_str().is_some_and(|h| !h.is_empty()) && url.username().is_empty() && url.password().is_none();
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
    let tally = v["tally"].as_i64().filter(|n| (0..=999).contains(n)).unwrap_or(0);
    id_ok(&id).then(|| Camera { id, name, url: url.into(), username: text(v, "username", MAX_CREDENTIAL), tally })
}

/// A camera as saved and as the admin page lists it.
pub fn entry(c: &Camera) -> Value {
    json!({"id": c.id, "name": c.name, "url": c.url, "username": c.username, "tally": c.tally})
}

/// A share link's secret: 32 hex digits.
pub fn token_ok(token: &str) -> bool {
    token.len() == 32 && token.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The camera's share token, when its link is on.
pub fn share(settings: &Value, id: &str) -> Option<String> {
    settings["shares"][id].as_str().filter(|t| token_ok(t)).map(str::to_owned)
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
    let shares: Map<String, Value> = list.iter().filter_map(|c| Some((c.id.clone(), Value::String(share(raw, &c.id)?)))).collect();
    let port = raw["share_port"].as_i64().filter(|p| (1024..=65535).contains(p)).unwrap_or(i64::from(SHARE_PORT));
    let list: Vec<Value> = list.iter().map(entry).collect();
    json!({"cameras": list, "passwords": passwords, "shares": shares, "share_port": port})
}

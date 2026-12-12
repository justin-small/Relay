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

pub const MAX_PRESETS: usize = 32;
pub const MAX_PRESET: u8 = 99;

/// One saved position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preset {
    pub number: u8,
    pub name: String,
    /// ONVIF's own name for it; empty otherwise.
    pub token: String,
}

/// How a camera is moved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ptz {
    /// `onvif`, `visca`, `ndi` or empty for none.
    pub kind: String,
    /// The ONVIF device service, the VISCA `host[:port]` or the NDI source name.
    pub address: String,
    /// What happens to a move while the camera is on Program: `block`, `warn` or `off`.
    pub interlock: String,
    pub presets: Vec<Preset>,
}

fn ptz(v: &Value) -> Ptz {
    let kind = v["ptz"].as_str().filter(|k| ["onvif", "visca", "ndi"].contains(k)).unwrap_or("").to_owned();
    let interlock = v["interlock"].as_str().filter(|k| ["warn", "off"].contains(k)).unwrap_or("block").to_owned();
    let mut address = text(v, "ptz_address", MAX_URL);
    if kind == "onvif" && !address.starts_with("http://") {
        address.clear();
    }
    let mut presets: Vec<Preset> = Vec::new();
    for p in v["presets"].as_array().into_iter().flatten() {
        let Some(number) = p["number"].as_u64().and_then(|n| u8::try_from(n).ok()).filter(|n| (1..=MAX_PRESET).contains(n)) else { continue };
        if presets.len() < MAX_PRESETS && !presets.iter().any(|o| o.number == number) {
            presets.push(Preset { number, name: text(p, "name", 60), token: text(p, "token", 100) });
        }
    }
    Ptz { kind, address, interlock, presets }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Camera {
    pub ptz: Ptz,
    pub id: String,
    pub name: String,
    /// One of [`SCHEMES`], never with a password in it; empty for an NDI PTZ camera that is only controlled.
    pub url: String,
    pub username: String,
    /// The switcher input this camera is, for the tally border; 0 is none.
    pub tally: i64,
}

/// The kinds of address a camera may have.
pub const SCHEMES: [&str; 7] = ["rtsp", "rtmp", "srt", "rtp", "udp", "whep", "whep+http"];

/// A camera address Relay will keep: a known scheme, a host, and no user or password in it.
pub fn camera_url(text: &str) -> Option<url::Url> {
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_URL {
        return None;
    }
    let url = url::Url::parse(text).ok()?;
    // Measured again as kept: percent-encoding can make it longer than what was typed, and a saved camera must still load.
    let plain = url.as_str().len() <= MAX_URL && SCHEMES.contains(&url.scheme()) && url.host_str().is_some_and(|h| !h.is_empty()) && url.username().is_empty() && url.password().is_none();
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
    let ptz = ptz(v);
    let typed = v["url"].as_str().unwrap_or("").trim();
    let url = camera_url(typed);
    if url.is_none() && !(typed.is_empty() && ptz.kind == "ndi" && !ptz.address.is_empty()) {
        return None;
    }
    let mut name = text(v, "name", MAX_NAME);
    if name.is_empty() {
        url.as_ref().and_then(url::Url::host_str).unwrap_or("Camera").clone_into(&mut name);
    }
    let tally = v["tally"].as_i64().filter(|n| (0..=999).contains(n)).unwrap_or(0);
    let url = url.map_or_else(String::new, String::from);
    id_ok(&id).then(|| Camera { ptz, id, name, url, username: text(v, "username", MAX_CREDENTIAL), tally })
}

/// A camera as saved and as the admin page lists it.
pub fn entry(c: &Camera) -> Value {
    let presets: Vec<Value> = c.ptz.presets.iter().map(|p| json!({"number": p.number, "name": p.name, "token": p.token})).collect();
    json!({"id": c.id, "name": c.name, "url": c.url, "username": c.username, "tally": c.tally,
        "ptz": c.ptz.kind, "ptz_address": c.ptz.address, "interlock": c.ptz.interlock, "presets": presets})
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

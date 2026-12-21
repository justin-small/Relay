//! The crew page's settings under `crew` in config.json (`Crew.clean`, `checkin.clean_geofence`, `resources.clean_hosts`): kept as they are saved today so an
//! existing config.json loads unchanged.

use relay_core::text::squeeze;
use serde_json::{json, Value};

pub const NAME_MAX: usize = 24;
pub const DEFAULT_NAME: &str = "Relay crew";
pub const JOIN_PORT: u16 = 8095;
pub const RADIUS_DEFAULT_M: f64 = 150.0;
pub const RADIUS_MIN_M: f64 = 20.0;
pub const RADIUS_MAX_M: f64 = 5000.0;
pub const DEFAULT_EMBED_HOSTS: [&str; 5] = ["youtube-nocookie.com", "youtube.com", "docs.google.com", "drive.google.com", "player.vimeo.com"];

/// A host name for the embed allow-list: lower-case labels, a dot, a 2 to 63 letter top level (`HOST_RE`).
pub fn host_ok(h: &str) -> bool {
    if h.is_empty() || h.len() > 253 {
        return false;
    }
    let labels: Vec<&str> = h.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    let (tld, rest) = labels.split_last().unwrap_or((&"", &[]));
    let tld_ok = (2..=63).contains(&tld.len()) && tld.bytes().all(|b| b.is_ascii_lowercase());
    let label_ok = |l: &&str| {
        let b = l.as_bytes();
        !b.is_empty()
            && b.len() <= 63
            && b[0].is_ascii_alphanumeric()
            && b[b.len() - 1].is_ascii_alphanumeric()
            && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
    };
    tld_ok && rest.iter().all(label_ok)
}

/// The embed allow-list from settings: lower-case host names, anything else dropped, at most 50. Not a list is the default list.
pub fn clean_hosts(raw: &Value) -> Vec<String> {
    let Some(list) = raw.as_array() else { return DEFAULT_EMBED_HOSTS.iter().map(|h| (*h).to_owned()).collect() };
    let mut out: Vec<String> = Vec::new();
    for h in list.iter().filter_map(Value::as_str) {
        let h = h.trim().to_lowercase();
        let h = h.trim_end_matches('.').to_owned();
        if host_ok(&h) && !out.contains(&h) {
            out.push(h);
        }
    }
    out.truncate(50);
    out
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

/// The saved church position, `Ok(None)` for none, or the sentence the admin page shows for a half-filled or impossible one.
pub fn clean_geofence(raw: &Value) -> Result<Option<Value>, &'static str> {
    let obj = match raw {
        Value::Null => return Ok(None),
        Value::Object(o) if o.is_empty() => return Ok(None),
        Value::Object(o) => o,
        _ => return Err("Give the church's latitude, longitude and radius."),
    };
    let (lat, lon) = (obj.get("lat").unwrap_or(&Value::Null), obj.get("lon").unwrap_or(&Value::Null));
    if lat.is_null() && lon.is_null() {
        return Ok(None);
    }
    let radius = obj.get("radius_m").unwrap_or(&json!(RADIUS_DEFAULT_M)).clone();
    let is_num = |v: &Value| v.is_number() && number(v).is_some();
    if !is_num(lat) || !is_num(lon) || !is_num(&radius) {
        return Err("Latitude, longitude and radius are numbers.");
    }
    let (lat, lon, r) = (number(lat).unwrap_or(0.0), number(lon).unwrap_or(0.0), number(&radius).unwrap_or(0.0));
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return Err("That latitude or longitude is not on the map.");
    }
    if !(RADIUS_MIN_M..=RADIUS_MAX_M).contains(&r) {
        return Err("The radius is 20 to 5000 metres.");
    }
    let round6 = |x: f64| (x * 1e6).round() / 1e6;
    Ok(Some(json!({"lat": round6(lat), "lon": round6(lon), "radius_m": r.trunc() as i64})))
}

/// Words and phrases the chat refuses: trimmed, not empty, no repeats, at most 200 of 40 characters.
pub fn clean_words(raw: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in raw.as_array().into_iter().flatten().filter_map(Value::as_str) {
        let w: String = squeeze(w).chars().take(40).collect();
        if !w.is_empty() && out.len() < 200 && !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// `Crew.clean`: right types, in range, a bad value becomes the default.
pub fn clean(raw: &Value) -> Value {
    let name: String = raw.get("name").and_then(Value::as_str).map_or_default(|n| squeeze(n).chars().take(NAME_MAX).collect());
    let fence = clean_geofence(raw.get("geofence").unwrap_or(&Value::Null)).ok().flatten();
    let port = match raw.get("join_port") {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)).filter(|p| *p != 0),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok().filter(|p| *p != 0),
        _ => None,
    }
    .unwrap_or(i64::from(JOIN_PORT));
    let port = if (1024..=65535).contains(&port) { port } else { i64::from(JOIN_PORT) };
    json!({
        "name": if name.is_empty() { DEFAULT_NAME } else { name.as_str() },
        "show_plan": raw.get("show_plan") != Some(&Value::Bool(false)),
        "geofence": fence,
        "embed_hosts": clean_hosts(raw.get("embed_hosts").unwrap_or(&Value::Null)),
        "chat_words": clean_words(raw.get("chat_words").unwrap_or(&Value::Null)),
        "join_port": port,
        "remote_app": remote_app(raw.get("remote_app")),
    })
}

/// Who may use the phone app from outside the building: `off` (the default), `operators` or `everyone`.
pub fn remote_app(raw: Option<&Value>) -> &'static str {
    match raw.and_then(Value::as_str) {
        Some("operators") => "operators",
        Some("everyone") => "everyone",
        _ => "off",
    }
}

pub fn defaults() -> Value {
    clean(&json!({}))
}

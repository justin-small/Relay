//! The UniFi settings and the cleaners an admin's pasted text goes through (`service.py`'s `clean_settings` and `public`, `controller.py`'s `clean_host`,
//! `clean_fingerprint`, `clean_mac`). An existing `config.json` loads unchanged: the same keys, the same limits, the same defaults.

use relay_core::text::squeeze;
use serde_json::{json, Map, Value};

/// `(least, most, default)` seconds between client polls.
pub const POLL_S: (i64, i64, i64) = (10, 300, 30);
/// `(least, most, default)` seconds a client may be missing before it counts as gone.
pub const AWAY_S: (i64, i64, i64) = (60, 3600, 300);
pub const DEFAULT_PORT: u16 = 443;
pub const DEFAULT_PROBE: &str = "1.1.1.1";

/// Python's `int(v)` for the values a config file can hold: a number (cut toward zero), a boolean, or a string of digits. `None` where Python raises.
pub fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite() && f.abs() < 9.0e18).map(|f| f.trunc() as i64)),
        Value::Bool(b) => Some(i64::from(*b)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// Python's truthiness, for `raw.get("port") or 443`.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn clamp(v: &Value, (lo, hi, default): (i64, i64, i64)) -> i64 {
    py_int(v).map_or(default, |n| n.clamp(lo, hi))
}

fn trimmed(v: &Value, n: usize) -> String {
    v.as_str().map(|s| s.trim().chars().take(n).collect()).unwrap_or_default()
}

/// An address or name, from whatever was pasted (`https://192.168.1.1/network/default` is `192.168.1.1`); `""` when it is not one.
pub fn clean_host(raw: &Value) -> String {
    let Some(text) = raw.as_str() else { return String::new() };
    let text = text.trim();
    let host = match text.split_once("://") {
        Some((_, rest)) => {
            let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
            let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            if let Some(inner) = authority.strip_prefix('[') {
                inner.split(']').next().unwrap_or("").to_lowercase()
            } else {
                authority.split(':').next().unwrap_or("").to_lowercase()
            }
        }
        None => {
            let first = text.split('/').next().unwrap_or("");
            if first.matches(':').count() == 1 { first.split(':').next().unwrap_or("").to_owned() } else { first.to_owned() }
        }
    };
    let host = host.trim_matches(|c| c == '[' || c == ']');
    let ok = (1..=253).contains(&host.chars().count()) && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    if ok { host.to_owned() } else { String::new() }
}

/// A SHA-256 fingerprint as 64 upper-case hex digits, from any spacing or colons; `""` when it is not one.
pub fn clean_fingerprint(raw: &Value) -> String {
    let Some(text) = raw.as_str() else { return String::new() };
    let hexed: String = text.chars().filter(char::is_ascii_hexdigit).map(|c| c.to_ascii_uppercase()).collect();
    if hexed.len() == 64 { hexed } else { String::new() }
}

/// `AB:CD:...`
pub fn show_fingerprint(fp: &str) -> String {
    fp.as_bytes().chunks(2).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(":")
}

/// `aa:bb:cc:dd:ee:ff` from any common spelling (dashes, dots, no separators, upper case); `""` when it is not a MAC.
pub fn clean_mac(raw: &Value) -> String {
    let Some(text) = raw.as_str() else { return String::new() };
    let hexed: String = text.chars().filter(char::is_ascii_hexdigit).map(|c| c.to_ascii_lowercase()).collect();
    if hexed.len() != 12 {
        return String::new();
    }
    hexed.as_bytes().chunks(2).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(":")
}

/// A locally administered address: what phones use for a private (randomised) Wi-Fi address.
pub fn is_local_mac(mac: &str) -> bool {
    mac.get(..2).and_then(|h| u8::from_str_radix(h, 16).ok()).is_some_and(|b| b & 0x02 != 0)
}

/// Whitespace made one space, cut to `n` characters; `""` when it is not text (`readings._t`).
pub fn text(v: &Value, n: usize) -> String {
    v.as_str().map(|s| squeeze(s).chars().take(n).collect()).unwrap_or_default()
}

/// What the module keeps under `"unifi"`, cleaned: right types, in range, unknown keys dropped.
pub fn clean(raw: &Value) -> Value {
    let empty = Map::new();
    let raw = raw.as_object().unwrap_or(&empty);
    let get = |k: &str| raw.get(k).unwrap_or(&Value::Null);
    let site: String = match get("site") {
        Value::String(s) => s.trim().chars().filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_')).take(64).collect(),
        _ => String::new(),
    };
    let port = if truthy(get("port")) { py_int(get("port")).unwrap_or(i64::from(DEFAULT_PORT)) } else { i64::from(DEFAULT_PORT) };
    let target = match get("probe_target") {
        Value::Null => DEFAULT_PROBE.to_owned(),
        Value::String(s) if s.is_empty() => DEFAULT_PROBE.to_owned(),
        v => clean_host(v),
    };
    json!({
        "host": clean_host(get("host")),
        "port": if (1..=65535).contains(&port) { port } else { i64::from(DEFAULT_PORT) },
        "site": if site.is_empty() { "default".to_owned() } else { site },
        "api_key": trimmed(get("api_key"), 200),
        "fingerprint": clean_fingerprint(get("fingerprint")),
        "username": trimmed(get("username"), 120),
        "password": trimmed(get("password"), 200),
        "probe_target": if target.is_empty() { DEFAULT_PROBE.to_owned() } else { target },
        "poll_s": clamp(get("poll_s"), POLL_S),
        "away_s": clamp(get("away_s"), AWAY_S),
    })
}

/// The settings as the page may see them: no key and no password, only whether they are set, and the fingerprint as the console shows it.
pub fn public(s: &Value) -> Value {
    let mut out = s.as_object().cloned().unwrap_or_default();
    out.remove("api_key");
    out.remove("password");
    out.insert("api_key_set".into(), json!(s["api_key"].as_str().is_some_and(|k| !k.is_empty())));
    out.insert("password_set".into(), json!(s["password"].as_str().is_some_and(|k| !k.is_empty())));
    let fp = s["fingerprint"].as_str().unwrap_or("");
    out.insert("fingerprint".into(), json!(if fp.is_empty() { String::new() } else { show_fingerprint(fp) }));
    Value::Object(out)
}

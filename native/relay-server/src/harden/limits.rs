//! The limits in force (#691), read from config.json's `"security"` object. Every field is optional; a missing, mistyped or out-of-range
//! value is the default, and a value is clamped so a typo cannot turn a protection off by accident (a zero is the default, not "no limit").

use std::time::Duration;

use serde_json::{json, Value};

/// A count of events in a window of seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
    pub count: u32,
    pub window: Duration,
}

impl Rate {
    pub const fn new(count: u32, seconds: u64) -> Self {
        Self { count, window: Duration::from_secs(seconds) }
    }
}

/// What a request is counted against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Class {
    /// Sign-in forms: password, PIN, password change.
    Login,
    /// Requests that carried an API token the server refused.
    Token,
    /// Crew and device pairing.
    Pairing,
    /// Reads of `/static/`: public files, many to a page, counted apart so a page load cannot use up the rest (#832).
    Static,
    /// Every other route.
    Default,
    /// What a signed-in Owner or Admin gets on top of [`Class::Default`]: a panel with many modules asks for much (#832).
    Operator,
}

impl Class {
    pub const ALL: [Class; 6] = [Class::Login, Class::Token, Class::Pairing, Class::Static, Class::Default, Class::Operator];

    pub fn name(self) -> &'static str {
        match self {
            Class::Login => "login",
            Class::Token => "token",
            Class::Pairing => "pairing",
            Class::Static => "static",
            Class::Default => "default",
            Class::Operator => "operator",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most a request body may carry on an ordinary route.
    pub body_bytes: u64,
    /// The most on a route that takes a file (`upload_prefixes`).
    pub upload_bytes: u64,
    pub upload_prefixes: Vec<String>,
    /// The most the request line and headers may take.
    pub header_bytes: usize,
    /// How long a client may take to send the request line and headers, and how long an idle kept-alive connection is held.
    pub header_timeout: Duration,
    /// How long a body may go without a byte.
    pub body_timeout: Duration,
    /// Open connections one address may hold on the operator panel.
    pub conns_per_peer: usize,
    /// The same on the viewer and module ports, where a whole congregation may share one address.
    pub conns_per_viewer: usize,
    /// Open connections for all addresses on all listeners together; some of them are kept for the panel.
    pub conns_total: usize,
    pub login: Rate,
    pub token: Rate,
    pub pairing: Rate,
    pub assets: Rate,
    pub default: Rate,
    pub operator: Rate,
    /// Names added to the Host allow-list, and origins added to the Origin allow-list (`https://relay.example.org`).
    pub allowed_hosts: Vec<String>,
    pub allowed_origins: Vec<String>,
    /// Send a Content-Security-Policy on HTML pages.
    pub csp: bool,
}

pub const MIB: u64 = 1 << 20;

impl Default for Limits {
    fn default() -> Self {
        Self {
            body_bytes: MIB,
            upload_bytes: 512 * MIB,
            upload_prefixes: [
                "/api/admin/signage/media",
                "/crew/api/resources/file",
                "/api/admin/audio_mixers",
                "/api/admin/ndi/tests",
                // A panel image is about 2 MiB; the handlers keep their own, smaller caps.
                "/api/admin/panels/firmware",
                "/api/admin/panels/flash",
                // A lighting show file for the builder; its handlers stop at 16 MiB.
                "/api/admin/lighting/builder",
                "/api/intercom",
                "/api/admin/intercom",
            ]
            .map(str::to_owned)
            .to_vec(),
            header_bytes: 16 * 1024,
            header_timeout: Duration::from_secs(10),
            body_timeout: Duration::from_secs(30),
            conns_per_peer: 128,
            conns_per_viewer: 512,
            conns_total: 2048,
            login: Rate::new(10, 60),
            token: Rate::new(20, 60),
            pairing: Rate::new(20, 60),
            assets: Rate::new(12_000, 60),
            default: Rate::new(1200, 60),
            operator: Rate::new(4800, 60),
            allowed_hosts: Vec::new(),
            allowed_origins: Vec::new(),
            csp: true,
        }
    }
}

fn num(v: &Value, key: &str) -> Option<u64> {
    let n = v.get(key)?;
    n.as_u64().or_else(|| n.as_str().and_then(|s| s.trim().parse().ok())).filter(|n| *n > 0)
}

fn strings(v: &Value, key: &str) -> Option<Vec<String>> {
    let list = v.get(key)?.as_array()?;
    Some(list.iter().filter_map(Value::as_str).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect())
}

fn rate(v: &Value, class: Class, default: Rate) -> Rate {
    let Some(pair) = v.get("rate").and_then(|r| r.get(class.name())).and_then(Value::as_array) else { return default };
    let n = |i: usize| pair.get(i).and_then(Value::as_u64).filter(|n| *n > 0);
    match (n(0), n(1)) {
        (Some(count), Some(seconds)) => Rate::new(u32::try_from(count).unwrap_or(u32::MAX), seconds.min(86_400)),
        _ => default,
    }
}

impl Limits {
    /// `security` is config.json's `"security"` value (anything else is "nothing saved").
    pub fn read(security: &Value) -> Self {
        let d = Self::default();
        let secs = |key: &str, fallback: Duration| num(security, key).map_or(fallback, |s| Duration::from_secs(s.min(3600)));
        Self {
            body_bytes: num(security, "body_bytes").unwrap_or(d.body_bytes).min(4096 * MIB),
            upload_bytes: num(security, "upload_bytes").unwrap_or(d.upload_bytes).min(64 * 1024 * MIB),
            upload_prefixes: strings(security, "upload_prefixes").unwrap_or(d.upload_prefixes),
            // Below 8 KiB hyper cannot parse a request at all.
            header_bytes: num(security, "header_bytes").map_or(d.header_bytes, |n| usize::try_from(n.clamp(8 * 1024, 1 << 20)).unwrap_or(d.header_bytes)),
            header_timeout: secs("header_timeout_s", d.header_timeout),
            body_timeout: secs("body_timeout_s", d.body_timeout),
            conns_per_peer: num(security, "conns_per_peer").map_or(d.conns_per_peer, |n| usize::try_from(n).unwrap_or(d.conns_per_peer)),
            conns_per_viewer: num(security, "conns_per_viewer").map_or(d.conns_per_viewer, |n| usize::try_from(n).unwrap_or(d.conns_per_viewer)),
            conns_total: num(security, "conns_total").map_or(d.conns_total, |n| usize::try_from(n).unwrap_or(d.conns_total)),
            login: rate(security, Class::Login, d.login),
            token: rate(security, Class::Token, d.token),
            pairing: rate(security, Class::Pairing, d.pairing),
            assets: rate(security, Class::Static, d.assets),
            default: rate(security, Class::Default, d.default),
            operator: rate(security, Class::Operator, d.operator),
            allowed_hosts: strings(security, "allowed_hosts").unwrap_or_default(),
            allowed_origins: strings(security, "allowed_origins").unwrap_or_default(),
            csp: security.get("csp").and_then(Value::as_bool).unwrap_or(true),
        }
    }

    pub fn rate(&self, class: Class) -> Rate {
        match class {
            Class::Login => self.login,
            Class::Token => self.token,
            Class::Pairing => self.pairing,
            Class::Static => self.assets,
            Class::Default => self.default,
            Class::Operator => self.operator,
        }
    }

    /// The cap for a body on `path` (already percent-decoded).
    pub fn body_cap(&self, path: &str) -> u64 {
        if crate::gate::under(path, &self.upload_prefixes) {
            self.upload_bytes
        } else {
            self.body_bytes
        }
    }

    /// What the Security page shows.
    pub fn describe(&self) -> Value {
        let rate = |r: Rate| json!({"count": r.count, "seconds": r.window.as_secs()});
        json!({
            "body_bytes": self.body_bytes,
            "upload_bytes": self.upload_bytes,
            "upload_prefixes": self.upload_prefixes,
            "header_bytes": self.header_bytes,
            "header_timeout_s": self.header_timeout.as_secs(),
            "body_timeout_s": self.body_timeout.as_secs(),
            "conns_per_peer": self.conns_per_peer,
            "conns_per_viewer": self.conns_per_viewer,
            "conns_total": self.conns_total,
            "rate": {"login": rate(self.login), "token": rate(self.token), "pairing": rate(self.pairing), "static": rate(self.assets), "default": rate(self.default), "operator": rate(self.operator)},
            "allowed_hosts": self.allowed_hosts,
            "allowed_origins": self.allowed_origins,
            "csp": self.csp,
        })
    }
}

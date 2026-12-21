//! The settings under `dmx` in `config.json`: which universes to watch, what to send and where, and the captured snapshots. Everything is bounded:
//! 16 universes, 24 snapshots, 16 addresses to poll for nodes.

use std::collections::BTreeSet;
use std::fmt::Write;

use serde_json::{json, Value};

use crate::packet::{ARTNET_MAX, SACN_MAX, SLOTS};

pub const MAX_UNIVERSES: usize = 16;
pub const MAX_SNAPSHOTS: usize = 24;
pub const MAX_POLL_TARGETS: usize = 16;
pub const DEFAULT_PRIORITY: i64 = 150;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Protocol {
    ArtNet,
    Sacn,
}

impl Protocol {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "artnet" => Some(Self::ArtNet),
            "sacn" => Some(Self::Sacn),
            _ => None,
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::ArtNet => "artnet",
            Self::Sacn => "sacn",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ArtNet => "Art-Net",
            Self::Sacn => "sACN",
        }
    }
}

/// A universe by protocol and number.
pub type Universe = (Protocol, u16);

/// A universe's id on the page and the routes: `artnet-0`, `sacn-1`.
pub fn universe_id((proto, number): Universe) -> String {
    format!("{}-{number}", proto.key())
}

pub fn universe_of(raw: &Value) -> Option<Universe> {
    let proto = Protocol::parse(raw.get("proto")?.as_str()?)?;
    let number = u16::try_from(raw.get("universe")?.as_i64()?).ok()?;
    let ok = match proto {
        Protocol::ArtNet => number <= ARTNET_MAX,
        Protocol::Sacn => (1..=SACN_MAX).contains(&number),
    };
    ok.then_some((proto, number))
}

/// A name as typed: no control characters, at most 60 characters.
pub fn name(v: Option<&Value>) -> String {
    let text: String = v.and_then(Value::as_str).unwrap_or("").chars().filter(|c| !c.is_control()).take(60).collect();
    text.trim().to_owned()
}

pub fn to_hex(levels: &[u8; SLOTS]) -> String {
    let mut out = String::with_capacity(SLOTS * 2);
    for b in levels {
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub fn from_hex(text: &str) -> Option<Box<[u8; SLOTS]>> {
    if text.len() != SLOTS * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = Box::new([0u8; SLOTS]);
    for (to, pair) in out.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
        *to = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

pub fn defaults() -> Value {
    json!({"universes": [], "priority": DEFAULT_PRIORITY, "send_to": "", "poll_targets": [], "house": "", "alert_button": "", "snapshots": []})
}

fn universes(raw: Option<&Value>) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    raw.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|u| {
            let key = universe_of(u)?;
            seen.insert(key).then(|| json!({"id": universe_id(key), "proto": key.0.key(), "universe": key.1, "name": name(u.get("name")), "alert": u.get("alert") == Some(&Value::Bool(true))}))
        })
        .take(MAX_UNIVERSES)
        .collect()
}

fn frames(raw: Option<&Value>) -> Vec<Value> {
    raw.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let key = universe_of(f)?;
            let levels = f.get("levels")?.as_str().filter(|l| from_hex(l).is_some())?;
            Some(json!({"proto": key.0.key(), "universe": key.1, "levels": levels}))
        })
        .take(MAX_UNIVERSES)
        .collect()
}

fn snapshots(raw: Option<&Value>) -> Vec<Value> {
    let mut ids = BTreeSet::new();
    raw.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let id = s.get("id")?.as_str().filter(|i| !i.is_empty() && i.len() <= 24 && i.bytes().all(|b| b.is_ascii_alphanumeric()))?;
            let frames = frames(s.get("frames"));
            let label = name(s.get("name"));
            (!frames.is_empty() && !label.is_empty() && ids.insert(id.to_owned())).then(|| json!({"id": id, "name": label, "frames": frames}))
        })
        .take(MAX_SNAPSHOTS)
        .collect()
}

/// An IPv4 address to send to, or empty for the protocol's own (Art-Net broadcast, sACN multicast).
pub fn send_to(text: &str) -> Option<&str> {
    let text = text.trim();
    (text.is_empty() || text.parse::<std::net::Ipv4Addr>().is_ok()).then_some(text)
}

/// An address to poll for Art-Net nodes, for a network the broadcast poll does not reach.
pub fn poll_target(text: &str) -> Option<std::net::Ipv4Addr> {
    text.trim().parse().ok()
}

fn poll_targets(raw: Option<&Value>) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    raw.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| poll_target(t.as_str()?))
        .filter(|a| seen.insert(*a))
        .map(|a| json!(a.to_string()))
        .take(MAX_POLL_TARGETS)
        .collect()
}

pub fn clean_settings(raw: &Value) -> Value {
    let snapshots = snapshots(raw.get("snapshots"));
    let house = raw.get("house").and_then(Value::as_str).filter(|h| snapshots.iter().any(|s| s["id"] == **h)).unwrap_or("");
    let priority = raw.get("priority").and_then(Value::as_i64).map_or(DEFAULT_PRIORITY, |p| p.clamp(1, 200));
    let button: String = raw.get("alert_button").and_then(Value::as_str).unwrap_or("").chars().take(64).collect();
    let to = raw.get("send_to").and_then(Value::as_str).and_then(send_to).unwrap_or("");
    json!({"universes": universes(raw.get("universes")), "priority": priority, "send_to": to, "poll_targets": poll_targets(raw.get("poll_targets")), "house": house, "alert_button": button, "snapshots": snapshots})
}

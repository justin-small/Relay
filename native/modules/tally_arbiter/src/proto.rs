//! Socket.IO over a WebSocket, the little of it Tally Arbiter's listener clients use (`listener.py`):
//!
//! ```text
//! server  0{"sid":...,"pingInterval":25000,...}      Engine.IO open
//! client  40                                         connect to the default namespace
//! server  2   ->  client 3                           ping / pong
//! both    42["event", arg, ...]                      an event
//! ```
//!
//! Each Tally Arbiter device is a camera: number 1 is the first device, in the order Tally Arbiter lists them.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

pub const MAX_DEVICES: usize = 64;
pub const MAX_BUSES: usize = 16;

/// One Engine.IO text frame, read.
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    Open(Option<Value>),
    Ping,
    Pong,
    Connect,
    Event(String, Vec<Value>),
    Close,
    Other,
}

pub fn encode_event(name: &str, args: &[Value]) -> String {
    let mut all = vec![Value::String(name.to_owned())];
    all.extend(args.iter().cloned());
    format!("42{}", Value::Array(all))
}

pub fn decode(frame: &str) -> Frame {
    let Some(head) = frame.chars().next() else { return Frame::Other };
    match head {
        '0' => return Frame::Open(serde_json::from_str(&frame[1..]).ok()),
        '2' => return Frame::Ping,
        '3' => return Frame::Pong,
        '1' => return Frame::Close,
        _ => {}
    }
    if frame.starts_with("40") {
        return Frame::Connect;
    }
    if frame.starts_with("41") {
        return Frame::Close;
    }
    if let Some(body) = frame.strip_prefix("42") {
        // A namespace prefix such as 42/admin,[...]
        let body = if body.starts_with('[') { body } else { body.split_once(',').map_or("", |(_, rest)| rest) };
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(body) {
            if let Some(Value::String(name)) = items.first() {
                return Frame::Event(name.clone(), items[1..].to_vec());
            }
        }
    }
    Frame::Other
}

/// `states` maps a device id to the ids of the busses that device is on now.
pub fn cameras_from(devices: &[Value], buses: &[Value], states: &BTreeMap<String, BTreeSet<String>>) -> Vec<Value> {
    let of_type = |kind: &str| -> BTreeSet<&str> { buses.iter().filter(|b| b["type"] == kind).filter_map(|b| b["id"].as_str()).collect() };
    let (program, preview) = (of_type("program"), of_type("preview"));
    let mut out = Vec::new();
    for (i, d) in devices.iter().take(MAX_DEVICES).enumerate() {
        let Some(id) = d["id"].as_str() else { continue };
        let on = states.get(id);
        let any = |set: &BTreeSet<&str>| on.is_some_and(|on| on.iter().any(|b| set.contains(b.as_str())));
        out.push(json!({"n": i + 1, "name": d["name"].as_str().unwrap_or(""), "program": any(&program), "preview": any(&preview)}));
    }
    out
}

/// A camera number an admin fixed to one Tally Arbiter device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    pub n: u64,
    pub device: String,
    /// The device's name when it was pinned, to say which one is missing.
    pub name: String,
}

/// The number the device `id` has by its place in the list.
pub fn place(devices: &[Value], id: &str) -> Option<u64> {
    devices.iter().take(MAX_DEVICES).position(|d| d["id"] == id).and_then(|i| u64::try_from(i + 1).ok())
}

/// The cameras with the pinned numbers put in. A pinned number is its device's, found by id alone, or nobody's: it is left out while that device is not
/// listed, so no screen shows another camera under it. Every other number stays the place in the list.
pub fn pinned(by_place: Vec<Value>, devices: &[Value], pins: &[Pin]) -> Vec<Value> {
    if pins.is_empty() {
        return by_place;
    }
    let fixed: Vec<Value> = pins
        .iter()
        .filter_map(|p| {
            let at = place(devices, &p.device)?;
            let mut cam = by_place.iter().find(|c| c["n"] == at)?.clone();
            cam["n"] = json!(p.n);
            Some(cam)
        })
        .collect();
    let mut out: Vec<Value> = by_place.into_iter().filter(|c| !pins.iter().any(|p| c["n"] == p.n)).chain(fixed).collect();
    out.sort_by_key(|c| c["n"].as_u64());
    out
}

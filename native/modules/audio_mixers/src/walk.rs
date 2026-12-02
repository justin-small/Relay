//! The sound desk step of the "No sound?" walk (`walk.py`): is the desk channel that feeds Relay muted. Sends nothing.
//!
//! Core asks `nosound.audio_mixers` with the input's status. The desk is found through the Dante module's read-only routing (`dante.routing`, provided only
//! while that module is on): the receive channel that feeds Relay is subscribed to `<channel>@<device>`; when that device is one of the desks configured here
//! (its address is the desk's host, or its name is the desk's name) and the channel's name is a strip on the desk, the step says whether that strip is muted.
//! A desk Relay cannot hear, a mute it has not heard (Allen & Heath desks say it only when it changes) or a channel it cannot tie to a strip is "unknown",
//! never a guess. When no configured desk feeds Relay this adds nothing.

use std::collections::BTreeSet;
use std::sync::Arc;

use relay_core::caps::{DeviceList, InterfacesCap, DANTE_ROUTING, INTERFACES};
use relay_core::text::{fold, same_name};
use relay_core::Host;
use serde_json::{json, Value};

use crate::service::{Desk, Service};

const TITLE_MAX: usize = 80;
const TEXT_MAX: usize = 300;

fn clean(text: &str, limit: usize) -> String {
    text.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(limit).collect()
}

/// One step of the walk (`nosound.step`): `checked` says what Relay looked at and found; `look` what the person should do next (shown when it failed).
pub fn step(id: &str, title: &str, state: &str, checked: &str, look: &str) -> Value {
    let state = if ["ok", "fail", "unknown", "skipped"].contains(&state) { state } else { "unknown" };
    json!({"id": clean(id, 40), "title": clean(title, TITLE_MAX), "state": state, "checked": clean(checked, TEXT_MAX), "look": clean(look, TEXT_MAX)})
}

/// `[(Dante device, channel label)]` that feed the input's channel, from this computer's own Dante device.
fn feeds<'a>(audio: &Value, devices: &'a [Value], here: &BTreeSet<String>) -> Vec<(&'a Value, String)> {
    let ips = |d: &Value| d["ips"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|ip| here.contains(ip));
    let Some(mine) = devices.iter().find(|d| ips(d)) else { return Vec::new() };
    let Some(subs) = mine["subscriptions"].as_array() else { return Vec::new() };
    let channel = audio["channel"].as_i64().filter(|_| !audio["channel"].is_boolean());
    let mut out = Vec::new();
    for s in subs {
        if s["status"] == json!("none") || channel.is_some_and(|c| s["channel"].as_i64() != Some(c + 1)) {
            continue;
        }
        let source = s["source"].as_str().unwrap_or("");
        let (label, device) = source.rsplit_once('@').unwrap_or(("", source));
        let wanted = fold(device);
        if let Some(src) = devices.iter().find(|d| fold(d["name"].as_str().unwrap_or("")) == wanted) {
            if !label.trim().is_empty() {
                out.push((src, label.trim().to_owned()));
            }
        }
    }
    out
}

pub fn steps(audio: &Value, devices: &[Value], here: &BTreeSet<String>, desks: &[Arc<Desk>]) -> Vec<Value> {
    for (src, label) in feeds(audio, devices, here) {
        let src_ips: Vec<&str> = src["ips"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let src_name = src["name"].as_str().unwrap_or("");
        let Some(desk) = desks.iter().find(|d| (!d.cfg.host.is_empty() && src_ips.contains(&d.cfg.host.as_str())) || same_name(&d.cfg.name, src_name)) else { continue };
        let name = &desk.cfg.name;
        let title = format!("{name} channel is not muted");
        let ask = format!("Look at {name}: is the channel \"{label}\" muted?");
        if !desk.driver.connected() {
            return vec![step("desk_mute", &title, "unknown", &format!("Relay cannot hear {name} right now."), &ask)];
        }
        let strip = desk.mirror.read().strips.iter().find(|s| same_name(&s.shown(), &label)).cloned();
        return vec![match strip {
            None => step("desk_mute", &title, "unknown", &format!("Relay cannot tell which {name} channel is \"{label}\"."), &ask),
            Some(s) => match s.muted {
                None => step("desk_mute", &title, "unknown", &format!("{name} has not told Relay whether {} is muted.", s.shown()), &ask),
                Some(true) => step("desk_mute", &title, "fail", &format!("{} is muted on {name}.", s.shown()), &format!("Unmute {} on {name}, or ask the operator to.", s.shown())),
                Some(false) => step("desk_mute", &title, "ok", &format!("{} is not muted on {name}.", s.shown()), ""),
            },
        }];
    }
    Vec::new()
}

/// What `nosound.audio_mixers` runs: the walk's input, the Dante module's devices (when it is on) and this computer's addresses.
pub fn run(host: &Host, service: &Service, audio: &Value) -> Vec<Value> {
    let Some(devices) = host.using::<DeviceList>(DANTE_ROUTING) else { return Vec::new() };
    let here: BTreeSet<String> = host.using::<InterfacesCap>(INTERFACES).map(|f| (f.0)().into_iter().flat_map(|p| p.addresses).collect()).unwrap_or_default();
    steps(audio, &(devices.0)(), &here, &service.desks())
}

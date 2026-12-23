//! Blackmagic admin routes (`routes.py`, #243, #386, #432, #433). Mounted by the registry, so each answers 404 while the module is off.
//!
//! Control routes take `"device": "<id>"` in the body to say which device; the ATEM routes without it act on the first switcher, so a page or tool written for
//! one switcher keeps working. Every device has a `kind`: `atem`, `hyperdeck` or `videohub`, and a control route refuses a device of another kind.
//! A note, a cable, a preset and a Videohub route are core's when it offers them (see `book.rs`), else kept in `config.json`.


use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use relay_core::gate::{building_of_item, gate, gate_in, Buildings};
use relay_core::gear::{GearError, PortEnd};
use relay_core::routes::{RouteError, Routes};
use relay_core::text::same_name;
use relay_core::Host;
use serde_json::{json, Value};

use crate::book::{self, port_channel, preset_scope};
use crate::service::{Device, Service};
use crate::textlink::Failed;
use crate::settings::{clean_device, clean_host, clean_label, clean_offset, default_name, default_port, is_port_key, kind_name, new_id, text, DRAWINGS, KINDS, MAX_CABLES, MAX_DEVICES, MAX_PORTS, MAX_PRESETS, NAME_MAX, NOTE_MAX, PLACES};
use crate::videohub;
use crate::web::{error, int, object, object_or_empty};

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub service: Arc<Service>,
}

fn snapshot(c: &Ctx) -> Response {
    Json(c.service.snapshot()).into_response()
}

fn done(ok: bool, what: &str) -> Response {
    if ok {
        Json(json!({"ok": true})).into_response()
    } else {
        error(409, &format!("{what} is not connected."))
    }
}

/// The answer for a command a deck or router did not take.
fn failed(what: &str, why: Failed) -> Response {
    match why {
        Failed::NotConnected => done(false, what),
        Failed::NoAnswer => error(409, &format!("{what} did not answer, so Relay cannot say it was done.")),
        Failed::Refused(sentence) => error(409, sentence),
    }
}

async fn admin_state(State(c): State<Ctx>) -> Response {
    c.service.reload().await;
    snapshot(&c)
}

fn route_failed(e: &RouteError) -> Response {
    match e {
        RouteError::Refused(sentence) => error(409, sentence),
        RouteError::Unavailable => error(503, "The database is down, so that cannot be done right now."),
    }
}

/// The device's gear id, made when core has not listed it yet.
async fn gear_of(gear: &dyn relay_core::gear::Gear, dev: &Value) -> Result<i64, GearError> {
    match dev["gear_id"].as_i64() {
        Some(id) => Ok(id),
        None => Ok(book::write(gear, dev, None).await?.id),
    }
}

// ------------------------------------------------------------------------------------------------------------------------ the device list
/// The first camera number for a new switcher: 0 for the first, else the next free hundred.
fn next_offset(items: &[Value]) -> i64 {
    let used: Vec<i64> = items.iter().filter(|d| d["kind"] == json!("atem") && d["tally"] == json!(true)).filter_map(|d| d["tally_offset"].as_i64()).collect();
    (0..=900).step_by(100).find(|n| !used.contains(n)).unwrap_or(0)
}

/// Copy the editable fields from a request onto a device. A sentence when one is not usable.
fn apply(item: &mut Value, payload: &Value) -> Option<&'static str> {
    if let Some(host) = payload.get("host") {
        let Some(h) = host.as_str() else { return Some("That is not an address: use the device's IP address, like 192.168.1.240.") };
        if !h.trim().is_empty() && clean_host(host).is_empty() {
            return Some("That is not an address: use the device's IP address, like 192.168.1.240.");
        }
        item["host"] = json!(clean_host(host));
    }
    if let Some(port) = payload.get("port") {
        if int(port, 1, 65535).is_none() {
            return Some("The port is a number from 1 to 65535.");
        }
        item["port"] = port.clone();
    }
    if let Some(name) = payload.get("name") {
        if name.as_str().is_none_or(|n| n.trim().is_empty()) {
            return Some("Give the device a name.");
        }
        item["name"] = name.clone();
    }
    if let Some(enabled) = payload.get("enabled") {
        if !enabled.is_boolean() {
            return Some("'enabled' is true or false.");
        }
        item["enabled"] = enabled.clone();
    }
    if item["kind"] == json!("atem") {
        if let Some(tally) = payload.get("tally") {
            if !tally.is_boolean() {
                return Some("'tally' is true or false.");
            }
            item["tally"] = tally.clone();
        }
        if let Some(offset) = payload.get("tally_offset") {
            if int(offset, 0, 900).is_none() {
                return Some("The first camera number is from 1 to 901.");
            }
            item["tally_offset"] = json!(clean_offset(offset));
        }
    }
    if let Some(drawing) = payload.get("drawing") {
        if !drawing.as_str().is_some_and(|d| d.is_empty() || DRAWINGS.iter().any(|(k, _)| k == &d)) {
            return Some("Choose a drawing from the list, or Automatic.");
        }
        item["drawing"] = drawing.clone();
    }
    if let Some(place) = payload.get("place") {
        if !place.as_str().is_some_and(|p| p.is_empty() || PLACES.contains(&p)) {
            return Some("A device sits in the rack or on the shelf.");
        }
        item["place"] = place.clone();
    }
    for key in ["uid", "model"] {
        if payload[key].is_string() {
            item[key] = payload[key].clone();
        }
    }
    None
}

fn without_view(mut d: Value) -> Value {
    if let Some(o) = d.as_object_mut() {
        o.remove("position");
        o.remove("gear_id");
    }
    d
}

async fn admin_add(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let _edit = c.service.edits.lock().await;
    c.service.reload().await;
    let items = c.service.devices_cfg();
    if items.len() >= MAX_DEVICES {
        return error(400, &format!("Relay follows at most {MAX_DEVICES} Blackmagic devices."));
    }
    let kind = match payload.get("kind") {
        None => "atem",
        Some(k) => match KINDS.iter().find(|x| k.as_str() == Some(x)) {
            Some(k) => k,
            None => return error(400, "Choose ATEM, HyperDeck or Videohub."),
        },
    };
    let port = default_port(kind);
    let host = clean_host(&payload["host"]);
    if !host.is_empty() && items.iter().any(|d| d["host"] == json!(host) && d["kind"] == json!(kind) && d["port"] == *payload.get("port").unwrap_or(&json!(port))) {
        return error(409, "That device is already in the list.");
    }
    let same = items.iter().filter(|d| d["kind"] == json!(kind)).count();
    let mut item = json!({"id": new_id(), "kind": kind, "name": format!("{} {}", default_name(kind), same + 1), "host": "", "port": port, "enabled": true});
    if kind == "atem" {
        item["tally"] = json!(true);
        item["tally_offset"] = json!(next_offset(&items));
    }
    if let Some(problem) = apply(&mut item, &payload) {
        return error(400, problem);
    }
    if item["host"] == json!("") {
        return error(400, "Enter the device's address.");
    }
    let Some(item) = clean_device(&item, "") else { return error(400, "Enter the device's address.") };
    let mut all: Vec<Value> = items.into_iter().map(without_view).collect();
    all.push(item.clone());
    if !c.service.store(&all, false).await {
        return error(500, "The settings could not be saved.");
    }
    c.service.sync().await;
    c.host.note(&parts, "blackmagic.device_add", &format!("Added a Blackmagic {}", kind_name(kind)), item["name"].as_str().unwrap_or(""), Some(json!({"host": item["host"], "kind": kind}))).await;
    snapshot(&c)
}

async fn admin_edit(State(c): State<Ctx>, Path(device_id): Path<String>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let _edit = c.service.edits.lock().await;
    c.service.reload().await;
    let items = c.service.devices_cfg();
    let Some(at) = items.iter().position(|d| d["id"] == json!(device_id)) else { return error(404, "That device is not in the list.") };
    let mut item = items[at].clone();
    if let Some(problem) = apply(&mut item, &payload) {
        return error(400, problem);
    }
    if item["host"] == json!("") {
        return error(400, "Enter the device's address.");
    }
    let mut all: Vec<Value> = items.into_iter().map(without_view).collect();
    all[at] = clean_device(&without_view(item.clone()), "").unwrap_or_else(|| all[at].clone());
    if !c.service.store(&all, false).await {
        return error(500, "The settings could not be saved.");
    }
    c.service.sync().await;
    let detail: serde_json::Map<String, Value> = ["host", "port", "enabled", "tally", "tally_offset"].iter().filter(|k| payload.get(**k).is_some()).map(|k| ((*k).to_owned(), payload[*k].clone())).collect();
    let name: String = item["name"].as_str().unwrap_or("").chars().take(NAME_MAX).collect();
    c.host.note(&parts, "blackmagic.device_edit", &format!("Changed a Blackmagic {}", kind_name(item["kind"].as_str().unwrap_or("atem"))), &name, Some(Value::Object(detail))).await;
    snapshot(&c)
}

async fn admin_remove(State(c): State<Ctx>, Path(device_id): Path<String>, req: Request) -> Response {
    let parts = req.into_parts().0;
    let _edit = c.service.edits.lock().await;
    c.service.reload().await;
    let items = c.service.devices_cfg();
    let Some(item) = items.iter().find(|d| d["id"] == json!(device_id)).cloned() else { return error(404, "That device is not in the list.") };
    let rest: Vec<Value> = items.into_iter().filter(|d| d["id"] != json!(device_id)).map(without_view).collect();
    if !c.service.store(&rest, false).await {
        return error(500, "The settings could not be saved.");
    }
    c.service.sync().await;
    c.host.note(&parts, "blackmagic.device_remove", &format!("Removed a Blackmagic {}", kind_name(item["kind"].as_str().unwrap_or("atem"))), item["name"].as_str().unwrap_or(""), None).await;
    snapshot(&c)
}

// ------------------------------------------------------------------------------------------------------------------------------ the rack
/// Put the devices in a new order (the order the rack is drawn in): `{"ids": [...]}`, every device once.
async fn admin_order(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let _edit = c.service.edits.lock().await;
    c.service.reload().await;
    let items = c.service.devices_cfg();
    let ids: Option<Vec<String>> = payload["ids"].as_array().map(|a| a.iter().map(|i| i.as_str().map_or_else(|| i.to_string(), str::to_owned)).collect());
    let mut have: Vec<String> = items.iter().map(|d| d["id"].as_str().unwrap_or("").to_owned()).collect();
    let Some(ids) = ids.filter(|ids| {
        let mut s = ids.clone();
        s.sort();
        have.sort();
        s == have
    }) else {
        return error(400, "List every device once, in the new order.");
    };
    let ordered: Vec<Value> = ids.iter().filter_map(|i| items.iter().find(|d| d["id"] == json!(i)).cloned()).map(without_view).collect();
    if !c.service.store(&ordered, true).await {
        return error(500, "The settings could not be saved.");
    }
    c.service.sync().await;
    c.host.note(&parts, "blackmagic.order", "Changed the order of the Blackmagic rack", "", None).await;
    snapshot(&c)
}

/// The note on one connector: `{"device", "port", "text"}`. Empty text removes it.
async fn admin_note(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let _edit = c.service.edits.lock().await;
    c.service.reload().await;
    let items = c.service.devices_cfg();
    let Some(at) = items.iter().position(|d| d["id"] == payload["device"]) else { return error(404, "That device is not in the list.") };
    let port = payload["port"].as_str().filter(|p| is_port_key(p));
    let Some(port) = port else { return error(400, "Which connector is the note for?") };
    let raw = payload.get("text").unwrap_or(&json!("")).clone();
    let Some(raw) = raw.as_str().filter(|t| t.chars().count() <= NOTE_MAX) else { return error(400, &format!("A note is up to {NOTE_MAX} characters.")) };
    let note = text(&json!(raw), NOTE_MAX);
    if let Some(gear) = c.service.gear() {
        let written = async { gear.set_note(&PortEnd { gear: gear_of(gear.as_ref(), &items[at]).await?, key: port.to_owned() }, &note).await }.await;
        if written.is_err() {
            return error(503, "The database is down, so notes cannot be saved right now.");
        }
        c.service.reload().await;
        c.host.note(&parts, "blackmagic.note", "Changed a note on a Blackmagic connector", items[at]["name"].as_str().unwrap_or(""), Some(json!({"port": port}))).await;
        return snapshot(&c);
    }
    let mut all: Vec<Value> = items.into_iter().map(without_view).collect();
    let notes = all[at]["notes"].as_object().cloned().unwrap_or_default();
    let mut notes = notes;
    if note.is_empty() {
        notes.remove(port);
    } else {
        notes.insert(port.to_owned(), json!(note));
    }
    all[at]["notes"] = Value::Object(notes);
    if !c.service.save(&all) {
        return error(500, "The settings could not be saved.");
    }
    c.host.note(&parts, "blackmagic.note", "Changed a note on a Blackmagic connector", all[at]["name"].as_str().unwrap_or(""), Some(json!({"port": port}))).await;
    snapshot(&c)
}

/// A cable between two connectors: `{"a": [device, port], "b": [device, port]}`.
async fn admin_cable_add(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let _edit = c.service.edits.lock().await;
    c.service.reload().await;
    let items = c.service.devices_cfg();
    let mut ends: Vec<(String, String)> = Vec::new();
    for key in ["a", "b"] {
        let end = payload[key].as_array().filter(|e| e.len() == 2);
        let ok = end.and_then(|e| Some((e[0].as_str()?, e[1].as_str()?))).filter(|(d, p)| items.iter().any(|i| i["id"] == json!(d)) && is_port_key(p));
        let Some((d, p)) = ok else { return error(400, "Pick a connector on a device in the list for each end.") };
        ends.push((d.to_owned(), p.to_owned()));
    }
    if ends[0] == ends[1] {
        return error(400, "A cable joins two different ports.");
    }
    let audit = json!({"a": [ends[0].0, ends[0].1], "b": [ends[1].0, ends[1].1]});
    if let Some(gear) = c.service.gear() {
        let written: Result<(), GearError> = async {
            let mut ports = Vec::new();
            for (device, key) in &ends {
                let dev = items.iter().find(|d| d["id"] == json!(device)).ok_or(GearError::Unavailable)?;
                ports.push(PortEnd { gear: gear_of(gear.as_ref(), dev).await?, key: key.clone() });
            }
            gear.cable_add(&ports[0], &ports[1]).await
        }
        .await;
        match written {
            Ok(()) => {}
            Err(GearError::Refused { key, sentence }) => return error(if key == "exists" { 409 } else { 400 }, sentence),
            Err(GearError::Unavailable) => return error(503, "The database is down, so cables cannot be saved right now."),
        }
        c.service.reload().await;
        c.host.note(&parts, "blackmagic.cable_add", "Added a cable between Blackmagic connectors", "", Some(audit)).await;
        return snapshot(&c);
    }
    let mut cables = c.service.saved()["cables"].as_array().cloned().unwrap_or_default();
    let same = |cab: &Value| {
        let e = |k: &str| (cab[k][0].as_str().unwrap_or("").to_owned(), cab[k][1].as_str().unwrap_or("").to_owned());
        (e("a") == ends[0] && e("b") == ends[1]) || (e("a") == ends[1] && e("b") == ends[0])
    };
    if cables.iter().any(same) {
        return error(409, "Those two ports are already cabled.");
    }
    if cables.len() >= MAX_CABLES {
        return error(400, &format!("Relay keeps at most {MAX_CABLES} cables."));
    }
    cables.push(json!({"id": new_id(), "a": [ends[0].0, ends[0].1], "b": [ends[1].0, ends[1].1]}));
    let all: Vec<Value> = items.into_iter().map(without_view).collect();
    if !c.service.save_with(&all, json!(cables)) {
        return error(500, "The settings could not be saved.");
    }
    c.host.note(&parts, "blackmagic.cable_add", "Added a cable between Blackmagic connectors", "", Some(audit)).await;
    snapshot(&c)
}

async fn admin_cable_remove(State(c): State<Ctx>, Path(cable_id): Path<String>, req: Request) -> Response {
    let parts = req.into_parts().0;
    let _edit = c.service.edits.lock().await;
    if let Some(gear) = c.service.gear() {
        let Ok(id) = cable_id.parse::<i64>() else { return error(404, "That cable does not exist.") };
        match gear.cable_remove(id).await {
            Ok(()) => {}
            Err(GearError::Refused { key, sentence }) => return error(if key == "no_cable" { 404 } else { 409 }, sentence),
            Err(GearError::Unavailable) => return error(503, "The database is down, so cables cannot be removed right now."),
        }
        c.service.reload().await;
        c.host.note(&parts, "blackmagic.cable_remove", "Removed a cable between Blackmagic connectors", "", None).await;
        return snapshot(&c);
    }
    let mut cables = c.service.saved()["cables"].as_array().cloned().unwrap_or_default();
    let before = cables.len();
    cables.retain(|cab| cab["id"] != json!(cable_id));
    if cables.len() == before {
        return error(404, "That cable does not exist.");
    }
    let all: Vec<Value> = c.service.devices_cfg().into_iter().map(without_view).collect();
    if !c.service.save_with(&all, json!(cables)) {
        return error(500, "The settings could not be saved.");
    }
    c.host.note(&parts, "blackmagic.cable_remove", "Removed a cable between Blackmagic connectors", "", None).await;
    snapshot(&c)
}

/// Look for Blackmagic gear: mDNS always, and the subnet probe when asked (`{"probe": true}`).
async fn admin_scan(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object_or_empty(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let finder = c.service.finder();
    let mut found = (finder.discover)().await;
    let probed = payload["probe"] == json!(true);
    if probed {
        let have: Vec<String> = found.iter().filter_map(|f| f["address"].as_str().filter(|a| !a.is_empty()).map(str::to_owned)).collect();
        for f in (finder.probe)().await {
            if !have.iter().any(|a| Some(a.as_str()) == f["address"].as_str()) {
                found.push(f);
            }
        }
    }
    let items = c.service.devices_cfg();
    for f in &mut found {
        let uid = f["uid"].as_str().unwrap_or("").to_lowercase();
        let address = f["address"].as_str().unwrap_or("").to_owned();
        let hit = items.iter().find(|d| d["kind"] == f["family"] && ((!uid.is_empty() && d["uid"].as_str().unwrap_or("").to_lowercase() == uid) || (!address.is_empty() && d["host"] == json!(address))));
        f["added"] = hit.map_or(Value::Null, |d| d["id"].clone());
    }
    c.host.note(&parts, "blackmagic.scan", "Looked for Blackmagic devices on the network", "", Some(json!({"found": found.len(), "probe": probed}))).await;
    Json(json!({"found": found, "probed": probed})).into_response()
}

// ---------------------------------------------------------------------------------------------------------------------------- control
/// The device a control request is for, or an error response.
fn target(c: &Ctx, payload: &Value, kind: &str) -> Result<Arc<Device>, Response> {
    match c.service.device(&payload["device"]).filter(|d| d.kind() == kind) {
        Some(d) => Ok(d),
        None => Err(error(404, &format!("That {} is not in the list.", if kind == "atem" { "switcher" } else { kind_name(kind) }))),
    }
}

fn me(c: &Ctx, dev: &Device, payload: &Value) -> Option<u8> {
    let (mixes, _) = c.service.limits(Some(dev));
    int(payload.get("me").unwrap_or(&json!(0)), 0, (mixes - 1).max(0)).and_then(|m| u8::try_from(m).ok())
}

fn where_(dev: &Device, me: u8) -> String {
    format!("{} M/E {}", dev.name(), u32::from(me) + 1)
}

/// The common start of a mix-effect route: the switcher, then its mix effect.
fn switcher(c: &Ctx, payload: &Value) -> Result<(Arc<Device>, u8), Response> {
    let dev = target(c, payload, "atem")?;
    match me(c, &dev, payload) {
        Some(m) => Ok((dev, m)),
        None => Err(error(400, "That mix effect does not exist.")),
    }
}

async fn admin_cut(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (dev, me) = match switcher(&c, &payload) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let ok = c.service.cut(&dev, me);
    if ok {
        c.host.note(&parts, "blackmagic.cut", "Cut on the ATEM", &where_(&dev, me), None).await;
    }
    done(ok, "The switcher")
}

async fn admin_auto(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (dev, me) = match switcher(&c, &payload) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let ok = c.service.auto(&dev, me);
    if ok {
        c.host.note(&parts, "blackmagic.auto", "Took an auto transition on the ATEM", &where_(&dev, me), None).await;
    }
    done(ok, "The switcher")
}

async fn admin_ftb(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (dev, me) = match switcher(&c, &payload) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let ok = c.service.fade_to_black(&dev, me);
    if ok {
        c.host.note(&parts, "blackmagic.fade_to_black", "Fade to black on the ATEM", &where_(&dev, me), None).await;
    }
    done(ok, "The switcher")
}

async fn source_route(c: Ctx, req: Request, program: bool) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let dev = match target(&c, &payload, "atem") {
        Ok(d) => d,
        Err(r) => return r,
    };
    let (me, source) = (me(&c, &dev, &payload), int(&payload["source"], 0, 65535));
    let (Some(me), Some(source)) = (me, source.and_then(|s| u16::try_from(s).ok())) else { return error(400, "Choose a mix effect and an input.") };
    let ok = if program { c.service.set_program(&dev, me, source) } else { c.service.set_preview(&dev, me, source) };
    if ok {
        let (action, summary) = if program { ("blackmagic.program", "Put an input on program") } else { ("blackmagic.preview", "Put an input on preview") };
        c.host.note(&parts, action, summary, &where_(&dev, me), Some(json!({"source": source}))).await;
    }
    done(ok, "The switcher")
}

async fn admin_program(State(c): State<Ctx>, req: Request) -> Response {
    source_route(c, req, true).await
}

async fn admin_preview(State(c): State<Ctx>, req: Request) -> Response {
    source_route(c, req, false).await
}

async fn admin_dsk(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let dev = match target(&c, &payload, "atem") {
        Ok(d) => d,
        Err(r) => return r,
    };
    let (_, keyers) = c.service.limits(Some(&dev));
    let keyer = int(payload.get("keyer").unwrap_or(&json!(0)), 0, (keyers - 1).max(0)).and_then(|k| u8::try_from(k).ok());
    let action = payload["action"].as_str().filter(|a| matches!(*a, "auto" | "on" | "off"));
    let (Some(keyer), Some(action), true) = (keyer, action, keyers != 0) else { return error(400, "Choose a downstream key and auto, on or off.") };
    let ok = c.service.downstream(&dev, keyer, action);
    if ok {
        c.host.note(&parts, "blackmagic.downstream_key", "Changed a downstream key on the ATEM", &format!("{} key {}", dev.name(), u32::from(keyer) + 1), Some(json!({"action": action}))).await;
    }
    done(ok, "The switcher")
}

async fn admin_macro(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let dev = match target(&c, &payload, "atem") {
        Ok(d) => d,
        Err(r) => return r,
    };
    let action = match payload.get("action") {
        None => Some("run"),
        Some(a) => a.as_str().filter(|a| matches!(*a, "run" | "stop")),
    };
    let slot = int(payload.get("slot").unwrap_or(&json!(0)), 0, 99).and_then(|s| u16::try_from(s).ok());
    let (Some(action), Some(slot)) = (action, slot) else { return error(400, "Choose a macro and run or stop.") };
    let ok = c.service.macro_(&dev, slot, action);
    if ok {
        c.host.note(&parts, "blackmagic.macro", "Ran or stopped an ATEM macro", &dev.name(), Some(json!({"slot": slot, "action": action}))).await;
    }
    done(ok, "The switcher")
}

// ------------------------------------------------------------------------------------------------------------------------------ HyperDeck
async fn admin_deck(State(c): State<Ctx>, Path(action): Path<String>, req: Request) -> Response {
    if !matches!(action.as_str(), "record" | "stop" | "play") {
        return error(404, "Choose record, stop or play.");
    }
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let dev = match target(&c, &payload, "hyperdeck") {
        Ok(d) => d,
        Err(r) => return r,
    };
    let Some(deck) = dev.deck() else { return done(false, "The HyperDeck") };
    if let Err(why) = deck.send_asking(&format!("{action}\r\n")).await {
        return failed("The HyperDeck", why);
    }
    c.host.note(&parts, &format!("blackmagic.hyperdeck_{action}"), &format!("HyperDeck: {action}"), &dev.name(), None).await;
    done(true, "The HyperDeck")
}

// ------------------------------------------------------------------------------------------------------------------------------ Videohub
/// The connected Videohub a request is for, or an error response.
fn hub_of(c: &Ctx, payload: &Value) -> Result<(Arc<Device>, Arc<crate::service::Hub>), Response> {
    let dev = target(c, payload, "videohub")?;
    match c.service.hub(&dev) {
        Some(h) => Ok((dev, h)),
        None => Err(error(409, "The Videohub is not connected.")),
    }
}

fn port_of(hub: &crate::service::Hub, value: &Value, kind: &str) -> Option<i64> {
    let limit = hub.read(|w| if kind == "output" { w.state.outputs } else { w.state.inputs });
    if limit == 0 {
        None
    } else {
        int(value, 0, (limit - 1).max(0))
    }
}

async fn admin_hub_route(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (dev, hub) = match hub_of(&c, &payload) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let (out, src) = (port_of(&hub, &payload["output"], "output"), port_of(&hub, &payload["input"], "input"));
    let (Some(out), Some(src)) = (out, src) else { return error(400, "Choose an output and an input that exist.") };
    if !hub.read(|w| w.can_route(out)) {
        return error(409, "Another control surface has locked that output.");
    }
    // A core route, so the same route is shown and can be changed from another page or a board; directly when core cannot.
    let core = match c.service.core_routes() {
        Some(routes) => set_core_route(routes.as_ref(), &dev.id(), out, src).await,
        None => None,
    };
    if let Some(problems) = core {
        if let Some(problem) = problems.first() {
            return error(409, problem);
        }
    } else {
        let Some(text) = videohub::route_text(&BTreeMap::from([(out, src)])) else { return error(409, "The Videohub is not connected.") };
        if let Err(why) = hub.send_asking(&text).await {
            return failed("The Videohub", why);
        }
    }
    c.host.note(&parts, "blackmagic.videohub_route", "Changed a Videohub route", &dev.name(), Some(json!({"output": out + 1, "input": src + 1}))).await;
    Json(json!({"ok": true})).into_response()
}

/// What would not apply, or `None` when core could not take the route.
async fn set_core_route(routes: &dyn Routes, device: &str, output: i64, input: i64) -> Option<Vec<String>> {
    let to = port_channel(routes, device, true, output).await.ok()??;
    let from = port_channel(routes, device, false, input).await.ok()??;
    routes.set(&to, &from).await.ok()
}

/// A preset of core's, saved from what the router routes now.
async fn save_core_preset(routes: &dyn Routes, device: &str, name: &str, routing: &BTreeMap<i64, i64>) -> Result<(), Response> {
    let mut outputs = Vec::new();
    for (output, input) in routing {
        let channel = port_channel(routes, device, true, *output).await.map_err(|e| route_failed(&e))?;
        port_channel(routes, device, false, *input).await.map_err(|e| route_failed(&e))?;
        outputs.extend(channel);
    }
    if outputs.is_empty() {
        return Err(error(409, "Relay has not listed this Videohub's outputs yet."));
    }
    let scope = preset_scope(device);
    let held = routes.salvos(&scope).await.map_err(|e| route_failed(&e))?;
    let same = held.iter().find(|v| same_name(v["name"].as_str().unwrap_or(""), name)).and_then(|v| v["id"].as_i64());
    if same.is_none() && held.len() >= MAX_PRESETS {
        return Err(error(400, &format!("A Videohub keeps at most {MAX_PRESETS} presets.")));
    }
    routes.save_salvo(name, outputs, &scope, same).await.map_err(|e| route_failed(&e))?;
    Ok(())
}

/// The device's core preset with that id.
async fn core_preset(routes: &dyn Routes, device: &str, id: &str) -> Result<(i64, Value), Response> {
    let held = routes.salvos(&preset_scope(device)).await.map_err(|e| route_failed(&e))?;
    held.into_iter().find_map(|v| v["id"].as_i64().filter(|n| n.to_string() == id).map(|n| (n, v))).ok_or_else(|| error(404, "That preset is not saved."))
}

async fn admin_hub_labels(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (dev, hub) = match hub_of(&c, &payload) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let kind = payload["kind"].as_str().filter(|k| matches!(*k, "input" | "output"));
    let raw = payload["labels"].as_object().filter(|l| !l.is_empty() && l.len() <= MAX_PORTS as usize);
    let (Some(kind), Some(raw)) = (kind, raw) else { return error(400, "Send the labels to change as input or output numbers and their new names.") };
    let mut labels: BTreeMap<i64, String> = BTreeMap::new();
    for (key, t) in raw {
        let n = if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) { key.parse::<i64>().ok().and_then(|k| port_of(&hub, &json!(k), kind)) } else { None };
        let label = clean_label(t);
        let Some(n) = n.filter(|_| !label.is_empty()) else { return error(400, "Each label needs a port that exists and a name.") };
        labels.insert(n, label);
    }
    let Some(text) = videohub::labels_text(kind, &labels) else { return error(409, "The Videohub is not connected.") };
    if let Err(why) = hub.send_asking(&text).await {
        return failed("The Videohub", why);
    }
    c.host.note(&parts, "blackmagic.videohub_labels", &format!("Renamed Videohub {kind}s"), &dev.name(), Some(json!({"count": labels.len()}))).await;
    Json(json!({"ok": true})).into_response()
}

async fn admin_hub_lock(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (dev, hub) = match hub_of(&c, &payload) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let out = port_of(&hub, &payload["output"], "output");
    let action = payload["action"].as_str().filter(|a| matches!(*a, "lock" | "unlock"));
    let (Some(out), Some(action)) = (out, action) else { return error(400, "Choose an output and lock or unlock.") };
    if hub.read(|w| w.state.locks.get(&out).is_some_and(|l| l == "L")) {
        return error(409, "Another control surface holds that lock. Release it there.");
    }
    if let Err(why) = hub.send_asking(&videohub::lock_text(out, action == "lock")).await {
        return failed("The Videohub", why);
    }
    c.host.note(&parts, "blackmagic.videohub_lock", &format!("{} a Videohub output", if action == "lock" { "Locked" } else { "Unlocked" }), &dev.name(), Some(json!({"output": out + 1}))).await;
    Json(json!({"ok": true})).into_response()
}

/// Save what the router routes right now as a preset (a preset of the same name is replaced).
async fn admin_hub_preset_save(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (dev, hub) = match hub_of(&c, &payload) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let name = clean_label(&payload["name"]);
    if name.is_empty() {
        return error(400, "Give the preset a name.");
    }
    let _edit = c.service.edits.lock().await;
    let routing: BTreeMap<i64, i64> = hub.read(|w| w.state.routing.clone());
    if routing.is_empty() {
        return error(409, "The Videohub has not said what it routes yet.");
    }
    let audit = json!({"device": dev.name(), "routes": routing.len()});
    if let Some(routes) = c.service.core_routes() {
        if let Err(r) = save_core_preset(routes.as_ref(), &dev.id(), &name, &routing).await {
            return r;
        }
        c.service.reload().await;
        c.host.note(&parts, "blackmagic.videohub_preset_save", "Saved a Videohub route preset", &name, Some(audit)).await;
        return snapshot(&c);
    }
    let mut items = c.service.devices_cfg();
    let Some(at) = items.iter().position(|d| d["id"] == json!(dev.id())) else { return error(404, "That device is not in the list.") };
    let mut presets = items[at]["presets"].as_array().cloned().unwrap_or_default();
    let same = presets.iter().position(|p| same_name(p["name"].as_str().unwrap_or(""), &name));
    if same.is_none() && presets.len() >= MAX_PRESETS {
        return error(400, &format!("A Videohub keeps at most {MAX_PRESETS} presets."));
    }
    let routes: serde_json::Map<String, Value> = routing.iter().map(|(o, i)| (o.to_string(), json!(i))).collect();
    let id = same.map_or_else(new_id, |i| presets[i]["id"].as_str().unwrap_or("").to_owned());
    let preset = json!({"id": id, "name": name, "routes": routes});
    match same {
        Some(i) => presets[i] = preset,
        None => presets.push(preset),
    }
    items[at]["presets"] = json!(presets);
    let all: Vec<Value> = items.into_iter().map(without_view).collect();
    if !c.service.save(&all) {
        return error(500, "The settings could not be saved.");
    }
    c.service.sync().await;
    c.host.note(&parts, "blackmagic.videohub_preset_save", "Saved a Videohub route preset", &name, Some(audit)).await;
    snapshot(&c)
}

async fn admin_hub_preset_delete(State(c): State<Ctx>, Path((device_id, preset_id)): Path<(String, String)>, req: Request) -> Response {
    let parts = req.into_parts().0;
    let _edit = c.service.edits.lock().await;
    if let Some(routes) = c.service.core_routes() {
        let Some(dev) = c.service.device_by_id(&device_id) else { return error(404, "That preset is not saved.") };
        let (id, preset) = match core_preset(routes.as_ref(), &device_id, &preset_id).await {
            Ok(p) => p,
            Err(r) => return r,
        };
        if let Err(e) = routes.delete_salvo(id).await {
            return route_failed(&e);
        }
        c.service.reload().await;
        c.host.note(&parts, "blackmagic.videohub_preset_delete", "Deleted a Videohub route preset", preset["name"].as_str().unwrap_or(""), Some(json!({"device": dev.name()}))).await;
        return snapshot(&c);
    }
    let mut items = c.service.devices_cfg();
    let at = items.iter().position(|d| d["id"] == json!(device_id) && d["kind"] == json!("videohub"));
    let Some(dev) = c.service.device_by_id(&device_id) else { return error(404, "That preset is not saved.") };
    let found = at.and_then(|a| items[a]["presets"].as_array().and_then(|p| p.iter().position(|x| x["id"] == json!(preset_id))).map(|p| (a, p)));
    let Some((a, p)) = found else { return error(404, "That preset is not saved.") };
    let name = items[a]["presets"][p]["name"].as_str().unwrap_or("").to_owned();
    if let Some(list) = items[a]["presets"].as_array_mut() {
        list.remove(p);
    }
    let all: Vec<Value> = items.into_iter().map(without_view).collect();
    if !c.service.save(&all) {
        return error(500, "The settings could not be saved.");
    }
    c.service.sync().await;
    c.host.note(&parts, "blackmagic.videohub_preset_delete", "Deleted a Videohub route preset", &name, Some(json!({"device": dev.name()}))).await;
    snapshot(&c)
}

async fn admin_hub_preset_apply(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (dev, _hub) = match hub_of(&c, &payload) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let want = match &payload["preset"] {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_owned(),
        other => other.to_string(),
    };
    if let Some(routes) = c.service.core_routes() {
        let (id, preset) = match core_preset(routes.as_ref(), &dev.id(), &want).await {
            Ok(p) => p,
            Err(r) => return r,
        };
        let left_out = match routes.take_salvo(id).await {
            Ok(problems) => problems.len(),
            Err(e) => return route_failed(&e),
        };
        let sent = preset["routes"].as_array().map_or(0, Vec::len).saturating_sub(left_out);
        if sent == 0 {
            return error(409, "Nothing in that preset could be sent: the outputs are locked or no longer exist.");
        }
        c.host.note(&parts, "blackmagic.videohub_preset", "Recalled a Videohub route preset", preset["name"].as_str().unwrap_or(""), Some(json!({"device": dev.name(), "sent": sent, "left_out": left_out}))).await;
        return Json(json!({"ok": true, "sent": sent, "left_out": left_out})).into_response();
    }
    let cfg = c.service.devices_cfg().into_iter().find(|d| d["id"] == json!(dev.id()));
    let preset = cfg.and_then(|d| d["presets"].as_array().cloned()).unwrap_or_default().into_iter().find(|p| p["id"].as_str() == Some(want.as_str()));
    let Some(preset) = preset else { return error(404, "That preset is not saved.") };
    let pairs: BTreeMap<i64, i64> = preset["routes"].as_object().into_iter().flatten().filter_map(|(o, i)| Some((o.parse().ok()?, i.as_i64()?))).collect();
    let total = pairs.len();
    let (sent, left_out) = c.service.route(&dev, &pairs);
    if sent == 0 || total == 0 {
        return error(409, "Nothing in that preset could be sent: the outputs are locked or no longer exist.");
    }
    c.host.note(&parts, "blackmagic.videohub_preset", "Recalled a Videohub route preset", preset["name"].as_str().unwrap_or(""), Some(json!({"device": dev.name(), "sent": sent, "left_out": left_out}))).await;
    Json(json!({"ok": true, "sent": sent, "left_out": left_out})).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "blackmagic.view", r);
    // A role in the building of the device the body names is enough to run it (#1024).
    let settings = h.clone();
    let of_device: Buildings = Arc::new(move |asked| {
        let id = asked.body.get("device")?.as_str()?;
        building_of_item(settings.settings("blackmagic").as_ref(), "devices", id).map(|b| vec![b])
    });
    let control = |r| gate_in(&h, "blackmagic.control", Arc::clone(&of_device), r);
    let manage = |r| gate(&h, "blackmagic.manage", r);
    let b = "/api/admin/blackmagic";
    Router::new()
        .route(b, view(get(admin_state)))
        .route(&format!("{b}/devices"), manage(post(admin_add)))
        .route(&format!("{b}/devices/{{device_id}}"), manage(put(admin_edit)).merge(manage(delete(admin_remove))))
        .route(&format!("{b}/order"), manage(post(admin_order)))
        .route(&format!("{b}/notes"), manage(post(admin_note)))
        .route(&format!("{b}/cables"), manage(post(admin_cable_add)))
        .route(&format!("{b}/cables/{{cable_id}}"), manage(delete(admin_cable_remove)))
        .route(&format!("{b}/scan"), manage(post(admin_scan)))
        .route(&format!("{b}/cut"), control(post(admin_cut)))
        .route(&format!("{b}/auto"), control(post(admin_auto)))
        .route(&format!("{b}/fade-to-black"), control(post(admin_ftb)))
        .route(&format!("{b}/program"), control(post(admin_program)))
        .route(&format!("{b}/preview"), control(post(admin_preview)))
        .route(&format!("{b}/downstream-key"), control(post(admin_dsk)))
        .route(&format!("{b}/macro"), control(post(admin_macro)))
        .route(&format!("{b}/hyperdeck/{{action}}"), control(post(admin_deck)))
        .route(&format!("{b}/videohub/route"), control(post(admin_hub_route)))
        .route(&format!("{b}/videohub/labels"), manage(post(admin_hub_labels)))
        .route(&format!("{b}/videohub/lock"), manage(post(admin_hub_lock)))
        .route(&format!("{b}/videohub/presets"), manage(post(admin_hub_preset_save)))
        .route(&format!("{b}/videohub/presets/apply"), control(post(admin_hub_preset_apply)))
        .route(&format!("{b}/videohub/presets/{{device_id}}/{{preset_id}}"), manage(delete(admin_hub_preset_delete)))
        .with_state(c)
}

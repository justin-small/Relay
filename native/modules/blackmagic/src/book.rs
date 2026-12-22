//! What core holds about the devices (`service.py`'s `_write_gear`, `_move_notes`, `_move_cables`, `_move_presets`, #665).
//!
//! A device's name, model, drawing, place and order are core gear under the key `blackmagic:<id>`, a connector's note is
//! the note of that gear's port, a cable is a core cable and a Videohub's presets are core presets scoped to the device.
//! `config.json` keeps only what is needed to reach a device. Without the gear capability, or while the database is down,
//! all of it stays in `config.json`; what is found there moves to core the next time core answers, once.

use std::collections::HashMap;
use std::sync::Arc;

use relay_core::gear::{Gear, GearError, GearItem, GearResult, PortEnd};
use relay_core::routes::{RouteError, Routes};
use serde_json::{json, Map, Value};

use crate::settings::{addr, default_name, IDENTITY};
use crate::KEY;

const ROOM: &str = "Equipment room";
const DEFAULT_RACK: &str = "Rack 1";

/// What core holds for one device.
#[derive(Clone, Default)]
pub struct Held {
    pub item: GearItem,
    pub notes: HashMap<String, String>,
    /// `[{"id", "name"}]`; empty when core keeps no routes here.
    pub presets: Vec<Value>,
}

/// The last answer core gave, so the devices keep their names while the database is down.
#[derive(Default)]
pub struct Book {
    /// By device id.
    pub devices: HashMap<String, Held>,
    /// As the page draws them: each end is `[device id, connector id]`.
    pub cables: Vec<Value>,
    /// Core keeps the presets (it has routes as well as gear).
    pub presets_here: bool,
}

pub fn gear_key(device: &str) -> String {
    format!("{KEY}:{device}")
}

pub fn preset_scope(device: &str) -> String {
    format!("{KEY}:{device}")
}

pub fn output_key(device: &str, n: i64) -> String {
    format!("{device}:vout{n}")
}

pub fn input_key(device: &str, n: i64) -> String {
    format!("{device}:vin{n}")
}

/// The channel of one Videohub port, made when nothing has reported it yet. `None` when core would not make it.
pub async fn port_channel(routes: &dyn Routes, device: &str, output: bool, n: i64) -> Result<Option<String>, RouteError> {
    let (key, direction, word) = if output { (output_key(device, n), "destination", "Output") } else { (input_key(device, n), "source", "Input") };
    routes.ensure(KEY, &key, "video", direction, &format!("{word} {}", n + 1)).await
}

fn field<'a>(d: &'a Value, key: &str) -> &'a str {
    d[key].as_str().unwrap_or("")
}

/// The name Relay gave it, not one a person typed: it must not replace the name gear holds.
fn is_default_name(name: &str, kind: &str) -> bool {
    let rest = name.strip_prefix(default_name(kind));
    rest.is_some_and(|r| r.is_empty() || r.strip_prefix(' ').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
}

/// The network keys of the device's address, as core knows a box.
fn net_key(dev: &Value) -> Option<String> {
    let a = addr(field(dev, "host"));
    if let Some(ip) = a["ip"].as_str() {
        return Some(format!("ip:{ip}"));
    }
    let host = a["host"].as_str()?.to_lowercase();
    let host = host.trim_end_matches('.');
    Some(format!("host:{}", host.strip_suffix(".local").unwrap_or(host)))
}

/// The device's gear, made if it is new, with what `dev` says written in. A part `dev` does not have is kept.
pub async fn write(gear: &dyn Gear, dev: &Value, position: Option<i64>) -> GearResult<GearItem> {
    let (key, kind) = (gear_key(field(dev, "id")), field(dev, "kind"));
    let fresh = gear.find(&key).await?.is_none();
    let mut keys = vec![key.clone()];
    if let Some(net) = net_key(dev) {
        // An address another Blackmagic device holds (one box, two services) stays apart.
        let taken = gear.find(&net).await?.is_some_and(|held| held.keys.iter().any(|k| k.starts_with("blackmagic:") && *k != key));
        if !taken {
            keys.push(net);
        }
    }
    let name = field(dev, "name");
    let item = gear.adopt(&keys, name, kind).await?;
    if fresh && position.is_none() && item.place != "rack" && item.position == 0 {
        gear.set_position(item.id, None).await?; // a new device goes at the end of the list
    }
    if !name.is_empty() && (!item.named || !relay_core::text::same_name(&item.name, name)) {
        gear.rename(item.id, name).await?;
    }
    let drawing = dev["drawing"].as_str().unwrap_or(&item.drawing);
    gear.details(item.id, kind, field(dev, "model"), drawing).await?;
    if let Some(place) = dev["place"].as_str().filter(|p| *p != item.place) {
        gear.set_place(item.id, place, DEFAULT_RACK, ROOM).await?;
    }
    if let Some(p) = position {
        gear.set_position(item.id, Some(p)).await?;
    }
    gear.find(&key).await?.ok_or(GearError::Unavailable)
}

/// `config.json` identity for a device core already has: only what a person chose there since, never an empty or default value.
fn chosen(dev: &Value, given: &Map<String, Value>, held: &GearItem) -> Option<Value> {
    let kind = field(dev, "kind");
    let mut over = json!({"id": dev["id"], "kind": kind, "host": dev["host"]});
    let mut changed = false;
    for k in IDENTITY {
        let value = given.get(k).and_then(Value::as_str).map_or("", |_| field(dev, k));
        if value.is_empty() || (k == "name" && held.named && is_default_name(value, kind)) {
            continue;
        }
        over[k] = json!(value);
        changed = true;
    }
    changed.then_some(over)
}

fn down(e: &RouteError) -> bool {
    *e == RouteError::Unavailable
}

/// A Videohub's presets in `config.json` become core presets. A name already taken there is dropped.
async fn move_presets(routes: &dyn Routes, dev: &Value) -> Result<(), RouteError> {
    let id = field(dev, "id");
    for preset in dev["presets"].as_array().into_iter().flatten() {
        let mut cells = Vec::new();
        for (output, input) in preset["routes"].as_object().into_iter().flatten() {
            let (Ok(output), Some(input)) = (output.parse::<i64>(), input.as_i64()) else { continue };
            if let (Some(d), Some(s)) = (port_channel(routes, id, true, output).await?, port_channel(routes, id, false, input).await?) {
                cells.push((d, Some(s)));
            }
        }
        match routes.import_salvo(field(preset, "name"), &preset_scope(id), cells).await {
            Err(e) if down(&e) => return Err(e),
            Err(e) => tracing::warn!("Blackmagic: a saved preset was not kept: {e:?}"),
            Ok(_) => {}
        }
    }
    Ok(())
}

/// Move what `config.json` still holds into core. The new `config.json` block when there was anything to move.
/// `raw` is the stored block and `clean` the same block cleaned.
pub async fn migrate(gear: &dyn Gear, routes: Option<&Arc<dyn Routes>>, raw: &Value, clean: &Value) -> GearResult<Option<Value>> {
    let given: HashMap<&str, &Map<String, Value>> = raw["devices"].as_array().into_iter().flatten().filter_map(|d| Some((d["id"].as_str()?, d.as_object()?))).collect();
    let mut moved = false;
    let mut kept = Vec::new();
    let mut ids = HashMap::new();
    for dev in clean["devices"].as_array().into_iter().flatten() {
        let id = field(dev, "id");
        let given = given.get(id).copied();
        let notes = dev["notes"].as_object().filter(|n| !n.is_empty());
        let legacy = notes.is_some() || given.is_some_and(|g| IDENTITY.iter().any(|k| g.contains_key(*k)));
        let item = match gear.find(&gear_key(id)).await? {
            None => write(gear, dev, None).await?,
            Some(held) => match given.filter(|_| legacy).and_then(|g| chosen(dev, g, &held)) {
                Some(over) => write(gear, &over, None).await?,
                None => held,
            },
        };
        if let Some(notes) = notes {
            let have = gear.notes(item.id).await?;
            for (port, note) in notes {
                if !have.contains_key(port) {
                    gear.set_note(&PortEnd { gear: item.id, key: port.clone() }, note.as_str().unwrap_or("")).await?;
                }
            }
        }
        ids.insert(id.to_owned(), item.id);
        let mut stored = dev.clone();
        if let Some(o) = stored.as_object_mut() {
            for k in IDENTITY {
                o.remove(k);
            }
            o.remove("notes");
        }
        moved |= legacy;
        if let Some(routes) = routes {
            if dev["presets"].as_array().is_some_and(|p| !p.is_empty()) {
                move_presets(routes.as_ref(), dev).await.map_err(|_| GearError::Unavailable)?;
                moved = true;
            }
            if let Some(o) = stored.as_object_mut() {
                o.remove("presets");
            }
        }
        kept.push(stored);
    }
    for cable in clean["cables"].as_array().into_iter().flatten() {
        moved = true;
        let end = |k: &str| Some(PortEnd { gear: *ids.get(cable[k][0].as_str()?)?, key: cable[k][1].as_str()?.to_owned() });
        let (Some(a), Some(b)) = (end("a"), end("b")) else { continue };
        match gear.cable_add(&a, &b).await {
            Err(GearError::Unavailable) => return Err(GearError::Unavailable),
            Err(GearError::Refused { key, .. }) if key != "exists" => tracing::warn!("Blackmagic: a saved cable was not kept: {key}"),
            _ => {}
        }
    }
    Ok(moved.then(|| json!({"devices": kept})))
}

/// What core holds for the devices in `clean`.
pub async fn read(gear: &dyn Gear, routes: Option<&Arc<dyn Routes>>, clean: &Value) -> GearResult<Book> {
    let mut book = Book { presets_here: routes.is_some(), ..Book::default() };
    let mut by_gear = HashMap::new();
    for dev in clean["devices"].as_array().into_iter().flatten() {
        let id = field(dev, "id");
        let Some(item) = gear.find(&gear_key(id)).await? else { continue };
        by_gear.insert(item.id, id.to_owned());
        let mut held = Held { notes: gear.notes(item.id).await?, item, presets: Vec::new() };
        if let Some(routes) = routes.filter(|_| field(dev, "kind") == "videohub") {
            let salvos = routes.salvos(&preset_scope(id)).await.map_err(|_| GearError::Unavailable)?;
            held.presets = salvos.iter().map(|s| json!({"id": s["id"].to_string(), "name": s["name"], "outputs": s["routes"].as_array().map_or(0, Vec::len)})).collect();
        }
        book.devices.insert(id.to_owned(), held);
    }
    for c in gear.cables().await? {
        if let (Some(a), Some(b)) = (by_gear.get(&c.a.gear), by_gear.get(&c.b.gear)) {
            book.cables.push(json!({"id": c.id, "ref": c.reference, "a": [a, c.a.key], "b": [b, c.b.key], "by": c.by, "reported": c.reported, "note": c.note}));
        }
    }
    Ok(book)
}

//! The admin routes (`routes.py`). Mounted by the registry, so each answers 404 while the module is off.
//!
//! Reading needs `audio_mixers.view`; anything that moves a desk (mute, fader, name, colour, scene, the name push) needs `audio_mixers.control`, and the server
//! refuses it (403) otherwise; setting desks up and saving the watchdog's baseline needs `audio_mixers.manage`. Refusals are fixed sentences, never an
//! exception's text.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, Query, Request, State};
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use relay_core::gate::{building_of_item, gate, gate_in, Buildings};
use relay_core::gear::{GearCap, GEAR};
use relay_core::Host;
use serde_json::{json, Value};

use crate::bench;
use crate::channel::{Change, PAN_MAX};
use crate::channel_read::{self, Readings, BUSY, NO_ANSWER};
use crate::models::{model, parse_strip, COLOURS, FAMILIES, MODELS, TESTED};
use crate::pairing::{self, Pending};
use crate::panel_routes;
use crate::service::{Desk, Service};
use crate::settings::{self, clean_settings, new_id, strip, MAX_DESKS};
use crate::showfile;
use crate::web::{bad, bytes, object};
use crate::KEY;

pub const WAIT: Duration = Duration::from_secs(10);
pub(crate) const ACTIONS: [&str; 11] = ["mute", "level", "name", "colour", "scene", "send", "assign", "preamp", "pan", "pre", "group"];

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub service: Arc<Service>,
    /// One bench check at a time: each opens another connection to a desk.
    pub bench: Arc<tokio::sync::Mutex<()>>,
    pub(crate) readings: Arc<Readings>,
    /// The touch panels asking to be paired with a desk.
    pub pending: Arc<Pending>,
    /// One panel's change at a time, so two cannot both act on the value they saw.
    pub(crate) mixing: Arc<tokio::sync::Mutex<()>>,
    /// One permit per paired panel following its desk.
    pub(crate) following: Arc<tokio::sync::Semaphore>,
}

fn models() -> Vec<Value> {
    MODELS
        .iter()
        .map(|m| {
            let family = FAMILIES.iter().find(|(id, _)| *id == m.family).map_or("", |(_, l)| *l);
            json!({"id": m.id, "label": m.label, "family": family, "port": m.port, "tested": TESTED.contains(&m.id), "names": m.name_len > 0, "note": m.note, "ahnet": m.id == "avantis", "midi_max": m.midi_channels()})
        })
        .collect()
}

pub(crate) async fn can_manage(c: &Ctx, parts: &axum::http::request::Parts) -> bool {
    c.host.caller(parts).await.is_some_and(|u| u.can("audio_mixers.manage"))
}

/// Core's gear id of each desk it has recorded (`mixer:<id>`), which the page needs to draw the desk's route editor.
pub(crate) async fn gear_ids(c: &Ctx) -> BTreeMap<String, i64> {
    let mut out = BTreeMap::new();
    let Some(gear) = c.host.using::<GearCap>(GEAR).map(|g| Arc::clone(&g.0)) else { return out };
    for d in c.service.desks() {
        if let Ok(Some(item)) = gear.find(&format!("mixer:{}", d.id())).await {
            out.insert(d.id().to_owned(), item.id);
        }
    }
    out
}

pub(crate) fn state(c: &Ctx, manage: bool, gears: &BTreeMap<String, i64>) -> Value {
    let s = c.service.settings();
    let mut out = c.service.snapshot(true);
    for desk in out["desks"].as_array_mut().into_iter().flatten() {
        if let Some(id) = desk["id"].as_str().and_then(|i| gears.get(i)).copied() {
            desk["gear_id"] = json!(id);
        }
    }
    if manage {
        out["panels"] = Value::Array(pairing::listing(&c.host, &s, &c.pending));
    }
    out["settings"] = if manage { settings::public(&s) } else { json!({"desks": s["desks"], "names": s["names"]}) };
    out["models"] = json!(models());
    out["colours"] = json!(COLOURS);
    out["max_desks"] = json!(MAX_DESKS);
    out
}

async fn admin_state(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let manage = can_manage(&c, &parts).await;
    Json(state(&c, manage, &gear_ids(&c).await)).into_response()
}

/// The state once it differs from version `since`, or after [`WAIT`] anyway (the page asks again at once).
async fn admin_wait(State(c): State<Ctx>, Query(q): Query<BTreeMap<String, String>>, req: Request) -> Response {
    let since: i64 = q.get("since").and_then(|s| s.trim().parse().ok()).unwrap_or(-1);
    let (parts, _) = req.into_parts();
    let mut rx = c.service.versions();
    let _ = tokio::time::timeout(WAIT, rx.wait_for(|v| i64::try_from(*v).ok() != Some(since))).await;
    let manage = can_manage(&c, &parts).await;
    let gears = gear_ids(&c).await;
    let body = c.service.shared_state(manage, || state(&c, manage, &gears));
    ([(CONTENT_TYPE, "application/json")], body).into_response()
}

async fn admin_settings(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let mut changes = serde_json::Map::new();
    if let Some(sent) = payload.get("desks") {
        let Some(sent) = sent.as_array().filter(|l| l.len() <= MAX_DESKS) else { return bad(&format!("Send a list of at most {MAX_DESKS} desks."), 400) };
        let saved: Vec<String> = c.service.settings()["desks"].as_array().into_iter().flatten().filter_map(|d| d["id"].as_str().map(str::to_owned)).collect();
        let mut desks = Vec::new();
        for d in sent {
            if !d.is_object() {
                return bad("Send each desk as an object.", 400);
            }
            let Some(m) = d["model"].as_str().and_then(model) else { return bad("Pick the desk's model.", 400) };
            let most = m.midi_channels();
            if most > 0 && !d["midi_channel"].is_null() && !d["midi_channel"].as_i64().is_some_and(|n| (1..=most).contains(&n)) {
                return bad(&format!("The {} takes MIDI channels 1 to {most}.", m.label), 400);
            }
            if let Some(h) = d["host"].as_str().filter(|h| !strip(h).is_empty()) {
                let _ = h;
                if clean_settings(&json!({"desks": [d]}))["desks"][0]["host"] == json!("") {
                    return bad("That is not an address: use the desk's IP address, like 192.168.1.70.", 400);
                }
            }
            let mut d = d.clone();
            if !d["id"].as_str().is_some_and(|i| saved.iter().any(|s| s == i)) {
                d["id"] = json!(new_id());
            }
            desks.push(d);
        }
        changes.insert("desks".into(), json!(desks));
    }
    for k in ["watchdog", "names"] {
        if payload.get(k).is_some_and(Value::is_object) {
            changes.insert(k.into(), payload[k].clone());
        }
    }
    if changes.is_empty() {
        return bad("Nothing to save.", 400);
    }
    let service = Arc::clone(&c.service);
    let new = match tokio::task::spawn_blocking(move || service.save(&Value::Object(changes))).await {
        Ok(Ok(n)) => n,
        _ => return bad("The settings could not be saved.", 400),
    };
    c.service.reload().await;
    // A difference that was already there is told when the watchdog is turned on.
    c.service.watch_soon();
    let desks: Vec<String> = new["desks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| {
            let label = d["model"].as_str().and_then(model).map_or("", |m| m.label);
            let host = d["host"].as_str().filter(|h| !h.is_empty()).unwrap_or("no address");
            format!("{} ({label}, {host})", d["name"].as_str().unwrap_or(""))
        })
        .collect();
    c.host.note(&parts, "audio_mixers.settings", "Changed the audio mixer setup", "", Some(json!({"desks": desks, "watchdog": new["watchdog"]["on"]}))).await;
    let manage = can_manage(&c, &parts).await;
    Json(state(&c, manage, &gear_ids(&c).await)).into_response()
}

/// How Python printed a value in the audit line.
fn shown(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_owned(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        other => other.to_string(),
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// The value an action takes: a send carries its mix, state and level beside the strip rather than inside `value`. `to` names a send's
/// destination by its key; without it the send goes to aux mix number `mix`.
pub(crate) fn value_of(action: &str, payload: &Value) -> Value {
    if action == "send" { json!({"mix": payload["mix"], "to": payload["to"], "on": payload["on"], "db": payload["db"]}) } else { payload["value"].clone() }
}

/// An input's pan (`value` in steps right of the middle), or `{to, on}`: a send taken before the fader, or a group assignment. These go over
/// AH-Net. "" or a fixed sentence, as [`crate::service::Service::control`] answers.
async fn set_strip(c: &Ctx, d: &Desk, action: &str, strip_key: Option<&str>, value: &Value) -> String {
    if !d.driver.connected() {
        return crate::drivers::NOT_CONNECTED.to_owned();
    }
    let input = strip_key.and_then(parse_strip).filter(|(kind, n)| *kind == "in" && (1..=d.mirror.model.count("in")).contains(n));
    let Some(n) = input.and_then(|(_, n)| u16::try_from(n).ok()) else { return "Only an input can be set that way.".to_owned() };
    let changes = if action == "pan" {
        let Some(steps) = value.as_i64().and_then(|v| i32::try_from(v).ok()).filter(|v| (-PAN_MAX..=PAN_MAX).contains(v)) else { return "Give a pan from -37 to 37.".to_owned() };
        vec![Change::Pan(steps)]
    } else {
        let Some(on) = value["on"].as_bool() else { return "Say whether to turn it on.".to_owned() };
        let kinds: &[&str] = if action == "pre" { &["mix", "smix"] } else { &["grp"] };
        let Some(to) = value["to"].as_str().filter(|t| parse_strip(t).is_some_and(|(k, _)| kinds.contains(&k))) else { return "No such strip on this desk.".to_owned() };
        let Some(buses) = channel_read::buses_of(d, to) else { return channel_read::NO_BUS.to_owned() };
        buses.into_iter().map(|bus| if action == "pre" { Change::Pre { bus, on } } else { Change::Group { bus, on } }).collect()
    };
    c.readings.write(d, n, &changes).await.err().unwrap_or_default().to_owned()
}

/// Move the desk, off the runtime: what Relay does itself is saved into the watchdog's baseline. What was done, for the audit log, or the
/// refusal.
pub(crate) async fn move_desk(c: &Ctx, d: &Desk, action: &str, strip_key: Option<&str>, value: &Value) -> Result<String, Response> {
    let said = if matches!(action, "pan" | "pre" | "group") {
        set_strip(c, d, action, strip_key, value).await
    } else {
        let (service, did, action, strip_key, value) = (Arc::clone(&c.service), d.id().to_owned(), action.to_owned(), strip_key.map(str::to_owned), value.clone());
        tokio::task::spawn_blocking(move || service.control(&did, &action, strip_key.as_deref(), &value)).await.map_err(|_| bad("That did not work.", 500))?
    };
    if !said.is_empty() {
        return Err(bad(&said, 409));
    }
    let name = strip_key.and_then(|s| d.mirror.strip(s)).map_or_default(|s| s.shown());
    let what = match action {
        "mute" => format!("{} {name}", if truthy(value) { "muted" } else { "unmuted" }),
        "level" => format!("set {name} to {} dB", shown(value)),
        "name" => format!("named {} {}", strip_key.unwrap_or("None"), shown(value)),
        "colour" => format!("coloured {name} {}", shown(value)),
        "send" => {
            let dest = if value["to"].is_string() { shown(&value["to"]) } else { format!("mix {}", shown(&value["mix"])) };
            format!("turned {name}'s send to {dest} {}", if truthy(&value["on"]) { "on" } else { "off" })
        }
        "preamp" => {
            let set = ["gain", "pad", "phantom"].iter().find(|k| !value[**k].is_null()).map_or_default(|k| format!("{} {}", if *k == "phantom" { "48V" } else { k }, value[*k]));
            format!("set the preamp on {} socket {}: {set}", shown(&value["socket"]), value["n"])
        }
        "assign" | "group" => format!("{} {name} {}", if truthy(&value["on"]) { "assigned" } else { "unassigned" }, shown(&value["to"])),
        "pan" => format!("panned {name} to {}", shown(value)),
        "pre" => format!("set {name}'s send to {} {} the fader", shown(&value["to"]), if truthy(&value["on"]) { "before" } else { "after" }),
        _ =>format!("recalled scene {}", shown(value)),
    };
    Ok(format!("{}: {what}", d.cfg.name))
}

async fn admin_control(State(c): State<Ctx>, Path(did): Path<String>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(action) = payload["action"].as_str().filter(|a| ACTIONS.contains(a)) else { return bad("That does nothing.", 400) };
    let Some(d) = c.service.desk(&did) else { return bad("No such desk.", 404) };
    let what = match move_desk(&c, &d, action, payload["strip"].as_str(), &value_of(action, &payload)).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    c.host.note(&parts, &format!("audio_mixers.{action}"), &what, "", None).await;
    Json(json!({"ok": true})).into_response()
}

async fn admin_baseline(State(c): State<Ctx>, Path(did): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let Some(d) = c.service.desk(&did) else { return bad("No such desk.", 404) };
    let svc = Arc::clone(&c.service);
    match tokio::task::spawn_blocking(move || svc.try_save_baseline(&did)).await {
        Ok(Ok(Some(_))) => {}
        Ok(Ok(None)) => return bad("Connect the desk before saving what it should look like.", 409),
        Ok(Err(_)) | Err(_) => return bad("The settings could not be saved.", 500),
    }
    c.host.note(&parts, "audio_mixers.baseline", &format!("Saved the watchdog baseline for {}", d.cfg.name), "", None).await;
    let manage = can_manage(&c, &parts).await;
    Json(state(&c, manage, &gear_ids(&c).await)).into_response()
}

async fn admin_people(State(c): State<Ctx>) -> Response {
    Json(json!({"people": c.host.people().await.unwrap_or_default()})).into_response()
}

async fn admin_names_preview(State(c): State<Ctx>) -> Response {
    Json(c.service.name_preview().await).into_response()
}

async fn admin_names_push(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(rows) = payload["rows"].as_array().filter(|r| !r.is_empty()) else { return bad("Tick the names to send.", 400) };
    if !truthy(&payload["confirm"]) {
        return bad("Confirm before sending names to the desk.", 400);
    }
    let got = c.service.push_names(&rows[..rows.len().min(256)]);
    let n = got["sent"].as_i64().unwrap_or(0);
    c.host.note(&parts, "audio_mixers.names", &format!("Sent {n} mic name{} from Planning Center to the desks", if n == 1 { "" } else { "s" }), "", None).await;
    Json(got).into_response()
}

/// One input's processing, levels and routing, read from the desk now. It only reads: nothing here can change the desk.
async fn admin_channel(State(c): State<Ctx>, Path((did, n)): Path<(String, String)>) -> Response {
    let Some(d) = c.service.desk(&did) else { return bad("No such desk.", 404) };
    let inputs = d.mirror.model.count("in");
    let Some(n) = n.parse::<u16>().ok().filter(|n| (1..=inputs).contains(&u32::from(*n))) else { return bad("The desk has no such channel.", 404) };
    match c.readings.read(&d, n).await {
        Ok(v) => Json(v).into_response(),
        Err(why) => bad(why, if why == NO_ANSWER || why == BUSY { 503 } else { 409 }),
    }
}

// -- "Test against my gear" (#936)----------------------------------------------------------------------------------------
async fn admin_bench(State(c): State<Ctx>, Path(did): Path<String>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(d) = c.service.desk(&did) else { return bad("No such desk.", 404) };
    let write = match payload["strip"].as_str().filter(|s| !s.is_empty()) {
        Some(key) => {
            let Some(strip) = d.mirror.strip(key) else { return bad("The desk has no such channel.", 400) };
            if payload["confirm"] != json!(true) {
                return bad("Confirm before the test mutes a channel.", 400);
            }
            Some((key.to_owned(), strip.muted))
        }
        None => None,
    };
    let Ok(running) = Arc::clone(&c.bench).try_lock_owned() else { return bad("A test is already running.", 409) };
    let what = write.as_ref().map_or_else(String::new, |(key, _)| format!(", muting {key}"));
    c.host.note(&parts, "audio_mixers.bench", &format!("Tested the desk {}{what}", d.cfg.name), "", None).await;
    let options = bench::Options { capture: payload["capture"] == json!(true), watch: payload["watch"].as_u64().unwrap_or(0).min(bench::MAX_WATCH), write };
    let (net, tuning) = (c.host.net().clone(), c.service.tuning());
    // A task of its own: a browser that goes away must not leave the test channel muted.
    let done = tokio::spawn(async move {
        let _running = running;
        bench::run(d.cfg.clone(), d.mirror.model, net, tuning, options).await
    });
    match done.await {
        Ok(report) => Json(report).into_response(),
        Err(_) => bad("The test could not be run.", 500),
    }
}

// -- I/O patch from an exported show file (#261) --------------------------------------------------------------------------
fn desk_entry(c: &Ctx, did: &str) -> Option<Value> {
    c.service.settings()["desks"].as_array()?.iter().find(|d| d["id"] == json!(did)).cloned()
}

async fn admin_patch(State(c): State<Ctx>, Path(did): Path<String>) -> Response {
    if desk_entry(&c, &did).is_none() {
        return bad("No such desk.", 404);
    }
    let patch = c.service.settings()["patches"].get(&did).cloned().unwrap_or(Value::Null);
    Json(json!({"patch": patch})).into_response()
}

async fn set_patches(c: &Ctx, did: &str, patch: Option<Value>) -> Result<Value, Response> {
    let (service, did) = (Arc::clone(&c.service), did.to_owned());
    let saved = tokio::task::spawn_blocking(move || {
        service.edit(|s| {
            let Some(all) = s["patches"].as_object_mut() else { return false };
            match patch {
                Some(p) => all.insert(did, p),
                None => all.remove(&did),
            };
            true
        })
    });
    match saved.await {
        Ok(Ok(s)) => Ok(s),
        _ => Err(bad("The settings could not be saved.", 400)),
    }
}

/// The body is the exported show (.tar.gz). A file Relay cannot read is refused with a sentence and nothing is saved: the desk's stored patch stays as it was.
async fn admin_patch_read(State(c): State<Ctx>, Path(did): Path<String>, Query(q): Query<BTreeMap<String, String>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let Some(desk) = desk_entry(&c, &did) else { return bad("No such desk.", 404) };
    let model_id = desk["model"].as_str().unwrap_or("").to_owned();
    if !showfile::MODELS.contains(&model_id.as_str()) {
        let more = if model_id.starts_with("qu") { " Qu shows are not supported yet." } else { "" };
        return bad(&format!("Reading a patch from a show file works for the Avantis and dLive only.{more}"), 400);
    }
    let data = match bytes(body, showfile::MAX_UPLOAD, bad("That file is too large to be a show.", 413)).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    let got = match tokio::task::spawn_blocking(move || showfile::read(&data)).await {
        Ok(Ok(g)) => g,
        Ok(Err(e)) => return bad(&e.to_string(), 400),
        Err(_) => return bad("That file could not be read.", 400),
    };
    let family = got["family"].as_str().unwrap_or("");
    if family != model_id {
        let label = model(&model_id).map_or("", |m| m.label);
        return bad(&format!("That is {} show, but this desk is a {label}. Nothing was changed.", if family == "avantis" { "an Avantis" } else { "a dLive" }), 400);
    }
    let mut patch = got.clone();
    patch["file"] = json!(strip(q.get("name").map_or("", String::as_str)).chars().take(120).collect::<String>());
    patch["read_at"] = json!(crate::models::wall());
    let saved = match set_patches(&c, &did, Some(patch)).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let count = |k: &str| got[k].as_array().map_or(0, Vec::len);
    c.host
        .note(&parts, "audio_mixers.patch", &format!("Read the I/O patch of {} from a show file", desk["name"].as_str().unwrap_or("")), "", Some(json!({"inputs": count("inputs"), "outputs": count("outputs"), "firmware": got["firmware"]})))
        .await;
    Json(json!({"patch": saved["patches"][&did]})).into_response()
}

async fn admin_patch_clear(State(c): State<Ctx>, Path(did): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let Some(desk) = desk_entry(&c, &did) else { return bad("No such desk.", 404) };
    if let Err(r) = set_patches(&c, &did, None).await {
        return r;
    }
    c.host.note(&parts, "audio_mixers.patch", &format!("Cleared the I/O patch of {}", desk["name"].as_str().unwrap_or("")), "", None).await;
    Json(json!({"patch": null})).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "audio_mixers.view", r);
    let control = |r| gate(&h, "audio_mixers.control", r);
    let manage = |r| gate(&h, "audio_mixers.manage", r);
    // For one desk, a role in its building is enough (#1024).
    let settings = h.clone();
    let of_desk: Buildings = Arc::new(move |asked| building_of_item(settings.settings(KEY).as_ref(), "desks", asked.path.get("did")?).map(|b| vec![b]));
    let desk_control = |r| gate_in(&h, "audio_mixers.control", Arc::clone(&of_desk), r);
    let desk_manage = |r| gate_in(&h, "audio_mixers.manage", Arc::clone(&of_desk), r);
    let base = format!("/api/admin/{KEY}");
    Router::new()
        .route(&base, view(get(admin_state)))
        .route(&format!("{base}/wait"), view(get(admin_wait)))
        .route(&format!("{base}/settings"), manage(put(admin_settings)))
        .route(&format!("{base}/people"), manage(get(admin_people)))
        .route(&format!("{base}/names"), control(get(admin_names_preview)).merge(control(post(admin_names_push))))
        .route(&format!("{base}/{{did}}/control"), desk_control(post(admin_control)))
        .route(&format!("{base}/{{did}}/channel/{{n}}"), view(get(admin_channel)))
        .route(&format!("{base}/{{did}}/baseline"), desk_manage(post(admin_baseline)))
        .route(&format!("{base}/{{did}}/bench"), desk_manage(post(admin_bench)))
        .route(&format!("{base}/{{did}}/patch"), view(get(admin_patch)).merge(desk_manage(post(admin_patch_read))).merge(desk_manage(delete(admin_patch_clear))))
        .route(
            &format!("{base}/{{did}}/panels/{{panel}}"),
            desk_manage(post(panel_routes::pair)).merge(desk_manage(put(panel_routes::change))).merge(desk_manage(delete(panel_routes::unpair))),
        )
        .merge(panel_routes::router())
        .with_state(c)
}

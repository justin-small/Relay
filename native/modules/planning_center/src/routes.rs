//! Planning Center's routes (`routes.py`): the admin page's connection and LIVE view, the rundown, the signage sync, the Service feed and the
//! panels' Next / Previous / Take control / Release presses. Mounted by the registry, so every one answers 404 while the module is off.

// axum's `Response` is the error half of every helper (the answer to send instead): the shape of the Python it ports.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path, RawQuery, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use bytes::Bytes;
use http_body_util::BodyExt;
use relay_core::caps::{ChannelsCap, DirectoryCap, CHANNELS, DIRECTORY};
use relay_core::fanout::{self, Framed, Sent};
use relay_core::gate::gate;
use relay_core::screens::{BuildingsCap, BUILDINGS};
use relay_core::Host;
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::control::{self, Control};
use crate::feed::ServiceFeed;
use crate::follower::{now, Follower};
use crate::plan::{self, s};
use crate::rundown::{self, Cx};
use crate::settings::signage_fields;
use crate::signagesync::PlanSync;
use crate::KEY;

pub const RUNDOWN_TICK_S: f64 = 1.0;
pub const RUNDOWN_RESEND_S: f64 = 5.0;
pub use crate::feed::HEARTBEAT;

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub follower: Arc<Follower>,
    pub feed: Arc<ServiceFeed>,
    pub control: Arc<Control>,
    pub sync: Arc<PlanSync>,
    pub make_client: crate::signagesync::MakeClient,
    pub sheets: Arc<crate::chart::Sheets>,
    pub report: Arc<crate::report::Report>,
}

fn error(status: u16, text: &str) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST), Json(json!({"error": text}))).into_response()
}

fn detail(status: u16, text: &str) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST), Json(json!({"detail": text}))).into_response()
}

async fn read(body: Body, limit: usize) -> Result<Vec<u8>, Response> {
    let mut out = Vec::new();
    let mut body = body;
    while let Some(frame) = body.frame().await {
        let Ok(frame) = frame else { return Err(detail(400, "Bad request")) };
        if let Some(d) = frame.data_ref() {
            out.extend_from_slice(d);
            if out.len() > limit {
                return Err(detail(413, "request too large"));
            }
        }
    }
    Ok(out)
}

async fn object(body: Body) -> Result<Value, Response> {
    match serde_json::from_slice::<Value>(&read(body, 1 << 20).await?) {
        Ok(v @ Value::Object(_)) => Ok(v),
        _ => Err(detail(422, "That request is not valid.")),
    }
}

/// An audit entry as Python's gate wrote for a module route that noted nothing itself.
async fn audit(c: &Ctx, parts: &axum::http::request::Parts) {
    let (method, path) = (parts.method.as_str(), parts.uri.path());
    c.host.note(parts, "api.change", &format!("{method} {path}"), "", Some(json!({"method": method, "path": path}))).await;
}

/// What the browser may see of the settings (`Module.public`): never the ID or the secret.
pub fn public(settings: &Value) -> Value {
    json!({
        "connected": !s(settings, "app_id").is_empty() && !s(settings, "secret").is_empty(),
        "service_types": settings["service_types"],
        "building_types": settings["building_types"],
        "show_notes": settings["show_notes"] == Value::Bool(true),
        "rundown_screen": settings["rundown"]["screen"] == Value::Bool(true),
    })
}

fn body_of(c: &Ctx) -> Value {
    json!({"planning_center": public(&c.follower.settings())})
}

/// Change the settings as they are saved now (cleaned), as one step. `with` must not read settings: see `Host::update_settings`.
fn change<T>(c: &Ctx, with: impl FnOnce(&mut Value) -> Result<T, Response>) -> Result<T, Response> {
    c.host
        .update_settings(KEY, |raw| {
            let mut saved = crate::settings::clean_stored(raw);
            let out = with(&mut saved)?;
            *raw = saved;
            Ok(out)
        })
        .unwrap_or_else(|_| Err(error(503, "The settings could not be saved right now. Try again in a moment.")))
}

/// Bring the directory and the channels up to date before a handler reads them (`with_cx` is plain code, so it cannot wait).
pub async fn refresh_caps(host: &Host) {
    if let Some(d) = host.using::<DirectoryCap>(DIRECTORY) {
        d.0.refresh().await;
    }
    if let Some(c) = host.using::<ChannelsCap>(CHANNELS) {
        c.0.refresh().await;
    }
}

/// A team or position was renamed or deleted in Planning Center: update the names saved in the mic mappings and channel assignments
/// (`_directory_changed`).
pub async fn directory_changed(c: &Ctx, provider: &str) {
    if provider != relay_core::caps::PCO {
        return;
    }
    refresh_caps(&c.host).await;
    // Looked at first, so nothing is written when nothing was renamed.
    let mut rs = c.follower.settings()["rundown"].clone();
    if with_cx(&c.host, |cx| rundown::refresh_saved(&mut rs, cx)) {
        let renamed = change(c, |saved| {
            with_cx(&c.host, |cx| rundown::refresh_saved(&mut saved["rundown"], cx));
            Ok(())
        });
        if renamed.is_err() {
            tracing::warn!("Planning Center: could not save the renamed positions");
        }
    }
}

fn with_cx<R>(host: &Host, run: impl FnOnce(&Cx) -> R) -> R {
    let dir = host.using::<DirectoryCap>(DIRECTORY);
    let chans = host.using::<ChannelsCap>(CHANNELS);
    run(&Cx { directory: dir.as_ref().map(|d| d.0.as_ref()), channels: chans.as_ref().map(|d| d.0.as_ref()) })
}

// -------------------------------------------------------------------------------------------------------------- connection
async fn save_token(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let held = c.follower.settings();
    let candidate = with_typed(&held, &payload);
    let (app_id, secret) = (s(&candidate, "app_id"), s(&candidate, "secret"));
    if app_id.is_empty() || secret.is_empty() {
        return error(400, "Enter both the application ID and the secret.");
    }
    // A new token is tried before it replaces one that works: the old secret cannot be shown again.
    let types = if (&app_id, &secret) == (&s(&held, "app_id"), &s(&held, "secret")) {
        Value::Null
    } else {
        match list_types(&c, &candidate).await {
            Ok(types) => types,
            Err(r) => return r,
        }
    };
    let done = change(&c, |saved| {
        let changed = (&app_id, &secret) != (&s(saved, "app_id"), &s(saved, "secret"));
        saved["app_id"] = json!(app_id);
        saved["secret"] = json!(secret);
        // A new token for the same organisation keeps the choices.
        if changed && !same_organisation(saved, &types) {
            saved["service_types"] = json!([]);
            saved["building_types"] = json!({});
            saved["plan_overrides"] = json!({});
            saved["note_categories"] = json!([]);
        }
        Ok(changed)
    });
    let changed = match done {
        Ok(changed) => changed,
        Err(r) => return r,
    };
    tracing::info!("Planning Center token {}", if changed { "saved" } else { "unchanged" });
    audit(&c, &parts).await;
    c.follower.poke().await;
    Json(body_of(&c)).into_response()
}

/// The saved settings with what is typed in the token fields over them.
fn with_typed(saved: &Value, typed: &Value) -> Value {
    let mut out = saved.clone();
    for key in ["app_id", "secret"] {
        let t = s(typed, key);
        if !t.trim().is_empty() {
            out[key] = json!(t.trim());
        }
    }
    out
}

/// The service types the token in `settings` sees, or the answer to send when it does not work.
async fn list_types(c: &Ctx, settings: &Value) -> Result<Value, Response> {
    let Some(client) = (c.sync_client())(settings) else { return Err(error(400, "Enter both the application ID and the secret.")) };
    client.call(crate::client::Op::ServiceTypes).await.map_err(|e| {
        tracing::warn!("Planning Center test: {}", e.detail());
        error(e.route_status(), e.operator_message())
    })
}

/// Planning Center's ids are unique across organisations, so a token that sees a followed service type is the same one's.
fn same_organisation(saved: &Value, types: &Value) -> bool {
    let buildings = saved["building_types"].as_object().into_iter().flat_map(|b| b.values());
    let followed: Vec<&Value> = std::iter::once(&saved["service_types"]).chain(buildings).filter_map(Value::as_array).flatten().collect();
    types.as_array().into_iter().flatten().any(|t| followed.contains(&&t["id"]))
}

/// Tries the typed token, or the saved one, and saves nothing.
async fn test(State(c): State<Ctx>, body: Body) -> Response {
    let typed = read(body, 4096).await.ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or_default();
    let candidate = with_typed(&c.follower.settings(), &typed);
    if s(&candidate, "app_id").is_empty() || s(&candidate, "secret").is_empty() {
        return error(400, "Save an application ID and secret first.");
    }
    match list_types(&c, &candidate).await {
        Ok(types) => {
            let mut out = body_of(&c);
            out["service_types"] = types;
            Json(out).into_response()
        }
        Err(r) => r,
    }
}

/// The service types again, for a page that is open: it asks by itself every minute, so it is not a change in the audit log.
async fn refresh_types(state: State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    relay_core::access::Noted::only_read(&parts);
    test(state, body).await
}

/// The module's own connection test, with the saved token.
pub async fn connection_test(c: &Ctx) -> Value {
    let Some(client) = (c.sync_client())(&c.follower.settings()) else { return json!({"ok": false, "detail": "Save an application ID and secret first."}) };
    match client.call(crate::client::Op::ServiceTypes).await {
        Ok(types) => {
            let n = types.as_array().map_or(0, Vec::len);
            json!({"ok": true, "detail": format!("Connected. The account has {n} service type{}.", if n == 1 { "" } else { "s" })})
        }
        Err(e) => {
            tracing::warn!("Planning Center test: {}", e.detail());
            json!({"ok": false, "detail": e.operator_message()})
        }
    }
}

async fn service_types(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    // With `building`, the service types that building follows as its own; without, the whole church's.
    let building = s(&payload, "building");
    if !building.is_empty() {
        let known = match c.host.using::<BuildingsCap>(BUILDINGS) {
            Some(cap) => cap.0.get(&building).await.ok().flatten().is_some(),
            None => false,
        };
        if !known {
            return error(400, "That building does not exist.");
        }
    }
    let done = change(&c, |saved| {
        if s(saved, "app_id").is_empty() || s(saved, "secret").is_empty() {
            return Err(error(400, "Connect to Planning Center first."));
        }
        let Some(ids) = payload["ids"].as_array() else { return Err(error(400, "ids must be a list.")) };
        let list = Value::Array(ids.clone());
        if building.is_empty() {
            saved["service_types"] = list;
        } else {
            saved["building_types"][building.as_str()] = list;
        }
        // Cleaned on the way back in: only numeric ids, once each.
        *saved = crate::settings::clean_stored(saved);
        Ok(())
    });
    if let Err(r) = done {
        return r;
    }
    audit(&c, &parts).await;
    c.follower.poke().await;
    Json(body_of(&c)).into_response()
}

async fn notes(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(show) = payload["show"].as_bool() else { return error(400, "show must be true or false.") };
    let done = change(&c, |saved| {
        saved["show_notes"] = json!(show);
        Ok(())
    });
    if let Err(r) = done {
        return r;
    }
    tracing::info!("Planning Center item notes on panels: {}", if show { "shown" } else { "hidden" });
    audit(&c, &parts).await;
    c.feed.refresh();
    Json(body_of(&c)).into_response()
}

/// Which plan note categories the rundown and crew pages show (#815).
async fn note_categories(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(ids) = payload["ids"].as_array() else { return error(400, "ids must be a list.") };
    let done = change(&c, |saved| {
        saved["note_categories"] = Value::Array(ids.clone());
        *saved = crate::settings::clean_stored(saved);
        Ok(())
    });
    if let Err(r) = done {
        return r;
    }
    audit(&c, &parts).await;
    c.follower.poke().await;
    Json(json!({"chosen": c.follower.settings()["note_categories"]})).into_response()
}

/// Every followed service type's note categories, for the choice on the admin page.
fn categories_view(c: &Ctx) -> Value {
    Value::Array(
        c.follower
            .tracks()
            .iter()
            .flat_map(|t| t.note_categories.iter().map(|n| json!({"id": n["id"], "name": n["name"], "service_type": c.follower.label(&t.st)})))
            .collect(),
    )
}

async fn disconnect(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let done = change(&c, |saved| {
        *saved = crate::settings::clean_stored(&json!({}));
        Ok(())
    });
    if let Err(r) = done {
        return r;
    }
    tracing::info!("Planning Center disconnected");
    audit(&c, &parts).await;
    c.follower.poke().await;
    Json(body_of(&c)).into_response()
}

// ------------------------------------------------------------------------------------------------------------------- LIVE
async fn live(State(c): State<Ctx>) -> Response {
    let mut snap = c.follower.snapshot(None);
    snap["actions"] = json!(c.control.recent());
    Json(snap).into_response()
}

async fn pick_plan(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let st = s(&payload, "service_type");
    let plan_id = s(&payload, "plan").trim().to_owned();
    // Read before the change below, which may not read settings.
    let day = c.follower.track(&st).and_then(|t| t.day).unwrap_or_else(|| c.follower.zone().day_of(now()));
    let done = change(&c, |saved| {
        if !crate::settings::followed(saved).contains(&st) {
            return Err(error(400, "Relay is not following that service type."));
        }
        if !plan_id.is_empty() && !plan_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(error(400, "plan must be a Planning Center plan id."));
        }
        if let Some(o) = saved["plan_overrides"].as_object_mut() {
            o.remove(&st);
        }
        if !plan_id.is_empty() {
            saved["plan_overrides"][st.as_str()] = json!({"plan": plan_id, "day": plan::iso_day(day)});
        }
        Ok(())
    });
    if let Err(r) = done {
        return r;
    }
    tracing::info!("Planning Center, service type {st}: operator {}", if plan_id.is_empty() { "cleared the plan pick".to_owned() } else { format!("picked plan {plan_id} for today") });
    audit(&c, &parts).await;
    c.follower.poke().await;
    Json(c.follower.snapshot(None)).into_response()
}

async fn live_action(State(c): State<Ctx>, Path(action): Path<String>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    if !control::ACTIONS.contains(&action.as_str()) {
        return detail(404, "unknown action");
    }
    let st = s(&payload, "type");
    match c.control.press_admin(&st, &action, "Admin page").await {
        Ok(_) => {
            audit(&c, &parts).await;
            Json(json!({"ok": true, "rundown": rundown_now(&c, &st, "")})).into_response()
        }
        Err(r) => (StatusCode::from_u16(r.status()).unwrap_or(StatusCode::BAD_GATEWAY), Json(json!({"ok": false, "error": r.0, "message": control::admin_words(r.0)}))).into_response(),
    }
}

// ----------------------------------------------------------------------------------------------------------------- rundown
fn rundown_track(c: &Ctx, st: &str, building: &str) -> Option<crate::follower::Track> {
    if !st.is_empty() {
        return c.follower.track(st);
    }
    let types = crate::settings::types_in(&c.follower.settings(), building);
    let with_plan: Vec<_> = c.follower.tracks().into_iter().filter(|t| t.plan.is_some() && types.contains(&t.st)).collect();
    let at = now();
    let running = with_plan.iter().position(|t| plan::running(t.live.as_ref(), at));
    with_plan.into_iter().nth(running.unwrap_or(0))
}

/// The rundown as it stands; a changed mic draw is saved, so it holds across restarts.
pub fn rundown_now(c: &Ctx, st: &str, want: &str) -> Value {
    rundown_in(c, st, want, "")
}

/// [`rundown_now`] for one building: with no service type named, the one of its plans that is running.
fn rundown_in(c: &Ctx, st: &str, want: &str, building: &str) -> Value {
    let at = now();
    let Some(tr) = rundown_track(c, st, building) else {
        return json!({"type": "rundown", "service_type": if st.is_empty() { Value::Null } else { json!(st) }, "now": at, "plan": null, "items": [], "times": [],
                      "time": null, "header": null, "people": [], "mics": [], "notes": null, "plan_notes": [], "live": false, "controller": null, "heard": c.follower.flagged(at)});
    };
    let (settings, zone) = (c.follower.settings(), c.follower.zone());
    let (mut msg, draws) = rundown::build(&tr, &settings, at, &zone, want, &mut rundown::rng());
    if draws != settings["rundown"]["draws"] {
        // Drawn again from what is saved now, so only the draws are written and the answer matches them.
        let _ = change(c, |saved| {
            let (again, draws) = rundown::build(&tr, saved, at, &zone, want, &mut rundown::rng());
            msg = again;
            saved["rundown"]["draws"] = draws;
            Ok(())
        });
    }
    msg["heard"] = c.follower.flagged(at);
    msg
}

fn link_flag(cx: &Cx, reference: &str) -> Value {
    match cx.channels {
        None => json!({"name_only": reference.is_empty(), "channel_missing": false}),
        Some(ch) => {
            let got = ch.by_ref(reference);
            json!({"name_only": got.is_none(), "channel_missing": got.as_ref().is_some_and(|g| g.missing)})
        }
    }
}

/// The settings for the admin page. Each mic mapping and channel assignment says whether Planning Center no longer lists its position
/// ("missing") or it was never matched to one ("unmatched"), so neither is silently ignored (#525).
fn settings_view(c: &Ctx) -> Value {
    with_cx(&c.host, |cx| {
        let rs = c.follower.settings()["rundown"].clone();
        let flagged = |e: &Value| {
            let got = rundown::describe(cx, &s(e, "position_ref"), &s(e, "position"));
            let mut o = e.clone();
            o["missing"] = json!(got.missing);
            o["unmatched"] = json!(got.unmatched);
            o
        };
        let mut out = rs.clone();
        if let Some(o) = out.as_object_mut() {
            o.remove("draws");
        }
        out["mics"] = Value::Array(
            rs["mics"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| {
                    let mut v = flagged(m);
                    let flags: serde_json::Map<String, Value> = m["mics"].as_array().into_iter().flatten().map(|x| (plan::text(x), link_flag(cx, &s(&m["mic_refs"], &plan::text(x))))).collect();
                    v["mic_flags"] = Value::Object(flags);
                    v
                })
                .collect(),
        );
        out["channels"] = Value::Array(
            rs["channels"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|ch| {
                    let mut v = ch.clone();
                    v["positions"] = Value::Array(ch["positions"].as_array().into_iter().flatten().map(flagged).collect());
                    let flag = link_flag(cx, &s(ch, "channel_ref"));
                    v["name_only"] = flag["name_only"].clone();
                    v["channel_missing"] = flag["channel_missing"].clone();
                    v["also"] = Value::Array(
                        ch["also_refs"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|r| {
                                let got = cx.channels.and_then(|x| x.by_ref(&plan::text(r)));
                                json!({"ref": r, "name": got.as_ref().map_or_default(|g| g.shown.clone()), "missing": got.as_ref().is_none_or(|g| g.missing)})
                            })
                            .collect(),
                    );
                    v
                })
                .collect(),
        );
        let got = rundown::describe(cx, &s(&rs, "leader_position_ref"), &s(&rs, "leader_position"));
        out["leader_missing"] = json!(got.missing);
        out["leader_unmatched"] = json!(got.unmatched);
        out
    })
}

fn four_digits(t: &str) -> String {
    if t.len() == 4 && t.bytes().all(|b| b.is_ascii_digit()) { t.to_owned() } else { String::new() }
}

async fn rundown_get(State(c): State<Ctx>, RawQuery(raw): RawQuery) -> Response {
    refresh_caps(&c.host).await;
    let q: BTreeMap<String, String> = url::form_urlencoded::parse(raw.unwrap_or_default().as_bytes()).into_owned().collect();
    let followed = c.follower.followed();
    let st = q.get("type").filter(|t| followed.contains(t)).cloned().unwrap_or_default();
    let want = four_digits(q.get("time").map_or("", String::as_str));
    let tracks = c.follower.tracks();
    let (catalog, source) = with_cx(&c.host, |cx| {
        let out: Vec<Value> = cx.channels.map_or_else(Vec::new, |ch| {
            ch.audio().into_iter().filter(|x| !x.missing && x.direction == "source").map(|x| json!({"id": x.reference, "ref": x.reference, "number": x.number.unwrap_or_default(), "name": x.shown})).collect()
        });
        let src = if out.is_empty() { "" } else { "Relay channels" };
        (out, src)
    });
    let all_positions: Vec<Value> = with_cx(&c.host, |cx| cx.directory.map_or_else(Vec::new, |d| d.positions().into_iter().filter(|p| !p.missing).map(|p| json!({"ref": p.reference, "name": p.name, "team": p.team})).collect()));
    Json(json!({
        "rundown": rundown_now(&c, &st, &want), "settings": settings_view(&c), "positions": rundown::positions(&tracks), "all_positions": all_positions,
        "type_positions": rundown::type_positions(&tracks), "catalog": catalog, "catalog_source": source,
        "service_types": followed.iter().map(|id| json!({"id": id, "name": c.follower.label(id)})).collect::<Vec<_>>(),
        "actions": c.control.recent(), "cues": relay_core::caps::Cues::all(&c.host),
        "note_categories": categories_view(&c), "chosen_note_categories": c.follower.settings()["note_categories"],
    }))
    .into_response()
}

async fn rundown_settings(State(c): State<Ctx>, req: Request) -> Response {
    refresh_caps(&c.host).await;
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let done = change(&c, |saved| {
        let mut rs = saved["rundown"].clone();
        for k in ["leader_note", "leader_position", "sermon_note", "cue"] {
            if let Some(v) = payload.get(k) {
                let Some(t) = v.as_str() else { return Err(error(400, &format!("{k} must be text."))) };
                rs[k] = json!(t);
            }
        }
        if let Some(v) = payload.get("screen") {
            let Some(b) = v.as_bool() else { return Err(error(400, "screen must be true or false.")) };
            rs["screen"] = json!(b);
        }
        if let Some(v) = payload.get("leader_position_ref") {
            // Picked from the list (#521): "" picks none. A ref is kept only when the directory lists it.
            let r = v.as_str().unwrap_or("");
            let listed = with_cx(&c.host, |cx| cx.directory.is_some_and(|d| d.knows(r)));
            let kind_ok = relay_core::caps::parse_item(r).is_some_and(|(k, p, _)| k == "position" && p == relay_core::caps::PCO);
            if !(r.is_empty() || listed && kind_ok) {
                return Err(error(400, "Pick a position Planning Center lists."));
            }
            rs["leader_position_ref"] = json!(r);
            rs["leader_position"] = json!(if r.is_empty() { String::new() } else { with_cx(&c.host, |cx| rundown::describe(cx, r, "").name) });
        } else if payload.get("leader_position").is_some() {
            rs["leader_position_ref"] = json!(""); // a typed name is matched to a position on the next refresh
        }
        if let Some(v) = payload.get("mics") {
            if !v.is_array() {
                return Err(error(400, "mics must be a list."));
            }
            rs["mics"] = v.clone();
        }
        if let Some(v) = payload.get("channels") {
            if !v.is_array() {
                return Err(error(400, "channels must be a list."));
            }
            rs["channels"] = rundown::clean_channels(v);
        }
        let cleaned = rundown::clean_rundown(&rs);
        rs["mics"] = cleaned["mics"].clone();
        rs["channels"] = cleaned["channels"].clone();
        with_cx(&c.host, |cx| rundown::refresh_saved(&mut rs, cx));
        let screen = rs["screen"] == Value::Bool(true);
        saved["rundown"] = rs;
        Ok(screen)
    });
    let screen = match done {
        Ok(on) => if on { "on" } else { "off" },
        Err(r) => return r,
    };
    tracing::info!("Planning Center rundown settings saved (screen {screen})");
    audit(&c, &parts).await;
    Json(json!({"settings": settings_view(&c)})).into_response()
}

async fn rundown_redraw(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (st, want) = (s(&payload, "type"), s(&payload, "time"));
    let st = if c.follower.followed().contains(&st) { st } else { String::new() };
    let want = four_digits(&want);
    let msg = rundown_now(&c, &st, &want);
    if msg["plan"].is_null() || msg["time"].is_null() {
        return error(409, "There is no plan and service time to draw for.");
    }
    let (team, position) = (s(&payload, "team"), s(&payload, "position"));
    let prefix = format!("{}:{}:", s(&msg["plan"], "id"), s(&msg["time"], "id"));
    let only = format!("{prefix}{team}|{position}");
    let done = change(&c, |saved| {
        if let Some(d) = saved["rundown"]["draws"].as_object_mut() {
            d.retain(|k, _| !(k.starts_with(&prefix) && (position.is_empty() || *k == only)));
        }
        Ok(())
    });
    if let Err(r) = done {
        return r;
    }
    tracing::info!("Planning Center mics redrawn for {}", if position.is_empty() { "every position" } else { &position });
    audit(&c, &parts).await;
    Json(json!({"rundown": rundown_now(&c, &st, &want)})).into_response()
}

// ------------------------------------------------------------------------------------------------------------------ signage
fn signage_body(c: &Ctx) -> Value {
    let mut out = c.sync.state();
    out["service_types"] = crate::settings::followed(&c.follower.settings()).iter().map(|id| json!({"id": id, "name": c.follower.label(id)})).collect();
    out
}

async fn signage_get(State(c): State<Ctx>) -> Response {
    Json(signage_body(&c)).into_response()
}

async fn signage_settings(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (fields, problem) = signage_fields(&payload);
    if !problem.is_empty() {
        return error(400, problem);
    }
    let done = change(&c, |saved| {
        for (k, v) in fields {
            saved["signage"][k.as_str()] = v;
        }
        Ok(())
    });
    if let Err(r) = done {
        return r;
    }
    audit(&c, &parts).await;
    c.sync.look_again(); // a changed choice is looked at again at once
    c.sync.sync(false).await;
    Json(signage_body(&c)).into_response()
}

async fn signage_sync(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    if c.follower.settings()["signage"]["enabled"] != Value::Bool(true) {
        return error(409, "Switch on plan files for signage first.");
    }
    audit(&c, &parts).await;
    c.sync.sync(true).await;
    Json(signage_body(&c)).into_response()
}

// ------------------------------------------------------------------------------------------------------------------- panels
async fn panel_press(State(c): State<Ctx>, Path((panel_id, action)): Path<(String, String)>, req: Request) -> Response {
    if !control::ACTIONS.contains(&action.as_str()) {
        return detail(404, "unknown action");
    }
    if !c.control.knows_panel(&panel_id) {
        return detail(404, "unknown panel");
    }
    let raw = match read(req.into_body(), control::BODY_MAX_BYTES).await {
        Ok(r) => r,
        Err(r) => return r,
    };
    let body: Value = if raw.is_empty() { json!({}) } else {
        match serde_json::from_slice(&raw) {
            Ok(v) => v,
            Err(_) => return detail(400, "body must be JSON"),
        }
    };
    if !body.is_object() {
        return detail(400, "body must be a JSON object");
    }
    match c.control.press(&panel_id, &action, &body).await {
        Ok(state) => Json(json!({"ok": true, "service": state})).into_response(),
        Err(r) => (StatusCode::from_u16(r.status()).unwrap_or(StatusCode::BAD_GATEWAY), Json(json!({"ok": false, "error": r.0}))).into_response(),
    }
}

// ------------------------------------------------------------------------------------------------------------------ streams
fn sse(body: Body) -> Response {
    let mut r = Response::new(body);
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, no-transform"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    r
}

struct Watch {
    c: Ctx,
    st: String,
    id: u64,
    rx: tokio::sync::mpsc::Receiver<Bytes>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.c.feed.unsubscribe(&self.st, self.id);
    }
}

/// Today's plan and LIVE state for one followed service type, with a tick every heartbeat.
pub fn service_stream(c: &Ctx, query: &BTreeMap<String, String>) -> Response {
    let st = query.get("type").map_or("", |t| t.trim()).to_owned();
    // Only a followed service type: the feed is no way to make Relay ask Planning Center about anything else.
    if !c.feed.offered().iter().any(|o| o["service_type"] == st.as_str()) {
        return detail(404, "not a followed service type");
    }
    let (id, rx) = c.feed.subscribe(&st);
    let watch = Watch { c: c.clone(), st, id, rx };
    let stream = futures_util::stream::unfold(watch, |mut w| async move {
        let chunk = tokio::select! {
            got = w.rx.recv() => got?,
            () = w.c.host.shutdown.wait() => return None,
        };
        Some((Ok::<_, std::convert::Infallible>(chunk), w))
    });
    sse(Body::from_stream(stream))
}

/// A request that came in through the remote access tunnel (Cloudflare marks every one it forwards).
pub fn via_tunnel(headers: &HeaderMap) -> bool {
    ["cf-ray", "cf-connecting-ip", "cf-visitor"].iter().any(|h| headers.contains_key(*h))
}

pub fn rundown_stream(c: &Ctx, query: &BTreeMap<String, String>, headers: &HeaderMap) -> Response {
    if c.follower.settings()["rundown"]["screen"] != Value::Bool(true) {
        return detail(403, "the rundown is not switched on for /screen");
    }
    if via_tunnel(headers) {
        return detail(403, "the rundown is shown on this network only");
    }
    let st = query.get("type").map_or("", |t| t.trim()).to_owned();
    if !st.is_empty() && !c.follower.followed().contains(&st) {
        return detail(404, "not a followed service type");
    }
    let want = four_digits(query.get("time").map_or("", |t| t.trim()));
    let building = query.get("building").map_or("", |t| t.trim()).to_owned();
    if !building.is_empty() && relay_core::screens::building_uid(&building).is_none() {
        return detail(400, "not a building");
    }
    let key = (st, want, building);
    let mut shared = c.feed.rundowns.subscribe(key.clone(), |out| rundown_produce(out, c.clone(), key.clone(), c.feed.closing()));
    shared.borrow_and_update();
    // This screen's own first frame: it counts from the frame's `now`.
    let first = rundown_frame(c, &key);
    let sent = Sent::new(&first);
    let stream = futures_util::stream::unfold((shared, sent, Some(first.frame), c.host.shutdown.clone()), |(mut shared, mut sent, first, shutdown)| async move {
        if let Some(chunk) = first {
            return Some((Ok::<_, std::convert::Infallible>(chunk), (shared, sent, None, shutdown)));
        }
        loop {
            let next = tokio::select! {
                got = fanout::next(&mut shared) => got?,
                () = shutdown.wait() => return None,
            };
            if sent.wants(&next, Duration::from_secs_f64(RUNDOWN_TICK_S)) {
                return Some((Ok(next.frame), (shared, sent, None, shutdown)));
            }
        }
    });
    sse(Body::from_stream(stream))
}

fn rundown_frame(c: &Ctx, (st, want, building): &RundownKey) -> Framed {
    let msg = rundown_in(c, st, want, building);
    Framed { sig: Arc::from(rundown::signature(&msg)), frame: Bytes::from(format!("data: {msg}\n\n")) }
}

/// The service type, service time and building a screen asked for.
pub type RundownKey = (String, String, String);

/// The one producer for the screens asking for the same rundown.
async fn rundown_produce(out: watch::Sender<Option<Framed>>, c: Ctx, key: RundownKey, mut closing: watch::Receiver<u64>) {
    let (mut last, mut sent): (Option<Arc<str>>, tokio::time::Instant) = (None, tokio::time::Instant::now());
    loop {
        let next = rundown_frame(&c, &key);
        if last.as_ref() != Some(&next.sig) || sent.elapsed().as_secs_f64() >= RUNDOWN_RESEND_S {
            (last, sent) = (Some(Arc::clone(&next.sig)), tokio::time::Instant::now());
            out.send_replace(Some(next));
        }
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs_f64(RUNDOWN_TICK_S)) => {}
            _ = closing.changed() => break,
            () = c.host.shutdown.wait() => break,
        }
    }
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "planning_center.view", r);
    let control = |r| gate(&h, "planning_center.control", r);
    let manage = |r| gate(&h, "planning_center.manage", r);
    let crew = |r| gate(&h, "planning_center.chart", r);
    let base = "/api/admin/planning-center";
    Router::new()
        .route(base, manage(post(save_token).delete(disconnect)))
        .route(&format!("{base}/test"), manage(post(test)))
        .route(&format!("{base}/service-types/refresh"), manage(post(refresh_types)))
        .route(&format!("{base}/service-types"), manage(post(service_types)))
        .route(&format!("{base}/notes"), manage(post(notes)))
        .route(&format!("{base}/note-categories"), manage(post(note_categories)))
        .route(&format!("{base}/live"), view(get(live)))
        .route(&format!("{base}/plan"), control(post(pick_plan)))
        .route(&format!("{base}/rundown"), view(get(rundown_get)))
        .route(&format!("{base}/rundown/settings"), manage(post(rundown_settings)))
        .route(&format!("{base}/rundown/redraw"), control(post(rundown_redraw)))
        .route(&format!("{base}/live/{{action}}"), control(post(live_action)))
        .route(&format!("{base}/signage"), view(get(signage_get)))
        .route(&format!("{base}/signage/settings"), manage(post(signage_settings)))
        .route(&format!("{base}/signage/sync"), manage(post(signage_sync)))
        .route(&format!("{base}/report"), view(get(crate::report::list)))
        .route(&format!("{base}/report.csv"), view(get(crate::report::csv)))
        .route("/api/crew/planning-center/chart", crew(get(crate::chart::chart)))
        .route("/api/crew/planning-center/chart/file", crew(get(crate::chart::file)))
        .route("/api/panels/{panel_id}/service/{action}", post(panel_press))
        .with_state(c)
}

impl Ctx {
    fn sync_client(&self) -> crate::signagesync::MakeClient {
        Arc::clone(&self.make_client)
    }
}

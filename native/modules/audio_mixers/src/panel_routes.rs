//! A paired touch panel's own routes (#1276, #1277), and the setup page's that pair it ([`crate::pairing`]). The public wall stays read-only
//! ([`crate::panel`]); everything here needs the panel's key and answers for its own desk only.
//!
//! ```text
//! POST /mixer/_panel/state    {"panel", "key"[, "pair": true, "desk": ref]}   {"state": "unpaired" | "pair" | "expired" | "no_desk" | "ok", …}
//! POST /mixer/_panel/wall     {"panel", "key"}                                the desk as server-sent events, until the pairing ends
//! POST /mixer/_panel/channel  {"panel", "key", "n"}                           one input's processing
//! POST /mixer/_panel/sends    {"panel", "key", "to"}                          what every input sends to one mix
//! POST /mixer/_panel/scenes   {"panel", "key"}                                the desk's scenes
//! POST /mixer/_panel/control  {"panel", "key", "action", "strip", "value" | "to", "on", "db", "was"[, "confirm"]}
//!                             {…, "action": "preamp", "n": <input>, "value": {"gain" | "pad" | "phantom"}, "was": {the same}}
//! ```
//!
//! A change says what the panel was showing (`was`). When the desk has moved on since, the change is refused and the panel shows the new value:
//! an old position is never put back over somebody else's.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use relay_core::caps::page_ref;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::channel_read::{Meters, BUSY, NO_ANSWER};
use crate::mirror::Strip;
use crate::models::{clamp_db, parse_strip, OFF_DB};
use crate::pairing::{self, Access, Asked, Paired};
use crate::panel::{full, local_only, Frames};
use crate::routes::{can_manage, gear_ids, move_desk, state, value_of, Ctx, ACTIONS};
use crate::service::Desk;
use crate::web::{bad, detail, object};
use crate::KEY;

const HEARTBEAT: Duration = Duration::from_secs(10);
/// The soonest a changed desk or a new meter is told again.
const PACE: Duration = Duration::from_millis(200);
/// How soon a pairing that was taken back ends a quiet desk's stream.
const RECHECK: Duration = Duration::from_secs(5);
/// How far apart two levels may be and still be the same one: the wall rounds to a tenth.
const SAME_DB: f64 = 0.15;

const NOT_PAIRED: &str = "This panel is not paired with a sound desk.";
const NOT_ALLOWED: &str = "This panel is not allowed to do that.";
const MOVED: &str = "Someone else changed that first.";

fn no_store(mut r: Response) -> Response {
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn answer(v: Value) -> Response {
    no_store(Json(v).into_response())
}

fn not_found() -> Response {
    detail(404, "Not Found")
}

struct Asking {
    panel: String,
    key: String,
    name: String,
    body: Value,
    paired: Option<Paired>,
}

/// Who a request is from. A panel Relay has not heard of, a malformed key and the remote access tunnel are all "not found".
async fn from_panel(c: &Ctx, req: Request) -> Result<Asking, Response> {
    let (parts, body) = req.into_parts();
    if local_only(&parts.headers).is_some() {
        return Err(not_found());
    }
    let body = object(body).await?;
    let (panel, key) = (body["panel"].as_str().unwrap_or("").to_owned(), body["key"].as_str().unwrap_or("").to_owned());
    if !pairing::is_key(&key) {
        return Err(not_found());
    }
    let name = pairing::name_of(&c.host, &panel).ok_or_else(not_found)?;
    let paired = pairing::paired(&c.service.settings(), &panel, &key);
    Ok(Asking { panel, key, name, body, paired })
}

/// The same, for a request only a paired panel may make.
async fn bound(c: &Ctx, req: Request) -> Result<(Asking, Arc<Desk>, Access), Response> {
    let asking = from_panel(c, req).await?;
    let Some(p) = &asking.paired else { return Err(bad(NOT_PAIRED, 403)) };
    let desk = c.service.desk(&p.desk).ok_or_else(|| bad("The desk is not running.", 409))?;
    let access = p.access;
    Ok((asking, desk, access))
}

/// What the desk's own protocol lets Relay do, so the panel offers nothing that would be refused.
fn can(d: &Desk) -> Value {
    let (m, channels) = (d.mirror.model, d.mirror.model.id == "avantis" && d.driver.cfg.ahnet);
    json!({
        "name": if d.driver.can_name() { m.name_len } else { 0 },
        "colours": m.colour_choices(),
        "send": d.driver.can_send(),
        "sends": d.driver.reads_sends() || channels,
        "assign": d.driver.can_assign(),
        // Pan, send pre or post and groups of an input, over AH-Net.
        "mix_strip": d.mirror.model.id == "avantis" && d.driver.cfg.ahnet,
        "preamp": d.driver.can_assign() && channels,
        "channel": channels,
        "scenes": m.scenes,
        // "full scale" can say that a signal clipped; where the Avantis puts its zero is not known.
        "meters": if m.meters { "dbfs" } else if channels { "input" } else { "" },
    })
}

fn about(d: &Desk, access: Access) -> Value {
    json!({"ref": page_ref(KEY, d.id()), "name": d.cfg.name, "model": d.mirror.model.label, "access": access.id(), "can": can(d)})
}

async fn panel_state(State(c): State<Ctx>, req: Request) -> Response {
    let a = match from_panel(&c, req).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    if let Some(p) = &a.paired {
        c.pending.forget(&a.panel);
        let Some(d) = c.service.desk(&p.desk) else { return answer(json!({"state": "no_desk"})) };
        let mut out = about(&d, p.access);
        out["state"] = json!("ok");
        return answer(out);
    }
    // Only a panel whose user asked to pair it waits for an operator: one whose pairing was taken back is told so and does not ask again.
    if a.body["pair"] != json!(true) {
        return answer(json!({"state": "unpaired"}));
    }
    let wanted = a.body["desk"].as_str().unwrap_or("");
    let Some(d) = c.service.desks().into_iter().find(|d| page_ref(KEY, d.id()) == wanted) else { return answer(json!({"state": "no_desk"})) };
    match c.pending.ask(&a.panel, &a.key, d.id(), Instant::now()) {
        Asked::Full => bad("Too many panels are waiting to be paired.", 503),
        Asked::Expired => {
            c.service.bump();
            answer(json!({"state": "expired"}))
        }
        asked => {
            if asked == Asked::New {
                c.service.bump();
            }
            answer(json!({"state": "pair", "name": d.cfg.name}))
        }
    }
}

/// The desk for the panel's glass: every strip the show has, as `[key, name, colour, dB, muted]`, each of the last three `null` while unknown.
fn view(d: &Desk, access: Access) -> Value {
    let st = d.mirror.read();
    let strips: Vec<Value> = st
        .strips
        .iter()
        .filter(|s| !st.absent(d.mirror.model, s))
        .map(|s| json!([s.key, s.shown().chars().take(12).collect::<String>(), s.colour, s.db.map(tenth), s.muted]))
        .collect();
    let (scene, scene_name) = (st.scene, st.scene_name());
    drop(st);
    let mut out = about(d, access);
    out["type"] = json!("mixer");
    out["connected"] = json!(d.driver.connected());
    out["notice"] = json!(d.driver.notice());
    out["scene"] = json!(scene);
    out["scene_name"] = json!(scene_name.chars().take(40).collect::<String>());
    out["strips"] = json!(strips);
    out
}

fn tenth(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// The strips' levels, in the order of [`view`]'s; `null` where the desk supplies none.
fn levels(d: &Desk, meters: Option<&Meters>) -> Vec<Option<f64>> {
    let st = d.mirror.read();
    st.strips
        .iter()
        .filter(|s| !st.absent(d.mirror.model, s))
        .map(|s| match meters {
            Some(m) => parse_strip(&s.key).filter(|(kind, _)| *kind == "in").and_then(|(_, n)| m.level(n)),
            None => s.meter,
        })
        .map(|v| v.map(tenth))
        .collect()
}

async fn panel_wall(State(c): State<Ctx>, req: Request) -> Response {
    let (a, ..) = match bound(&c, req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Ok(permit) = Arc::clone(&c.following).try_acquire_owned() else { return full() };
    let (tx, rx) = mpsc::channel::<Bytes>(4);
    let mut changed = c.service.versions();
    let shutdown = c.host.shutdown.clone();
    tokio::spawn(async move {
        let _permit = permit;
        let (mut last, mut heard) = (None::<Value>, Vec::new());
        #[allow(unused_assignments, reason = "the last round's feed is kept alive until this round has asked for it again")]
        let mut meters: Option<Arc<Meters>> = None;
        let mut sent = Instant::now();
        loop {
            // Asked again every time: a pairing that is taken back or changed counts from the next line on.
            let now = pairing::paired(&c.service.settings(), &a.panel, &a.key).and_then(|p| Some((c.service.desk(&p.desk)?, p.access)));
            let Some((d, access)) = now else {
                let _ = tx.send(Bytes::from_static(b"data: {\"type\":\"unpaired\"}\n\n")).await;
                return;
            };
            // The same feed again while this one is still held.
            meters = if d.driver.connected() { c.readings.meters(&d) } else { None };
            let shown = view(&d, access);
            let mut out = String::new();
            if last.as_ref() != Some(&shown) {
                out = format!("data: {shown}\n\n");
                last = Some(shown);
                heard.clear();
            }
            let metered = meters.is_some() || d.mirror.model.meters;
            if metered {
                let now = levels(&d, meters.as_deref());
                if now != heard {
                    out.push_str(&format!("data: {}\n\n", json!({"type": "levels", "db": now})));
                    heard = now;
                }
            }
            if out.is_empty() && sent.elapsed() >= HEARTBEAT {
                out.push_str(": keepalive\n\n");
            }
            if !out.is_empty() {
                sent = Instant::now();
                if tx.send(Bytes::from(out)).await.is_err() {
                    return;
                }
            }
            tokio::select! {
                got = changed.changed() => {
                    if got.is_err() { return }
                    tokio::time::sleep(PACE).await;
                }
                () = tokio::time::sleep(if meters.is_some() { PACE } else { RECHECK }) => {}
                () = tx.closed() => return,
                () = shutdown.wait() => return,
            }
        }
    });
    let mut resp = Response::new(Body::from_stream(Frames(rx)));
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store, no-transform"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    resp
}

fn unread(why: &'static str) -> Response {
    bad(why, if why == NO_ANSWER || why == BUSY { 503 } else { 409 })
}

async fn panel_channel(State(c): State<Ctx>, req: Request) -> Response {
    let (a, d, _) = match bound(&c, req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let inputs = u64::from(d.mirror.model.count("in"));
    let Some(n) = a.body["n"].as_u64().filter(|n| (1..=inputs).contains(n)).and_then(|n| u16::try_from(n).ok()) else { return bad("The desk has no such channel.", 404) };
    match c.readings.read(&d, n).await {
        Ok(v) => answer(v),
        Err(why) => unread(why),
    }
}

/// `{"to", "name", "sends": {"in1": {"on", "pre", "db"}}}`. Whether a send is taken before the fader is `null` where the desk does not say.
async fn panel_sends(State(c): State<Ctx>, req: Request) -> Response {
    let (a, d, _) = match bound(&c, req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let to = a.body["to"].as_str().unwrap_or("");
    let Some(mix) = d.mirror.strip(to) else { return bad("No such mix on this desk.", 404) };
    let Some(("mix" | "smix", n)) = parse_strip(to) else { return bad("Relay cannot read the sends to that.", 409) };
    if !d.driver.connected() {
        return bad(crate::drivers::NOT_CONNECTED, 409);
    }
    let sends = if d.driver.reads_sends() {
        let st = d.mirror.read();
        let list = st.strips.iter().filter(|s| s.key.starts_with("in"));
        Value::Object(list.map(|s| (s.key.clone(), s.sends.get(&n).map_or_else(|| json!({"on": null, "pre": null, "db": null}), |(on, db)| json!({"on": on, "pre": null, "db": db})))).collect())
    } else {
        match c.readings.read_bus(&d, to).await {
            Ok(v) => v,
            Err(why) => return unread(why),
        }
    };
    answer(json!({"to": to, "name": mix.shown(), "sends": sends}))
}

async fn panel_scenes(State(c): State<Ctx>, req: Request) -> Response {
    let (_, d, _) = match bound(&c, req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let st = d.mirror.read();
    let named: Vec<Value> = st.scene_names.iter().take(500).map(|(n, name)| json!([n, name.chars().take(40).collect::<String>()])).collect();
    let out = json!({"scene": st.scene, "most": d.mirror.model.scenes, "scenes": named});
    drop(st);
    answer(out)
}

fn same_level(was: &Value, now: Option<f64>) -> bool {
    match (was.as_f64().and_then(clamp_db), now) {
        (Some(a), Some(b)) => (a - b).abs() <= SAME_DB,
        (None, None) => was.is_null(),
        _ => false,
    }
}

/// Whether the desk still is as the panel showed it when its user reached for the control. `was` is not asked about when it was left out.
pub(crate) fn unmoved(action: &str, strip: &Strip, value: &Value, was: Option<&Value>) -> bool {
    let Some(was) = was else { return true };
    match action {
        "mute" => was.as_bool() == strip.muted,
        "level" => same_level(was, strip.db),
        "name" => was.as_str() == Some(strip.shown().as_str()) || was.as_str() == strip.name.as_deref(),
        "colour" => was.as_str() == strip.colour.as_deref(),
        // Only a desk that reports its sends can be compared; the others are read by the panel itself, just before.
        "send" => value["mix"].as_u64().and_then(|m| u32::try_from(m).ok()).and_then(|m| strip.sends.get(&m)).is_none_or(|(on, db)| was["on"].as_bool() == *on && same_level(&was["db"], *db)),
        _ => true,
    }
}

/// What the Avantis does not report by itself is read from it just before the change, and compared with what the panel showed. A preamp is given by the
/// input (`n`): the desk says which socket that is now, so a changed patch never turns another mic's gain or 48V.
async fn compare_reading(c: &Ctx, d: &Desk, action: &str, body: &Value, strip: Option<&str>, value: &mut Value) -> Result<(), Response> {
    let was = &body["was"];
    let input = strip.and_then(parse_strip).filter(|(kind, _)| *kind == "in").and_then(|(_, n)| u16::try_from(n).ok());
    let readable = d.mirror.model.id == "avantis" && d.driver.cfg.ahnet;
    match action {
        "preamp" => {
            let n = body["n"].as_u64().and_then(|n| u16::try_from(n).ok()).filter(|n| (1..=d.mirror.model.count("in")).contains(&u32::from(*n)));
            let Some(n) = n else { return Err(bad("The desk has no such channel.", 404)) };
            c.readings.forget(d);
            let now = c.readings.read(d, n).await.map_err(unread)?;
            let (Some(socket), Some(preamp)) = (now["socket"].as_object(), now["preamp"].as_object()) else {
                return Err(bad("Relay cannot set the preamp this input is patched to.", 409));
            };
            let same = ["gain", "pad", "phantom"].iter().filter(|k| !value[**k].is_null()).all(|k| match preamp.get(*k) {
                Some(Value::Bool(b)) => was[*k].as_bool() == Some(*b),
                Some(v) => was[*k].as_f64().zip(v.as_f64()).is_some_and(|(a, b)| (a - b).abs() <= SAME_DB),
                None => false,
            });
            if !same {
                return Err(bad(MOVED, 409));
            }
            value["socket"] = socket.get("socket").cloned().unwrap_or_default();
            value["n"] = socket.get("n").cloned().unwrap_or_default();
        }
        "assign" if readable && was.is_boolean() => {
            let Some(n) = input else { return Ok(()) };
            c.readings.forget(d);
            let now = c.readings.read(d, n).await.map_err(unread)?;
            let in_list = |list: &Value, n: u32| list.as_array().map(|l| l.iter().any(|v| v.as_u64() == Some(u64::from(n))));
            let on = match value["to"].as_str().and_then(parse_strip) {
                Some(("main", 1)) => now["level"]["main"].as_bool(),
                Some(("dca", n)) => in_list(&now["dcas"], n),
                Some(("mgrp", n)) => in_list(&now["mute_groups"], n),
                _ => None,
            };
            if on != was.as_bool() {
                return Err(bad(MOVED, 409));
            }
        }
        "pan" | "group" if readable => {
            let Some(n) = input else { return Ok(()) };
            c.readings.forget(d);
            let now = c.readings.read(d, n).await.map_err(unread)?;
            let same = if action == "pan" {
                was.as_i64().is_some() && now["level"]["pan"].as_i64() == was.as_i64()
            } else {
                let group = value["to"].as_str().and_then(parse_strip).map(|(_, n)| u64::from(n));
                let on = now["grps"].as_array().zip(group).map(|(list, n)| list.iter().any(|v| v.as_u64() == Some(n)));
                was.is_boolean() && on == was.as_bool()
            };
            if !same {
                return Err(bad(MOVED, 409));
            }
        }
        "pre" if readable => {
            let (Some(n), Some(to)) = (input, value["to"].as_str()) else { return Ok(()) };
            c.readings.forget(d);
            let now = c.readings.read_bus(d, to).await.map_err(unread)?;
            if !was.is_boolean() || now[format!("in{n}")]["pre"] != *was {
                return Err(bad(MOVED, 409));
            }
        }
        "send" if readable && was.is_object() => {
            let (Some(n), Some(to)) = (input, value["to"].as_str()) else { return Ok(()) };
            c.readings.forget(d);
            let now = c.readings.read_bus(d, to).await.map_err(unread)?;
            let now = &now[format!("in{n}")];
            if now["on"] != was["on"] || !same_level(&was["db"], now["db"].as_f64().and_then(clamp_db)) {
                return Err(bad(MOVED, 409));
            }
        }
        _ => {}
    }
    Ok(())
}

async fn panel_control(State(c): State<Ctx>, req: Request) -> Response {
    let (a, d, access) = match bound(&c, req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Some(action) = a.body["action"].as_str().filter(|x| ACTIONS.contains(x)) else { return bad("That does nothing.", 400) };
    if !access.allows(action) {
        return bad(NOT_ALLOWED, 403);
    }
    let strip_key = a.body["strip"].as_str();
    let mut value = value_of(action, &a.body);
    if action == "send" {
        // A send turned on without a level would go out at unity.
        if value["on"] == json!(true) && value["db"].as_f64().is_none_or(|v| v <= OFF_DB) {
            return bad("Give a level in dB.", 400);
        }
        // A desk that takes sends by the mix's number has no other kind of mix.
        if let (false, Some(("mix", n))) = (d.driver.can_assign(), value["to"].as_str().and_then(parse_strip)) {
            value = json!({"mix": n, "on": value["on"], "db": value["db"]});
        }
    }
    let was = a.body.get("was");
    if matches!(action, "mute" | "level") && was.is_none() {
        return bad("Say what the panel was showing.", 400);
    }
    let risky = action == "scene" || (action == "preamp" && !value["phantom"].is_null());
    if risky && a.body["confirm"] != json!(true) {
        return bad("Confirm that first.", 400);
    }
    let _turn = c.mixing.lock().await;
    // The pairing may have been taken back while this waited for its turn.
    if pairing::paired(&c.service.settings(), &a.panel, &a.key).is_none_or(|p| p.desk != d.id() || !p.access.allows(action)) {
        return bad(NOT_PAIRED, 403);
    }
    if let Some(strip) = strip_key.and_then(|k| d.mirror.strip(k)) {
        if d.driver.connected() && !unmoved(action, &strip, &value, was) {
            return no_store(bad(MOVED, 409));
        }
    }
    if !d.driver.connected() {
        return no_store(bad(crate::drivers::NOT_CONNECTED, 409));
    }
    if let Err(r) = compare_reading(&c, &d, action, &a.body, strip_key, &mut value).await {
        return no_store(r);
    }
    let moved = move_desk(&c, &d, action, strip_key, &value).await;
    c.readings.forget(&d);
    match moved {
        Ok(what) => {
            c.host.record(&format!("audio_mixers.{action}"), &format!("{what} (panel {})", a.name), &a.panel).await;
            answer(json!({"ok": true}))
        }
        Err(r) => no_store(r),
    }
}

pub fn router() -> Router<Ctx> {
    Router::new()
        .route("/mixer/_panel/state", post(panel_state))
        .route("/mixer/_panel/wall", post(panel_wall))
        .route("/mixer/_panel/channel", post(panel_channel))
        .route("/mixer/_panel/sends", post(panel_sends))
        .route("/mixer/_panel/scenes", post(panel_scenes))
        .route("/mixer/_panel/control", post(panel_control))
}

// -- the setup page -------------------------------------------------------------------------------------------------------------------
async fn setup_state(c: &Ctx, parts: &axum::http::request::Parts) -> Response {
    let manage = can_manage(c, parts).await;
    Json(state(c, manage, &gear_ids(c).await)).into_response()
}

/// Change the saved panels as one step, off the runtime. `Err` is what to answer.
async fn change_panels(c: &Ctx, change: impl FnOnce(&mut Value) -> Result<(), Response> + Send + 'static) -> Result<(), Response> {
    let service = Arc::clone(&c.service);
    let done = tokio::task::spawn_blocking(move || {
        let mut refused = None;
        let saved = service.edit(|s| match change(s) {
            Ok(()) => true,
            Err(r) => {
                refused = Some(r);
                false
            }
        });
        match (refused, saved) {
            (Some(r), _) => Err(r),
            (None, Ok(_)) => Ok(()),
            (None, Err(_)) => Err(bad("The settings could not be saved.", 500)),
        }
    });
    done.await.unwrap_or_else(|_| Err(bad("The settings could not be saved.", 500)))?;
    c.service.bump();
    Ok(())
}

fn access_of(body: &Value) -> Result<Access, Response> {
    body["access"].as_str().and_then(Access::parse).ok_or_else(|| bad("Choose what the panel may do.", 400))
}

/// Pair a waiting panel with the desk it asks for. `code` is the one the operator compared with the panel's screen: if the panel has asked again
/// with another key since, or the code is too old, nothing is paired.
pub(crate) async fn pair(State(c): State<Ctx>, Path((did, panel)): Path<(String, String)>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let body = match object(body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let access = match access_of(&body) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Some(d) = c.service.desk(&did) else { return bad("No such desk.", 404) };
    let asked = c.pending.get(&panel, Instant::now()).filter(|(k, desk)| *desk == did && pairing::code_for(&c.host, k).is_some_and(|code| body["code"] == code.as_str()));
    let Some((key, _)) = asked else { return bad("That panel is not showing that code any more. Check its screen and try again.", 409) };
    let (id, entry) = (panel.clone(), json!({"desk": did, "access": access.id(), "key_sha": pairing::sha256_hex(&key)}));
    let saved = change_panels(&c, move |s| {
        if !s["panels"].is_object() {
            s["panels"] = json!({});
        }
        let Some(all) = s["panels"].as_object_mut() else { return Ok(()) };
        if all.len() >= pairing::PANELS_MAX && !all.contains_key(&id) {
            return Err(bad("Unpair another panel first.", 409));
        }
        all.insert(id, entry);
        Ok(())
    });
    if let Err(r) = saved.await {
        return r;
    }
    c.pending.forget(&panel);
    let name = pairing::name_of(&c.host, &panel).unwrap_or_else(|| "a panel".to_owned());
    c.host.note(&parts, "audio_mixers.panel_pair", &format!("Paired {name} with {}", d.cfg.name), &panel, Some(json!({"access": access.id()}))).await;
    setup_state(&c, &parts).await
}

/// Change what a paired panel may do.
pub(crate) async fn change(State(c): State<Ctx>, Path((did, panel)): Path<(String, String)>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let access = match object(body).await.and_then(|b| access_of(&b)) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let (id, desk) = (panel.clone(), did);
    let saved = change_panels(&c, move |s| match s["panels"].get_mut(&id).filter(|p| p["desk"] == desk.as_str()) {
        Some(p) => {
            p["access"] = json!(access.id());
            Ok(())
        }
        None => Err(bad("That panel is not paired with this desk.", 404)),
    });
    if let Err(r) = saved.await {
        return r;
    }
    let name = pairing::name_of(&c.host, &panel).unwrap_or_else(|| "a panel".to_owned());
    c.host.note(&parts, "audio_mixers.panel_access", &format!("Changed what {name} may do on the sound desk"), &panel, Some(json!({"access": access.id()}))).await;
    setup_state(&c, &parts).await
}

pub(crate) async fn unpair(State(c): State<Ctx>, Path((did, panel)): Path<(String, String)>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let id = panel.clone();
    let saved = change_panels(&c, move |s| {
        let bound = s["panels"].get(&id).is_some_and(|p| p["desk"] == did.as_str());
        match s["panels"].as_object_mut().filter(|_| bound) {
            Some(all) => {
                all.remove(&id);
                Ok(())
            }
            None => Err(bad("That panel is not paired with this desk.", 404)),
        }
    });
    if let Err(r) = saved.await {
        return r;
    }
    let name = pairing::name_of(&c.host, &panel).unwrap_or_else(|| "a panel".to_owned());
    c.host.note(&parts, "audio_mixers.panel_unpair", &format!("Unpaired {name} from the sound desk"), &panel, None).await;
    setup_state(&c, &parts).await
}

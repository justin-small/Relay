//! The admin routes (`routes.py`). Mounted by the registry, so each answers 404 while the module is off.
//!
//! The routes of one lane (`GET /api/admin/talkback`, `PUT .../settings`, `POST .../start`, `.../stop`, `.../restart`) still answer for a page written for one
//! lane: they read and change the first lane, and start, stop and restart every lane. A page of lanes (#842) reads `talk_lanes` and `totals` from the same
//! state, saves `{"lanes": [...]}` and runs one lane at `POST .../lanes/<id>/start`, `.../stop`, `.../restart`.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::{json, Value};

use crate::access;
use crate::alerts::{self, Alert};
use crate::outward::{Action, Kind};
use crate::service::{ChangeRefused, Refused, Service};
use crate::settings::{self, MAX_TALK_LANES};
use crate::speakers;
use crate::web::object;

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub service: Arc<Service>,
}

/// `{"error": text}`: what the admin page's script reads (this module's Python answered with that, not FastAPI's `detail`).
fn error(status: StatusCode, text: &str, key: Option<&str>) -> Response {
    let body = match key {
        Some(k) => json!({"error": text, "key": k}),
        None => json!({"error": text}),
    };
    (status, Json(body)).into_response()
}

fn refused(r: &Refused, with_key: bool) -> Response {
    error(StatusCode::CONFLICT, r.sentence(), with_key.then_some(r.key))
}

fn no_such_lane() -> Response {
    error(StatusCode::NOT_FOUND, "There is no such talkback lane.", None)
}

/// What a page asks for in a query string: `?since=<line id>&epoch=<epoch last seen>` to be given the lines missed instead of the newest 50, and
/// `lane=<id>` for the lane those lines belong to (the first, if none).
#[derive(Debug, Default, PartialEq, Eq)]
struct Query {
    since: Option<(u64, Option<String>)>,
    lane: Option<String>,
}

/// A `since` that is not a number is a 400 (the caller's); an `epoch` is only compared, so it needs no decoding.
fn query(raw: Option<&str>) -> Result<Query, ()> {
    let (mut since, mut epoch, mut lane) = (None, None, None);
    for pair in raw.unwrap_or("").split('&') {
        match pair.split_once('=') {
            Some(("since", v)) => since = Some(v.parse::<u64>().map_err(|_| ())?),
            Some(("epoch", v)) => epoch = Some(v.to_owned()),
            Some(("lane", v)) if !v.is_empty() => lane = Some(v.to_owned()),
            _ => {}
        }
    }
    Ok(Query { since: since.map(|s| (s, epoch)), lane })
}

async fn admin_state(State(c): State<Ctx>, req: Request) -> Response {
    let Ok(q) = query(req.uri().query()) else {
        return error(StatusCode::BAD_REQUEST, "since is the id of the last line you have: a whole number.", None);
    };
    if q.lane.as_deref().is_some_and(|id| c.service.lane(id).is_none()) {
        return no_such_lane();
    }
    Json(c.service.snapshot_since(q.since.as_ref().map(|(id, e)| (*id, e.as_deref())), q.lane.as_deref())).into_response()
}

async fn admin_levels(State(c): State<Ctx>) -> Response {
    Json(c.service.levels()).into_response()
}

/// Whether the body asked for a backend at all, the way Python's truthiness read it: `0`, `""`, `null`, `false` and empty lists and objects ask for none.
fn asked(backend: Option<&Value>) -> bool {
    match backend {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::String(b)) => !b.is_empty(),
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(Value::Bool(true)) => true,
    }
}

async fn admin_settings(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    // A body with a list of lanes is the whole list; one without is an older page's one lane, which changes the first lane and leaves the others.
    let (new, entries): (Vec<_>, Vec<&Value>) = match payload.get("lanes") {
        Some(Value::Array(a)) => (settings::lanes(&payload), a.iter().filter(|e| e.is_object()).take(MAX_TALK_LANES).collect()),
        _ => (settings::apply_legacy(&c.service.entries(), &payload), vec![&payload]),
    };
    if entries.iter().zip(&new).any(|(e, l)| asked(e.get("backend")) && l.backend.is_empty()) {
        return error(StatusCode::BAD_REQUEST, "Pick a transcription backend from the list.", None);
    }
    let shared = settings::unconfirmed_shares(&new);
    if !shared.is_empty() {
        let body = json!({
            "error": "Two talkback lanes would listen to the same audio bus lane. Confirm that they may share it, or pick another lane.",
            "key": "lane_shared",
            "shared": shared.iter().map(|(bus, ids)| json!({"lane": bus, "ids": ids})).collect::<Vec<_>>(),
        });
        return (StatusCode::CONFLICT, Json(body)).into_response();
    }
    // The new sessions open before the old ones close. Settings that cannot run are not kept: the old ones are put back, and the old sessions never stopped.
    match c.service.change_settings(&new).await {
        Ok(()) => {}
        Err(ChangeRefused::NotSaved) => return error(StatusCode::BAD_REQUEST, "The settings could not be saved.", None),
        Err(ChangeRefused::Lane(r)) => return refused(&r, false),
    }
    let target = match (new.len(), new[0].lane) {
        (1, 0) => "no lane".to_owned(),
        (1, n) => format!("lane {n}"),
        (n, _) => format!("{n} lanes"),
    };
    c.host.note(&parts, "talkback.settings", "Changed the talkback settings", &target, None).await;
    Json(c.service.snapshot()).into_response()
}

/// Start, stop or restart every lane (or the one `lane` names). An answer that is a refusal is only given when nothing could be done: a lane that is refused
/// does not stop the others.
async fn run(c: Ctx, req: Request, lane: Option<String>, action: &'static str, what: &'static str) -> Response {
    let (parts, _) = req.into_parts();
    let (target, refusals) = if let Some(id) = lane {
        let Some(l) = c.service.lane(&id) else { return no_such_lane() };
        let done = match action {
            "start" => l.start().await.map(|_| ()),
            "stop" => {
                l.stop().await;
                Ok(())
            }
            _ => l.restart().await.map(|_| ()),
        };
        (l.name(), done.err().into_iter().collect::<Vec<_>>())
    } else {
        let results = match action {
            "start" => c.service.start_all().await.into_iter().map(|(_, r)| r.map(|_| ())).collect::<Vec<_>>(),
            "stop" => {
                c.service.stop_all().await;
                Vec::new()
            }
            _ => c.service.restart_all().await.into_iter().map(|(_, r)| r.map(|_| ())).collect::<Vec<_>>(),
        };
        let all_refused = !results.is_empty() && results.iter().all(Result::is_err);
        (String::new(), if all_refused { results.into_iter().filter_map(Result::err).collect() } else { Vec::new() })
    };
    if let Some(r) = refusals.first() {
        return refused(r, true);
    }
    c.host.note(&parts, &format!("talkback.{action}"), what, &target, None).await;
    Json(c.service.snapshot()).into_response()
}

async fn admin_start(State(c): State<Ctx>, req: Request) -> Response {
    run(c, req, None, "start", "Started talkback transcription").await
}

async fn admin_stop(State(c): State<Ctx>, req: Request) -> Response {
    run(c, req, None, "stop", "Stopped talkback transcription").await
}

async fn admin_restart(State(c): State<Ctx>, req: Request) -> Response {
    run(c, req, None, "restart", "Restarted talkback transcription").await
}

async fn lane_start(State(c): State<Ctx>, Path(id): Path<String>, req: Request) -> Response {
    run(c, req, Some(id), "start", "Started a talkback lane").await
}

async fn lane_stop(State(c): State<Ctx>, Path(id): Path<String>, req: Request) -> Response {
    run(c, req, Some(id), "stop", "Stopped a talkback lane").await
}

async fn lane_restart(State(c): State<Ctx>, Path(id): Path<String>, req: Request) -> Response {
    run(c, req, Some(id), "restart", "Restarted a talkback lane").await
}

/// What a speaker route that did not work answers: 404 for a lane or speaker that is not there, 400 for a merge of a speaker into itself.
fn speaker_refused(r: speakers::Refused) -> Response {
    match r {
        speakers::Refused::Unknown => error(StatusCode::NOT_FOUND, "There is no such speaker.", None),
        speakers::Refused::Same => error(StatusCode::BAD_REQUEST, "A speaker cannot be merged into itself.", None),
        speakers::Refused::Full => error(StatusCode::CONFLICT, "The list of saved names is full. Forget someone to make room.", None),
    }
}

/// What names a speaker writes and flushes the roster's files, so it runs off the async workers.
async fn off_worker<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, Response> {
    tokio::task::spawn_blocking(work).await.map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "That could not be done.", None))
}

/// Take or turn down the name suggested for a speaker by the sound of their voice (`{"accept": true}`). A voice is only ever suggested: nothing is named until
/// this says so.
async fn speaker_suggestion(State(c): State<Ctx>, Path((id, speaker)): Path<(String, String)>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(accept) = payload.get("accept").and_then(Value::as_bool) else {
        return error(StatusCode::BAD_REQUEST, "accept is true or false.", None);
    };
    let Some(lane) = c.service.lane(&id) else { return no_such_lane() };
    let answering = Arc::clone(&lane);
    match off_worker(move || answering.answer_suggestion(&speaker, accept)).await {
        Ok(Ok(_)) => {}
        Ok(Err(r)) => return speaker_refused(r),
        Err(r) => return r,
    }
    let what = if accept { "Accepted a suggested talkback speaker name" } else { "Turned down a suggested talkback speaker name" };
    c.host.note(&parts, "talkback.speaker", what, &lane.name(), None).await;
    Json(json!({"speakers": lane.speakers(), "suggestions": lane.suggestions()})).into_response()
}

/// Name the speakers who have no name as the last session on this audio input named them.
async fn lane_apply_last(State(c): State<Ctx>, Path(id): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let Some(lane) = c.service.lane(&id) else { return no_such_lane() };
    let applying = Arc::clone(&lane);
    let named = match off_worker(move || applying.apply_last()).await {
        Ok(n) => n,
        Err(r) => return r,
    };
    c.host.note(&parts, "talkback.speaker", "Applied the last talkback speaker names", &lane.name(), None).await;
    Json(json!({"named": named, "speakers": lane.speakers()})).into_response()
}

/// Forget one person: the name and the voice print are deleted from the disk and cannot be got back.
async fn roster_forget(State(c): State<Ctx>, Path(name): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let service = Arc::clone(&c.service);
    match off_worker(move || service.forget(&name)).await {
        Ok(true) => {}
        Ok(false) => return error(StatusCode::NOT_FOUND, "There is no such saved name.", None),
        Err(r) => return r,
    }
    // The audit trail says that someone was forgotten, not who: the name goes with the person.
    c.host.note(&parts, "talkback.roster", "Forgot a saved talkback speaker and their voice print", "", None).await;
    Json(c.service.roster_view()).into_response()
}

/// Forget everybody: every name and every voice print is deleted from the disk and cannot be got back.
async fn roster_forget_all(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let service = Arc::clone(&c.service);
    let n = match off_worker(move || service.forget_all()).await {
        Ok(n) => n,
        Err(r) => return r,
    };
    c.host.note(&parts, "talkback.roster", "Forgot every saved talkback speaker and voice print", &format!("{n} people"), None).await;
    Json(c.service.roster_view()).into_response()
}

/// The operator has read the roster's problem (a file that could not be read).
async fn roster_dismiss(State(c): State<Ctx>) -> Response {
    c.service.clear_roster_problem();
    Json(c.service.roster_view()).into_response()
}

/// Turn voice matching on or off (`{"enabled": true}`).
async fn fingerprint_switch(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(on) = payload.get("enabled").and_then(Value::as_bool) else {
        return error(StatusCode::BAD_REQUEST, "enabled is true or false.", None);
    };
    if !c.service.set_fingerprint(on) {
        return error(StatusCode::BAD_REQUEST, "The settings could not be saved.", None);
    }
    c.host.note(&parts, "talkback.fingerprint", if on { "Turned talkback voice matching on" } else { "Turned talkback voice matching off" }, "", None).await;
    Json(c.service.roster_view()).into_response()
}

/// Name a speaker (`{"name": "Dana"}`; an empty name takes the name away). The lines already said take it, and viewers are told.
async fn speaker_rename(State(c): State<Ctx>, Path((id, speaker)): Path<(String, String)>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(lane) = c.service.lane(&id) else { return no_such_lane() };
    let name = payload.get("name").and_then(Value::as_str).unwrap_or("");
    let (naming, name) = (Arc::clone(&lane), name.to_owned());
    match off_worker(move || naming.rename_speaker(&speaker, &name)).await {
        Ok(Ok(_)) => {}
        Ok(Err(r)) => return speaker_refused(r),
        Err(r) => return r,
    }
    c.host.note(&parts, "talkback.speaker", "Named a talkback speaker", &lane.name(), None).await;
    Json(json!({"speakers": lane.speakers()})).into_response()
}

/// Merge speaker `speaker` into `{"into": "<speaker id>"}`: the backend heard one person as two.
async fn speaker_merge(State(c): State<Ctx>, Path((id, speaker)): Path<(String, String)>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(lane) = c.service.lane(&id) else { return no_such_lane() };
    let into = payload.get("into").and_then(Value::as_str).unwrap_or("");
    if let Err(r) = lane.merge_speakers(&speaker, into) {
        return speaker_refused(r);
    }
    c.host.note(&parts, "talkback.speaker", "Merged two talkback speakers", &lane.name(), None).await;
    Json(json!({"speakers": lane.speakers()})).into_response()
}

/// Set the guest PIN of one lane, or of every lane with no lane named (`{"pin": "…"}`, digits); `{"pin": ""}` takes it away. Guests lose the lanes whose PIN
/// changed.
async fn set_pin(c: Ctx, req: Request, lane: Option<String>) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let lane = match lane {
        Some(id) => match c.service.lane(&id) {
            Some(l) => Some(l),
            None => return no_such_lane(),
        },
        None => None,
    };
    let Some(pin) = payload.get("pin").and_then(Value::as_str) else {
        return error(StatusCode::BAD_REQUEST, "pin is text.", None);
    };
    let hash = if pin.is_empty() {
        None
    } else if access::valid_pin(pin) {
        let pin = pin.to_owned();
        let Ok(Some(hash)) = tokio::task::spawn_blocking(move || access::hash_pin(&pin)).await else {
            return error(StatusCode::INTERNAL_SERVER_ERROR, "The PIN could not be saved.", None);
        };
        Some(hash)
    } else {
        return error(StatusCode::BAD_REQUEST, &format!("A PIN is {} to {} digits.", access::MIN_PIN, access::MAX_PIN), None);
    };
    if !c.service.set_pin_hash(lane.as_ref().map(|l| l.id()), hash.as_deref()) {
        return error(StatusCode::BAD_REQUEST, "The settings could not be saved.", None);
    }
    let what = if hash.is_some() { "Set a talkback guest PIN" } else { "Took a talkback guest PIN away" };
    let target = lane.map_or_else(|| "every lane".to_owned(), |l| l.name());
    c.host.note(&parts, "talkback.pin", what, &target, None).await;
    Json(json!({"pin_set": hash.is_some()})).into_response()
}

async fn pin_set(State(c): State<Ctx>, req: Request) -> Response {
    set_pin(c, req, None).await
}

async fn lane_pin(State(c): State<Ctx>, Path(id): Path<String>, req: Request) -> Response {
    set_pin(c, req, Some(id)).await
}

/// Who can be put on a lane: the accounts that are turned on, `{"people": [{"id", "name"}]}`.
async fn people(State(c): State<Ctx>) -> Response {
    Json(json!({"people": c.host.people().await.unwrap_or_default()})).into_response()
}

/// Set who is on a lane (`{"members": [account id]}`, the whole list).
async fn lane_members(State(c): State<Ctx>, Path(id): Path<String>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(lane) = c.service.lane(&id) else { return no_such_lane() };
    let ids = payload
        .get("members")
        .and_then(Value::as_array)
        .filter(|a| a.len() <= settings::MAX_MEMBERS)
        .and_then(|a| a.iter().map(|v| v.as_i64().filter(|n| *n > 0)).collect::<Option<BTreeSet<i64>>>());
    let Some(ids) = ids else {
        return error(StatusCode::BAD_REQUEST, "members is a list of account ids.", None);
    };
    if !c.service.set_members(&id, &ids) {
        return error(StatusCode::BAD_REQUEST, "The settings could not be saved.", None);
    }
    c.host.note(&parts, "talkback.members", "Changed who is on a talkback lane", &lane.name(), None).await;
    Json(json!({"members": ids})).into_response()
}

/// Put one account on a lane or take it off (`{"on": true}`). The page uses this, not the whole list, which it may hold out of date (#878).
async fn lane_member(State(c): State<Ctx>, Path((id, user)): Path<(String, i64)>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(lane) = c.service.lane(&id) else { return no_such_lane() };
    let Some(on) = payload.get("on").and_then(Value::as_bool).filter(|_| user > 0) else {
        return error(StatusCode::BAD_REQUEST, "on is true or false, for an account id.", None);
    };
    let Some(ids) = c.service.set_member(&id, user, on) else {
        return error(StatusCode::BAD_REQUEST, "The settings could not be saved.", None);
    };
    c.host.note(&parts, "talkback.members", "Changed who is on a talkback lane", &lane.name(), None).await;
    Json(json!({"members": ids})).into_response()
}

/// What is wrong with a list of alerts an operator sent, if anything. A saved list is cleaned quietly; one being saved is not cut without saying so.
fn alerts_problem(list: &[Value], lanes: &[String]) -> Option<String> {
    if list.len() > alerts::MAX_ALERTS {
        return Some(format!("There can be {} alerts at most.", alerts::MAX_ALERTS));
    }
    for entry in list {
        let rows = |key: &str| entry.get(key).and_then(Value::as_array).into_iter().flatten();
        let phrases: Vec<&str> = rows("phrases").filter_map(Value::as_str).filter(|p| !p.trim().is_empty()).collect();
        if phrases.is_empty() || phrases.iter().any(|p| alerts::clean_phrase(p).is_none()) {
            return Some("Each alert needs at least one word or phrase to listen for.".to_owned());
        }
        if phrases.len() > alerts::MAX_PHRASES {
            return Some(format!("An alert can have {} phrases at most.", alerts::MAX_PHRASES));
        }
        if phrases.iter().any(|p| p.trim().chars().count() > alerts::MAX_PHRASE_CHARS) {
            return Some(format!("A phrase can be {} characters at most.", alerts::MAX_PHRASE_CHARS));
        }
        if !entry.get("cooldown_s").is_none_or(|v| v.as_i64().is_some_and(|s| (0..=alerts::MAX_COOLDOWN_S).contains(&s))) {
            return Some(format!("The wait before an alert may fire again is 0 to {} seconds.", alerts::MAX_COOLDOWN_S));
        }
        if rows("lanes").any(|l| !l.as_str().is_some_and(|l| lanes.iter().any(|have| have == l))) {
            return Some("There is no such talkback lane.".to_owned());
        }
        if entry.get("action").is_some_and(|a| !a.is_null() && Action::clean(a).is_none()) {
            return Some("Pick what the alert does, or choose nothing.".to_owned());
        }
    }
    None
}

/// Save the keyword alerts (`{"alerts": [{"id", "name", "enabled", "phrases", "lanes", "cooldown_s", "share", "action"}]}`, the whole list).
/// An action that raises an alert or shows a stage message also needs the permission to send alerts.
async fn admin_alerts(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(list) = payload.get("alerts").and_then(Value::as_array) else {
        return error(StatusCode::BAD_REQUEST, "alerts is a list.", None);
    };
    let lanes: Vec<String> = c.service.entries().into_iter().map(|l| l.id).collect();
    if let Some(problem) = alerts_problem(list, &lanes) {
        return error(StatusCode::BAD_REQUEST, &problem, None);
    }
    let sends = list.iter().filter_map(|e| e.get("action").and_then(Action::clean)).any(|a| a.kind != Kind::Run);
    if sends && c.host.caller(&parts).await.is_some_and(|who| !who.can("alerts.send")) {
        return error(StatusCode::FORBIDDEN, "You need the permission to send alerts to have a keyword alert raise one.", None);
    }
    if !c.service.set_alerts(&Value::Array(list.clone())) {
        return error(StatusCode::BAD_REQUEST, "The settings could not be saved.", None);
    }
    let saved = c.service.alerts();
    c.host.note(&parts, "talkback.alerts", "Changed the talkback keyword alerts", &format!("{} alerts", saved.len()), None).await;
    Json(json!({"alerts": saved.iter().map(Alert::to_value).collect::<Vec<_>>()})).into_response()
}

/// Rename a saved person on every lane (`{"name": "Dana R"}`).
async fn roster_rename(State(c): State<Ctx>, Path(name): Path<String>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let to = payload.get("name").and_then(Value::as_str).unwrap_or("");
    if speakers::clean_name(to).is_empty() {
        return error(StatusCode::BAD_REQUEST, "name is the new name.", None);
    }
    let (service, to) = (Arc::clone(&c.service), to.to_owned());
    match off_worker(move || service.rename_person(&name, &to).is_some()).await {
        Ok(true) => {}
        Ok(false) => return error(StatusCode::NOT_FOUND, "There is no such saved name.", None),
        Err(r) => return r,
    }
    // As with forgetting, the audit trail does not name the person.
    c.host.note(&parts, "talkback.roster", "Renamed a saved talkback speaker", "", None).await;
    Json(c.service.roster_view()).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "talkback.view", r);
    let control = |r| gate(&h, "talkback.control", r);
    let manage = |r| gate(&h, "talkback.manage", r);
    Router::new()
        .route("/api/admin/talkback", view(get(admin_state)))
        .route("/api/admin/talkback/levels", view(get(admin_levels)))
        .route("/api/admin/talkback/settings", manage(put(admin_settings)))
        .route("/api/admin/talkback/start", control(post(admin_start)))
        .route("/api/admin/talkback/stop", control(post(admin_stop)))
        .route("/api/admin/talkback/restart", control(post(admin_restart)))
        .route("/api/admin/talkback/lanes/{id}/start", control(post(lane_start)))
        .route("/api/admin/talkback/lanes/{id}/stop", control(post(lane_stop)))
        .route("/api/admin/talkback/lanes/{id}/restart", control(post(lane_restart)))
        .route("/api/admin/talkback/lanes/{id}/speakers/{speaker}", control(put(speaker_rename)))
        .route("/api/admin/talkback/lanes/{id}/speakers/{speaker}/merge", control(post(speaker_merge)))
        .route("/api/admin/talkback/lanes/{id}/speakers/{speaker}/suggestion", control(post(speaker_suggestion)))
        .route("/api/admin/talkback/lanes/{id}/apply-last-names", control(post(lane_apply_last)))
        .route("/api/admin/talkback/roster", control(delete(roster_forget_all)))
        .route("/api/admin/talkback/roster/dismiss", control(post(roster_dismiss)))
        .route("/api/admin/talkback/roster/{name}", control(delete(roster_forget).put(roster_rename)))
        .route("/api/admin/talkback/people", manage(get(people)))
        .route("/api/admin/talkback/lanes/{id}/members", manage(put(lane_members)))
        .route("/api/admin/talkback/lanes/{id}/members/{user}", manage(put(lane_member)))
        .route("/api/admin/talkback/lanes/{id}/pin", manage(put(lane_pin)))
        .route("/api/admin/talkback/fingerprint", control(put(fingerprint_switch)))
        .route("/api/admin/talkback/pin", manage(put(pin_set)))
        .route("/api/admin/talkback/alerts", manage(put(admin_alerts)))
        .with_state(c)
}

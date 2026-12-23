//! REAPER's admin routes (`routes.py`). Mounted by the registry, so each answers 404 while the module is off. A command is sent once and never retried:
//! UDP has no answer to wait for, and REAPER's own feedback shows what happened.


use std::sync::Arc;

use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::{json, Value};

use crate::machine::Machine;
use crate::projects;
use crate::service::{action_number, Service};
use crate::settings::{clean_marker, clean_settings, new_id, MAX_MACHINES};
use crate::web::{error, object};
use crate::KEY;

#[derive(Clone)]
pub struct Ctx {
    /// Why the last automatic run could not make projects, `""` when it could.
    pub projects_error: std::sync::Arc<std::sync::Mutex<String>>,
    pub host: Host,
    pub service: Arc<Service>,
}

const NONE_ANSWERED: &str = "No REAPER computer answered.";

/// Ask the running computer for its whole state and wait for an answer.
pub async fn test_machine(m: &Machine, wait: std::time::Duration) -> Value {
    let cfg = m.cfg();
    let name = cfg.name;
    let err = m.error();
    if !err.is_empty() {
        return json!({"ok": false, "detail": format!("{name}: {err}")});
    }
    let before = m.link.state().heard_at;
    if !m.link.refresh() {
        return json!({"ok": false, "detail": format!("{name}: Relay could not send to REAPER.")});
    }
    let end = tokio::time::Instant::now() + wait;
    while tokio::time::Instant::now() < end {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        if m.link.state().heard_at > before {
            let tracks = m.tracks();
            let armed = tracks.iter().filter(|t| t["armed"] == json!(true)).count();
            let recording = m.link.state().recording;
            return json!({"ok": true, "detail": format!("{name}: REAPER answered: {} track{}, {armed} armed, {}.", tracks.len(), if tracks.len() == 1 { "" } else { "s" }, if recording { "recording" } else { "not recording" })});
        }
    }
    json!({"ok": false, "detail": format!("{name}: REAPER did not answer. In REAPER's OSC surface, set the device IP to this computer and the device port to {}.", cfg.listen_port)})
}

async fn admin_state(State(c): State<Ctx>) -> Response {
    Json(c.service.snapshot()).into_response()
}

async fn admin_settings(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(sent) = payload["machines"].as_array() else { return error(400, "Send the list of REAPER computers.") };
    if sent.len() > MAX_MACHINES {
        return error(400, &format!("Relay follows up to {MAX_MACHINES} REAPER computers."));
    }
    let saved: Vec<String> = c.service.settings()["machines"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_owned)).collect();
    let mut machines: Vec<Value> = Vec::new();
    for m in sent.iter().filter(|m| m.is_object()) {
        let mut m = m.clone();
        if !m["id"].as_str().is_some_and(|id| saved.iter().any(|s| s == id)) {
            m["id"] = json!(new_id());
        }
        if let Some(h) = m["host"].as_str().filter(|h| !h.trim().is_empty()) {
            if clean_settings(&json!({"machines": [{"host": h}]}))["machines"][0]["host"] == json!("") {
                return error(400, "That is not an address: use the REAPER computer's IP address, like 192.168.1.70, or 127.0.0.1 for this computer.");
            }
        }
        machines.push(m);
    }
    let ports: Vec<i64> = machines.iter().filter_map(|m| m["listen_port"].as_i64()).collect();
    if ports.iter().enumerate().any(|(i, p)| ports[..i].contains(p)) {
        return error(400, "Give each REAPER computer its own listen port.");
    }
    // One step, so a project setting saved meanwhile is not undone.
    let saved = c.host.update_settings(KEY, |stored| {
        let new = clean_settings(&json!({"machines": machines, "projects": stored["projects"]}));
        stored.clone_from(&new);
        Ok::<_, ()>(new)
    });
    let Ok(Ok(new)) = saved else { return error(500, "The settings could not be saved.") };
    c.service.restart().await;
    let names: Vec<&str> = new["machines"].as_array().into_iter().flatten().filter_map(|m| m["name"].as_str()).collect();
    c.host.note(&parts, "reaper.settings", "Changed the REAPER computers", &if names.is_empty() { "(none)".to_owned() } else { names.join(", ") }, None).await;
    Json(c.service.snapshot()).into_response()
}

async fn admin_test(State(c): State<Ctx>, req: Request) -> Response {
    let payload = match object(req.into_body()).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(m) = payload["machine"].as_str().and_then(|id| c.service.machine(id)) else { return Json(json!({"ok": false, "detail": "Save this REAPER computer first."})).into_response() };
    Json(test_machine(&m, c.service.test_wait()).await).into_response()
}

/// The computer a command names: `""` for every one that answers, or a 404.
fn which(c: &Ctx, payload: &Value) -> Result<String, Response> {
    match &payload["machine"] {
        Value::Null => Ok(String::new()),
        Value::String(s) if s.is_empty() => Ok(String::new()),
        Value::String(s) if c.service.machine(s).is_some() => Ok(s.clone()),
        _ => Err(error(404, "There is no such REAPER computer.")),
    }
}

async fn admin_record(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let id = match which(&c, &payload) {
        Ok(i) => i,
        Err(r) => return r,
    };
    let done = c.service.record(&id);
    if done.is_empty() {
        return error(502, NONE_ANSWERED);
    }
    c.host.note(&parts, "reaper.record", &format!("REAPER ({}): started recording", done.join(", ")), "", None).await;
    Json(json!({"ok": true, "done": done})).into_response()
}

async fn admin_stop(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let id = match which(&c, &payload) {
        Ok(i) => i,
        Err(r) => return r,
    };
    let done = c.service.stop_recording(&id);
    if done.is_empty() {
        return error(502, NONE_ANSWERED);
    }
    c.host.note(&parts, "reaper.stop", &format!("REAPER ({}): stopped recording", done.join(", ")), "", None).await;
    Json(json!({"ok": true, "done": done})).into_response()
}

async fn admin_marker(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let id = match which(&c, &payload) {
        Ok(i) => i,
        Err(r) => return r,
    };
    let name = clean_marker(payload["name"].as_str().unwrap_or(""));
    let done = c.service.marker(&name, &id).await;
    if done.is_empty() {
        return error(502, NONE_ANSWERED);
    }
    c.host.note(&parts, "reaper.marker", format!("REAPER ({}): marker {name}", done.join(", ")).trim_end(), "", None).await;
    Json(json!({"ok": true, "done": done})).into_response()
}

async fn admin_action(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let id = match which(&c, &payload) {
        Ok(i) => i,
        Err(r) => return r,
    };
    let number = match &payload["action"] {
        Value::String(s) => action_number(s),
        Value::Number(n) => n.as_i64().and_then(|n| i32::try_from(n).ok()).filter(|n| (1..=99_999_999).contains(n)),
        _ => None,
    };
    let Some(a) = number else { return error(400, "Give REAPER's action number (its Command ID in the Actions list), like 40157.") };
    let done = c.service.action(a, &id);
    if done.is_empty() {
        return error(502, NONE_ANSWERED);
    }
    c.host.note(&parts, "reaper.action", &format!("REAPER ({}): ran action {a}", done.join(", ")), "", None).await;
    Json(json!({"ok": true, "done": done})).into_response()
}

async fn admin_track(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(m) = payload["machine"].as_str().and_then(|id| c.service.machine(id)) else { return error(404, "There is no such REAPER computer.") };
    let cfg = m.cfg();
    let Some(n) = payload["track"].as_i64().filter(|n| (1..=i64::from(cfg.tracks)).contains(n)).and_then(|n| u32::try_from(n).ok()) else { return error(400, "Choose a track.") };
    let label: String = {
        let st = m.link.state();
        match st.tracks.get(&n) {
            Some(t) if !t.name.is_empty() => t.name.chars().take(60).collect(),
            _ => format!("Track {n}"),
        }
    };
    let mut sent: Vec<String> = Vec::new();
    if let Some(arm) = payload["arm"].as_bool() {
        if !m.link.arm(n, arm) {
            return error(502, "REAPER could not be reached.");
        }
        sent.push(format!("{}{label}", if arm { "armed " } else { "disarmed " }));
    }
    if let Some(mute) = payload["mute"].as_bool() {
        if !m.link.mute(n, mute) {
            return error(502, "REAPER could not be reached.");
        }
        sent.push(format!("{}{label}", if mute { "muted " } else { "unmuted " }));
    }
    if sent.is_empty() {
        return error(400, "Say whether to arm or mute the track.");
    }
    c.host.note(&parts, "reaper.track", &format!("REAPER ({}): {}", cfg.name, sent.join(", ")), &cfg.id, None).await;
    Json(json!({"ok": true})).into_response()
}

fn project_settings(c: &Ctx) -> Value {
    projects::clean(&c.service.settings()["projects"])
}

fn days(c: &Ctx) -> i64 {
    project_settings(c)["days"].as_i64().unwrap_or(1)
}

/// The coming services and which of them have a project.
async fn projects_page(c: &Ctx) -> Response {
    let mut out = project_settings(c);
    let made = projects::made(&c.host).await;
    out["helper"] = json!(projects::helper(&c.host));
    out["services"] = projects::coming(&c.host, days(c))
        .iter()
        .map(|s| json!({"start": s.start, "name": s.name, "schedule": s.schedule, "created": made.as_ref().is_ok_and(|m| m.contains(&s.name))}))
        .collect();
    let auto = c.projects_error.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    out["error"] = json!(made.err().unwrap_or(auto));
    Json(out).into_response()
}

async fn admin_projects(State(c): State<Ctx>) -> Response {
    projects_page(&c).await
}

async fn admin_projects_settings(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let projects = projects::clean(&payload);
    // One step, so a computer saved meanwhile is not undone.
    let saved = c.host.update_settings(KEY, |stored| {
        let mut new = clean_settings(stored);
        new["projects"] = projects;
        *stored = new;
        Ok::<(), ()>(())
    });
    if saved.is_err() {
        return error(500, "The settings could not be saved.");
    }
    c.host.note(&parts, "reaper.projects", "Changed how REAPER project folders are made", "", None).await;
    projects_page(&c).await
}

async fn admin_project_create(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(start) = payload["start"].as_i64() else { return error(400, projects::NO_SERVICE) };
    match projects::create(&c.host, days(&c), start, payload["replace"] == true).await {
        Ok(out) => {
            if out["created"] == true {
                c.host.note(&parts, "reaper.project_create", "Made a REAPER project", out["name"].as_str().unwrap_or(""), None).await;
            }
            Json(out).into_response()
        }
        Err(e) => error(502, &e),
    }
}

async fn admin_project_open(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(start) = payload["start"].as_i64() else { return error(400, projects::NO_SERVICE) };
    match projects::open(&c.host, days(&c), start).await {
        Ok(name) => {
            c.host.note(&parts, "reaper.project_open", "Opened a REAPER project", &name, None).await;
            Json(json!({"ok": true})).into_response()
        }
        Err(e) => error(502, &e),
    }
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "reaper.view", r);
    let control = |r| gate(&h, "reaper.control", r);
    let manage = |r| gate(&h, "reaper.manage", r);
    let base = "/api/admin/reaper";
    Router::new()
        .route(base, view(get(admin_state)))
        .route(&format!("{base}/settings"), manage(put(admin_settings)))
        .route(&format!("{base}/test"), manage(post(admin_test)))
        .route(&format!("{base}/record"), control(post(admin_record)))
        .route(&format!("{base}/stop"), control(post(admin_stop)))
        .route(&format!("{base}/marker"), control(post(admin_marker)))
        .route(&format!("{base}/action"), control(post(admin_action)))
        .route(&format!("{base}/track"), control(post(admin_track)))
        .route(&format!("{base}/projects"), view(get(admin_projects)))
        .route(&format!("{base}/projects/settings"), manage(put(admin_projects_settings)))
        .route(&format!("{base}/projects/create"), control(post(admin_project_create)))
        .route(&format!("{base}/projects/open"), control(post(admin_project_open)))
        .with_state(c)
}

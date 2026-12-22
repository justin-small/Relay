//! The Schedules page's routes (#723): `app/main.py`'s `/api/admin/schedules` (list, create, change, delete), with the checks of
//! `relay_core::schedules` and the sentences of `app/schedules.py`. A change is saved to config.json and the scheduler looks again at once.
//!
//! "Used by" is asked of everything that can pick a schedule: the engine and the boards (read here from the settings), and each module
//! that offers `schedules.used.<module>`.

// axum's `Response` is the error half of every helper here (the answer to send instead), as in captions.rs.

use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::future::join_all;
use relay_core::caps::{Cues, ScheduleUsers, SCHEDULE_USERS_PREFIX};
use relay_core::schedules::{self, REF_PREFIX, US_TIMEZONES};
use serde_json::{json, Map, Value};

use crate::accounts::detail;
use crate::captions::{change_settings, guard, Api, Ext};

fn now() -> i64 {
    relay_captions::clock::wall() as i64
}

fn refusal(key: &str) -> Response {
    (StatusCode::BAD_REQUEST, axum::Json(json!({"error": schedules::message(key)}))).into_response()
}

fn in_use(users: &[Value]) -> Response {
    (StatusCode::CONFLICT, axum::Json(json!({"error": schedules::message("in_use"), "used_by": users}))).into_response()
}

/// What picks schedule `sid` in core's own settings: the engine, the boards and the automation rules that name it.
fn used_here(cfg: &Value, sid: &str) -> Vec<Value> {
    let want = format!("{REF_PREFIX}{sid}");
    let mut out: Vec<Value> = Vec::new();
    if cfg["engine_schedules"].as_array().is_some_and(|a| a.iter().any(|r| r.as_str() == Some(&want))) {
        out.push(json!({"where": "Engine", "what": "Starts and stops live captions"}));
    }
    for b in cfg["boards"].as_array().into_iter().flatten() {
        for (i, r) in b["rotation"]["schedule"].as_array().into_iter().flatten().enumerate() {
            if r["schedule"].as_str() == Some(&want) {
                out.push(json!({"where": "Boards", "what": format!("{}: schedule row {}", b["name"].as_str().unwrap_or(""), i + 1)}));
            }
        }
    }
    let named = schedules::find(&cfg["schedules"], sid).and_then(|s| s["name"].as_str()).unwrap_or("");
    for rule in cfg[crate::automation::KEY]["rules"].as_array().into_iter().flatten() {
        let on = &rule["trigger"];
        if on["kind"].as_str().is_some_and(|k| k.starts_with("schedule.")) && relay_core::text::same_name(on["value"].as_str().unwrap_or(""), named) {
            out.push(json!({"where": "Automation", "what": format!("Rule {}", rule["name"].as_str().unwrap_or(""))}));
        }
    }
    out
}

/// Everything that picks schedule `sid`: `[{"where": "Signage", "what": "Lobby slot"}]`, each once.
pub async fn used_by(api: &Api, cfg: &Value, sid: &str) -> Vec<Value> {
    let want = format!("{REF_PREFIX}{sid}");
    let mut out = used_here(cfg, sid);
    if let Some(host) = &api.host {
        let mut offers = host.using_all::<ScheduleUsers>(SCHEDULE_USERS_PREFIX);
        offers.sort_by(|a, b| a.0.cmp(&b.0));
        for users in join_all(offers.iter().map(|(_, offer)| (offer.0)(want.clone()))).await {
            out.extend(users);
        }
    }
    let mut seen = Vec::new();
    out.retain(|u| {
        let key = (u["where"].to_string(), u["what"].to_string());
        !seen.contains(&key) && {
            seen.push(key);
            true
        }
    });
    out
}

/// The list the page edits (`Scheduler.listing`).
pub async fn listing(api: &Api) -> Value {
    let at = now();
    let cfg = api.settings.get_value();
    let tz = schedules::clean_zone(cfg["timezone"].as_str().unwrap_or("")).to_owned();
    let mut items = Vec::new();
    let mut plan_on = false;
    let schedules = cfg["schedules"].as_array().map_or(&[][..], Vec::as_slice);
    let users = join_all(schedules.iter().map(|s| used_by(api, &cfg, s["id"].as_str().unwrap_or("")))).await;
    for (s, users) in schedules.iter().zip(users) {
        let sid = s["id"].as_str().unwrap_or("");
        let mut on = s.clone();
        on["enabled"] = Value::Bool(true);
        let (nxt, live, has_plan) = api.scheduler.with_plan(|plan| (schedules::next_window(std::slice::from_ref(&on), at, &tz, plan), schedules::is_open(s, at, &tz, plan), plan.is_some()));
        plan_on = has_plan;
        let mut item: Map<String, Value> = s.as_object().cloned().unwrap_or_default();
        let windows: Vec<Value> = s["windows"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|w| {
                let mut w = w.as_object().cloned().unwrap_or_default();
                let (summary, from, to) = (schedules::window_summary(&Value::Object(w.clone())), schedules::fmt_date(w.get("start_date").and_then(Value::as_str).unwrap_or("")), schedules::fmt_date(w.get("end_date").and_then(Value::as_str).unwrap_or("")));
                w.extend([("summary".to_owned(), json!(summary)), ("start_date_us".to_owned(), json!(from)), ("end_date_us".to_owned(), json!(to))]);
                Value::Object(w)
            })
            .collect();
        let rf = format!("{REF_PREFIX}{sid}");
        item.extend([
            ("ref".to_owned(), json!(rf)),
            ("summary".to_owned(), json!(schedules::summary(s))),
            ("windows".to_owned(), json!(windows)),
            ("expired".to_owned(), json!(schedules::is_expired(s, at, &tz))),
            ("live".to_owned(), json!(live)),
            ("next_start".to_owned(), nxt.map_or(Value::Null, |n| json!(schedules::fmt_instant(n.start, &tz)))),
            ("engine".to_owned(), json!(cfg["engine_schedules"].as_array().is_some_and(|a| a.iter().any(|r| r.as_str() == Some(&rf))))),
            ("used_by".to_owned(), json!(users)),
        ]);
        items.push(Value::Object(item));
    }
    if cfg["schedules"].as_array().is_none_or(Vec::is_empty) {
        plan_on = api.scheduler.with_plan(|plan| plan.is_some());
    }
    json!({
        "schedules": items,
        "timezone": tz,
        "timezones": US_TIMEZONES.iter().map(|(z, l)| json!({"id": z, "label": l})).collect::<Vec<_>>(),
        "plan_times": plan_on,
        "status": api.scheduler.status(),
        "cues": api.host.as_ref().map_or_else(Vec::new, Cues::all),
        "cue": cfg["engine_cue"].as_str().unwrap_or(""),
    })
}

/// `{"cue": "<id>"}`: what starts the stream early ([`crate::scheduler`]), `""` for nothing. Only a cue offered now can be newly picked.
pub async fn cue(State(api): State<Api>, conn: Ext, req: Request) -> Response {
    let who = match guard(&api, conn, req.headers(), "schedules.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let payload = match body_of(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(id) = payload["cue"].as_str() else { return detail(422, "That request is not valid.") };
    let offered = api.host.as_ref().map_or_else(Vec::new, Cues::all);
    if !id.is_empty() && !offered.iter().any(|c| c["id"] == id) {
        return detail(404, "That cue is not offered now.");
    }
    let (settings, updates) = (std::sync::Arc::clone(&api.settings), json!({"engine_cue": id}));
    if !matches!(tokio::task::spawn_blocking(move || settings.save_checked(&updates)).await, Ok(Ok(_))) {
        return detail(500, "The settings could not be saved.");
    }
    api.acc.record(&who, "schedules.change", "Changed what starts capture early", id, None).await;
    axum::Json(listing(&api).await).into_response()
}

/// Change the saved list (and the engine's picks), look again, tell the admin pages, and give the list back.
async fn save(api: &Api, change: impl FnOnce(&mut Value) -> Result<(), Response> + Send + 'static) -> Response {
    if let Err(r) = change_settings(&api.settings, change).await {
        return r;
    }
    api.scheduler.poke().await;
    api.captions.push_status();
    axum::Json(listing(api).await).into_response()
}

/// The engine's picked schedules after a save, with `sid` in or out as the payload's `engine` says (unchanged when it does not say).
fn engine_refs(cfg: &Value, sid: &str, payload: &Value) -> Vec<Value> {
    let want = format!("{REF_PREFIX}{sid}");
    let mut refs: Vec<Value> = cfg["engine_schedules"].as_array().cloned().unwrap_or_default();
    let was = refs.iter().any(|r| r.as_str() == Some(&want));
    refs.retain(|r| r.as_str() != Some(&want));
    let on = match payload.get("engine") {
        None => was,
        Some(Value::Bool(b)) => *b,
        Some(Value::Null) => false,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    };
    if on {
        refs.push(json!(want));
    }
    refs
}

pub(crate) async fn body_of(req: Request) -> Result<Value, Response> {
    let raw = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap_or_default();
    match serde_json::from_slice::<Value>(&raw) {
        Ok(v @ Value::Object(_)) => Ok(v),
        _ => Err(detail(422, "That request is not valid.")),
    }
}

fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    format!("{:08x}", std::collections::hash_map::RandomState::new().build_hasher().finish() as u32)
}

pub async fn list(State(api): State<Api>, conn: Ext, req: Request) -> Response {
    if let Err(r) = guard(&api, conn, req.headers(), "schedules.view").await {
        return r;
    }
    axum::Json(listing(&api).await).into_response()
}

pub async fn create(State(api): State<Api>, conn: Ext, req: Request) -> Response {
    let who = match guard(&api, conn, req.headers(), "schedules.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let payload = match body_of(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let mut bare = payload.clone();
    if let Some(o) = bare.as_object_mut() {
        o.remove("id");
    }
    let mut made = match schedules::validate(&bare, None, new_id) {
        Ok(v) => v,
        Err(key) => return refusal(key),
    };
    let answer = save(&api, move |cfg| {
        let mut items: Vec<Value> = cfg["schedules"].as_array().cloned().unwrap_or_default();
        while items.iter().any(|s| s["id"] == made["id"]) {
            made["id"] = json!(new_id());
        }
        let refs = engine_refs(cfg, made["id"].as_str().unwrap_or(""), &payload);
        items.push(made);
        cfg["schedules"] = Value::Array(items);
        cfg["engine_schedules"] = Value::Array(refs);
        Ok(())
    })
    .await;
    if answer.status().is_success() {
        api.acc.record(&who, "schedules.create", "Added a schedule", "", None).await;
    }
    answer
}

pub async fn update(State(api): State<Api>, Path(sid): Path<String>, conn: Ext, req: Request) -> Response {
    let who = match guard(&api, conn, req.headers(), "schedules.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let payload = match body_of(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let id = sid.clone();
    let answer = save(&api, move |cfg| {
        let mut items: Vec<Value> = cfg["schedules"].as_array().cloned().unwrap_or_default();
        let Some(at) = items.iter().position(|s| s["id"].as_str() == Some(&id)) else { return Err(detail(404, "unknown schedule")) };
        items[at] = schedules::validate(&payload, Some(&id), new_id).map_err(refusal)?;
        let refs = engine_refs(cfg, &id, &payload);
        cfg["schedules"] = Value::Array(items);
        cfg["engine_schedules"] = Value::Array(refs);
        Ok(())
    })
    .await;
    if answer.status().is_success() {
        api.acc.record(&who, "schedules.change", "Changed a schedule", &sid, None).await;
    }
    answer
}

/// `{"enabled": false}`: turn one schedule on or off and change nothing else about it (the `schedules.enable` command, #324).
pub async fn enabled(State(api): State<Api>, Path(sid): Path<String>, conn: Ext, req: Request) -> Response {
    let who = match guard(&api, conn, req.headers(), "schedules.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let payload = match body_of(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(on) = payload["enabled"].as_bool() else { return detail(422, "That request is not valid.") };
    let id = sid.clone();
    let answer = save(&api, move |cfg| {
        let found = cfg["schedules"].as_array_mut().into_iter().flatten().find(|s| s["id"].as_str() == Some(&id));
        let Some(schedule) = found else { return Err(detail(404, "unknown schedule")) };
        schedule["enabled"] = Value::Bool(on);
        Ok(())
    })
    .await;
    if answer.status().is_success() {
        api.acc.record(&who, "schedules.change", if on { "Turned a schedule on" } else { "Turned a schedule off" }, &sid, None).await;
    }
    answer
}

pub async fn remove(State(api): State<Api>, Path(sid): Path<String>, conn: Ext, req: Request) -> Response {
    let who = match guard(&api, conn, req.headers(), "schedules.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let cfg = api.settings.get_value();
    if !cfg["schedules"].as_array().into_iter().flatten().any(|s| s["id"].as_str() == Some(&sid)) {
        return detail(404, "unknown schedule");
    }
    // A schedule something still picks is not deleted out from under it: the page lists where it is used.
    let users = used_by(&api, &cfg, &sid).await;
    if !users.is_empty() {
        return in_use(&users);
    }
    let id = sid.clone();
    let answer = save(&api, move |cfg| {
        // The modules were asked above; core's own picks are looked at again, as one step with the delete.
        let users = used_here(cfg, &id);
        if !users.is_empty() {
            return Err(in_use(&users));
        }
        let items: Vec<Value> = cfg["schedules"].as_array().cloned().unwrap_or_default();
        let kept: Vec<Value> = items.into_iter().filter(|s| s["id"].as_str() != Some(&id)).collect();
        cfg["schedules"] = Value::Array(kept);
        Ok(())
    })
    .await;
    if answer.status().is_success() {
        api.acc.record(&who, "schedules.delete", "Deleted a schedule", &sid, None).await;
    }
    answer
}

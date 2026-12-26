//! YouTube admin routes (`routes.py`, #252, #411; the account's routes are `relay_core::oauth`). Mounted by the registry, so each answers 404 while the
//! module is off.

use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::{json, Value};

use crate::expected::Encoders;
use crate::schedule::{Cand, Planner, NO_PC};
use crate::service::Service;
use crate::settings::{clean_expected, clean_links, clean_schedule, clean_settings, is_pid, is_rid};
use crate::web::{error, object};
use crate::KEY;

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub service: Arc<Service>,
    pub planner: Arc<Planner>,
}

/// Change the settings as they are saved now, as one step.
fn change<T>(host: &Host, with: impl FnOnce(&mut Value) -> Result<T, Response>) -> Result<T, Response> {
    host.update_settings(KEY, with).unwrap_or_else(|_| Err(error(500, "The settings could not be saved.")))
}

// ---------------------------------------------------------------- live status
/// The live status with the expected stream (#1224) and, for whoever may choose it, what it can be chosen from.
async fn page(c: &Ctx, parts: &Parts) -> Value {
    let encoders = Encoders::for_caller(&c.host, parts).await;
    let mut out = c.service.snapshot();
    out["expected"] = c.service.expected(crate::now(), &encoders);
    if c.host.caller(parts).await.is_some_and(|who| who.can("youtube.manage")) {
        let choice = c.service.choice();
        out["choose"] = json!({"id": choice.id, "title": choice.title, "start": choice.start, "encoder": choice.encoder,
            "streams": c.planner.choices().iter().map(Cand::to_json).collect::<Vec<_>>(),
            "encoders": encoders.shown.iter().map(|e| json!({"id": e.id, "name": e.name})).collect::<Vec<_>>()});
    }
    out
}

/// Read the channel's upcoming streams, to choose the expected one from (1 unit of quota).
async fn expected_list(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    if let Some(why) = not_asked(&c) {
        return why;
    }
    if let Err(e) = c.planner.read_choices().await {
        return error(400, e.words());
    }
    Json(page(&c, &parts).await).into_response()
}

/// The stream that is expected to go live, and the encoder paired with it. An empty id ends the check. Only streams Relay read from the channel, and
/// encoders it knows, are taken; the title and the start time come from YouTube, not from the browser.
async fn expected_save(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let encoders = Encoders::for_caller(&c.host, &parts).await;
    let streams = c.planner.choices();
    let saved = change(&c.host, |raw| {
        let cur = clean_expected(&raw["expected"]);
        let mut new = cur.clone();
        if let Some(id) = payload.get("id").filter(|id| **id != cur["id"]) {
            if *id == json!("") {
                new = json!({});
            } else {
                let Some(b) = streams.iter().find(|b| *id == json!(b.id)) else { return Err(error(400, "Choose one of the streams in the list.")) };
                new["id"] = json!(b.id);
                new["title"] = json!(b.title);
                new["start"] = json!(b.start);
            }
        }
        if let Some(encoder) = payload.get("encoder").filter(|e| **e != cur["encoder"]) {
            if *encoder != json!("") && !encoders.shown.iter().any(|e| *encoder == json!(e.id)) {
                return Err(error(400, "Choose one of the encoders in the list."));
            }
            new["encoder"] = encoder.clone();
        }
        let new = clean_expected(&new);
        raw["expected"] = new.clone();
        Ok((cur, new))
    });
    let (cur, new) = match saved {
        Ok(both) => both,
        Err(r) => return r,
    };
    if new != cur {
        let what = if new["id"] == json!("") { "Stopped checking for an expected YouTube stream" } else { "Chose the YouTube stream to check for" };
        c.host.note(&parts, "youtube.expected", what, new["title"].as_str().unwrap_or(""), Some(json!({"video": new["id"], "encoder": new["encoder"]}))).await;
    }
    if new["id"] != cur["id"] {
        c.service.look_up_choice().await;
    }
    Json(page(&c, &parts).await).into_response()
}

async fn admin_state(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let mut out = page(&c, &parts).await;
    out["account"] = c.service.account.status_for(&parts, "youtube.manage").await;
    Json(out).into_response()
}

/// How often to check, and the church's own Google app (bring your own). A blank secret keeps the saved one; `clear_client` removes both. Changing the app
/// does not change an account already connected.
async fn admin_settings(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let saved = change(&c.host, |raw| {
        let cur = clean_settings(raw);
        let mut new = cur.clone();
        for k in ["live_s", "idle_s"] {
            if let Some(v) = payload.get(k) {
                new[k] = v.clone();
            }
        }
        if payload["clear_client"] == json!(true) {
            new["client_id"] = json!("");
            new["client_secret"] = json!("");
        } else {
            if let Some(id) = payload["client_id"].as_str() {
                new["client_id"] = json!(id);
            }
            if let Some(secret) = payload["client_secret"].as_str().filter(|s| !s.trim().is_empty()) {
                new["client_secret"] = json!(secret);
            }
        }
        let new = clean_settings(&new);
        if new["client_id"].as_str().is_some_and(|id| !id.is_empty() && !id.ends_with(".apps.googleusercontent.com")) {
            return Err(error(400, "That is not a Google client ID: it ends in .apps.googleusercontent.com."));
        }
        for k in ["client_id", "client_secret", "live_s", "idle_s"] {
            raw[k] = new[k].clone();
        }
        Ok((cur, new))
    });
    let (cur, new) = match saved {
        Ok(both) => both,
        Err(r) => return r,
    };
    if (&new["client_id"], &new["client_secret"]) != (&cur["client_id"], &cur["client_secret"]) {
        let own = new["client_id"].as_str().is_some_and(|id| !id.is_empty());
        c.host.note(&parts, "youtube.client", "Changed the Google app YouTube signs in with", "", Some(json!({"own_app": own}))).await;
        c.service.clear_wait();
    }
    c.service.poke();
    Json(page(&c, &parts).await).into_response()
}

/// While YouTube said to wait, Check now says why it asked nothing.
fn not_asked(c: &Ctx) -> Option<Response> {
    c.service.waiting(crate::now()).map(|why| error(429, &format!("Relay did not ask YouTube. {why}")))
}

/// Check now (costs quota, so only for the people who set it up).
async fn admin_check(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    if let Some(why) = not_asked(&c) {
        return why;
    }
    c.service.check_now().await;
    Json(page(&c, &parts).await).into_response()
}

// ---------------------------------------------------------------- scheduled streams and Publishing links (#411)
async fn schedule_state(State(c): State<Ctx>) -> Response {
    Json(c.planner.snapshot()).into_response()
}

/// The schedule's settings: on, privacy, stream key, title, days ahead, plan service types and weekly rules.
async fn schedule_save(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let saved = change(&c.host, |raw| {
        let cur = clean_schedule(&raw["schedule"]);
        // days_from stays the stored one: the page always sends days counted from Sunday.
        let mut merged_in = cur.clone();
        for (k, v) in payload.as_object().into_iter().flatten() {
            if k != "days_from" && cur.get(k).is_some() {
                merged_in[k] = v.clone();
            }
        }
        let new = clean_schedule(&merged_in);
        raw["schedule"] = new.clone();
        Ok((cur, new))
    });
    let (cur, new) = match saved {
        Ok(both) => both,
        Err(r) => return r,
    };
    if new["on"] != cur["on"] {
        let word = if new["on"] == json!(true) { "on" } else { "off" };
        c.host.note(&parts, "youtube.schedule", &format!("Turned scheduled YouTube streams {word}"), "", None).await;
    } else if new != cur {
        c.host.note(&parts, "youtube.schedule", "Changed the YouTube stream schedule", "", None).await;
    }
    c.planner.poke();
    Json(c.planner.snapshot()).into_response()
}

/// Check now: list upcoming broadcasts, create any that are due, and send changed links.
async fn schedule_check(State(c): State<Ctx>) -> Response {
    if let Some(why) = not_asked(&c) {
        return why;
    }
    c.planner.run(true, true).await;
    Json(c.planner.snapshot()).into_response()
}

/// The channel's stream keys, to bind new broadcasts to (1 unit of quota).
async fn stream_keys(State(c): State<Ctx>) -> Response {
    match c.planner.list_streams().await {
        Ok(streams) => Json(json!({"streams": streams})).into_response(),
        Err(e) => error(400, e.words()),
    }
}

/// Planning Center's Publishing channels, and the service types Relay follows (for scheduling from plans).
async fn publishing_channels(State(c): State<Ctx>) -> Response {
    let Some(pc) = c.planner.plans() else { return error(409, NO_PC) };
    let channels = match pc.0.channels().await {
        Ok(v) => v,
        Err(e) => return error(502, &e),
    };
    let followed: Vec<String> = c.host.settings("planning_center").map_or_default(|p| p["service_types"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_owned)).collect());
    let types: Vec<Value> = match pc.0.service_types().await {
        Ok(v) => v.as_array().into_iter().flatten().filter(|t| t["id"].as_str().is_some_and(|i| followed.iter().any(|f| f == i))).cloned().collect(),
        // An empty list would read as "nothing followed", and saving the schedule would forget what was.
        Err(e) => return error(502, &e),
    };
    Json(json!({"channels": channels, "service_types": types})).into_response()
}

async fn publishing_episodes(State(c): State<Ctx>, Path(channel_id): Path<String>) -> Response {
    if !is_pid(&channel_id) {
        return error(404, "That is not a Planning Center channel.");
    }
    let Some(pc) = c.planner.plans() else { return error(409, NO_PC) };
    match pc.0.episodes(channel_id).await {
        Ok(episodes) => Json(json!({"episodes": episodes})).into_response(),
        Err(e) => error(502, &e),
    }
}

/// The episodes Relay keeps the stream link in. What was last sent is kept for links that stay.
async fn links_save(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let saved = change(&c.host, |stored| {
        let old = clean_links(&stored["links"]);
        let mut raw: Vec<Value> = payload["links"].as_array().cloned().unwrap_or_default();
        for r in &mut raw {
            let Some(obj) = r.as_object_mut() else { continue };
            let prev = obj.get("id").and_then(Value::as_str).and_then(|id| old.as_array().into_iter().flatten().find(|x| x["id"] == id));
            let (pushed, at) = match prev {
                Some(p) if obj.get("episode_id") == Some(&p["episode_id"]) && obj.get("match") == Some(&p["match"]) && obj.get("video") == Some(&p["video"]) => (p["pushed"].clone(), p["pushed_at"].clone()),
                _ => (json!(""), json!(0.0)),
            };
            obj.insert("pushed".into(), pushed);
            obj.insert("pushed_at".into(), at);
        }
        let links = clean_links(&Value::Array(raw));
        stored["links"] = links.clone();
        Ok(links)
    });
    let links = match saved {
        Ok(links) => links,
        Err(r) => return r,
    };
    let episodes: Vec<Value> = links.as_array().into_iter().flatten().map(|x| x["episode"].clone()).collect();
    c.host.note(&parts, "youtube.links", "Changed which Planning Center episodes get the YouTube link", "", Some(json!({"episodes": episodes}))).await;
    c.planner.poke();
    Json(c.planner.snapshot()).into_response()
}

/// Send the link's broadcast to its episode now, even if it was sent already.
async fn link_send(State(c): State<Ctx>, Path(link_id): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    if !is_rid(&link_id) {
        return error(404, "That link is gone. Reload the page.");
    }
    let out = c.planner.push(&link_id, true).await;
    if out["ok"] != json!(true) {
        return error(409, out["error"].as_str().unwrap_or(""));
    }
    let episode = c.planner.stored().links.iter().find(|x| x["id"] == link_id.as_str()).map_or_default(|x| x["episode"].as_str().unwrap_or("").to_owned());
    c.host.note(&parts, "youtube.send", "Sent the YouTube link to Planning Center", &episode, Some(json!({"video": out["video"]}))).await;
    let mut body = c.planner.snapshot();
    body["sent"] = out;
    Json(body).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "youtube.view", r);
    let manage = |r| gate(&h, "youtube.manage", r);
    let publish = |r| gate(&h, "youtube.publish", r);
    // The account's status, Connect, Cancel and Disconnect are core's (#1130).
    let account = relay_core::oauth::routes(Arc::clone(&c.service.account), "/api/admin/youtube/account", "youtube.view", "youtube.manage");
    Router::new()
        .route("/api/admin/youtube", view(get(admin_state)))
        .route("/api/admin/youtube/settings", manage(put(admin_settings)))
        .route("/api/admin/youtube/check", manage(post(admin_check)))
        .route("/api/admin/youtube/expected", manage(put(expected_save)))
        .route("/api/admin/youtube/expected/list", manage(post(expected_list)))
        .route("/api/admin/youtube/schedule", view(get(schedule_state)).merge(manage(put(schedule_save))))
        .route("/api/admin/youtube/schedule/check", manage(post(schedule_check)))
        .route("/api/admin/youtube/streams", manage(get(stream_keys)))
        .route("/api/admin/youtube/publishing", manage(get(publishing_channels)))
        .route("/api/admin/youtube/publishing/{channel_id}/episodes", manage(get(publishing_episodes)))
        .route("/api/admin/youtube/links", manage(put(links_save)))
        .route("/api/admin/youtube/links/{link_id}/send", publish(post(link_send)))
        .with_state(c)
        .merge(account)
}

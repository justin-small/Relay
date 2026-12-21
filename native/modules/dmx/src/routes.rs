//! The admin routes. Mounted by the registry, so each answers 404 while the module is off.

use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use relay_core::gate::{gate, gate_in, Buildings};
use relay_core::Host;
use serde_json::{json, Value};

use crate::service::Service;
use crate::settings::{name, poll_target, send_to, universe_of, MAX_POLL_TARGETS, MAX_UNIVERSES};
use crate::web::{detail, object};

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub service: Arc<Service>,
}

async fn state(State(c): State<Ctx>) -> Response {
    Json(c.service.snapshot()).into_response()
}

/// Why the settings as typed cannot be kept, rather than quietly dropping part of them.
fn problem(payload: &Value) -> Option<&'static str> {
    if let Some(list) = payload.get("universes") {
        let Some(list) = list.as_array() else { return Some("The universes are not valid.") };
        if list.len() > MAX_UNIVERSES {
            return Some("There is room for 16 universes.");
        }
        if list.iter().any(|u| universe_of(u).is_none()) {
            return Some("An Art-Net universe is 0 to 32767, and an sACN universe is 1 to 63999.");
        }
    }
    if payload.get("send_to").is_some_and(|v| v.as_str().and_then(send_to).is_none()) {
        return Some("Send to an IPv4 address such as 10.0.0.20, or leave it empty.");
    }
    if let Some(list) = payload.get("poll_targets") {
        let Some(list) = list.as_array() else { return Some("The addresses to poll are not valid.") };
        if list.len() > MAX_POLL_TARGETS {
            return Some("There is room for 16 addresses to poll.");
        }
        if list.iter().any(|t| t.as_str().and_then(poll_target).is_none()) {
            return Some("Poll an IPv4 address such as 10.0.0.20.");
        }
    }
    if payload.get("priority").is_some_and(|v| !v.as_i64().is_some_and(|p| (1..=200).contains(&p))) {
        return Some("The sACN priority is 1 to 200.");
    }
    None
}

async fn save(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    if let Some(why) = problem(&payload) {
        return detail(400, why);
    }
    let saved = c.service.change(|settings| {
        for key in ["universes", "priority", "send_to", "poll_targets", "house", "alert_button"] {
            if let Some(v) = payload.get(key) {
                settings[key] = v.clone();
            }
        }
        Ok(())
    });
    if let Err(why) = saved {
        return detail(500, why);
    }
    c.service.restart();
    c.host.note(&parts, "dmx.settings", "Changed the DMX universes and playback", "", None).await;
    Json(c.service.snapshot()).into_response()
}

/// Poll for Art-Net nodes and answer with what replied.
async fn discover(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    if let Err(why) = c.service.discover().await {
        return detail(409, why);
    }
    c.host.note(&parts, "dmx.discover", "Looked for Art-Net nodes", "", None).await;
    Json(c.service.snapshot()).into_response()
}

async fn capture(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let label = name(payload.get("name"));
    if label.is_empty() {
        return detail(400, "Name the snapshot.");
    }
    match c.service.capture(&label) {
        Ok(made) => {
            c.host.note(&parts, "dmx.capture", "Captured a DMX snapshot", &label, None).await;
            Json(made).into_response()
        }
        Err(why) => detail(400, why),
    }
}

async fn remove(State(c): State<Ctx>, Path(id): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    const GONE: &str = "That snapshot no longer exists.";
    let mut name = String::new();
    let removed = c.service.change(|settings| {
        let list = settings["snapshots"].as_array_mut().ok_or(GONE)?;
        let at = list.iter().position(|s| s["id"] == id.as_str()).ok_or(GONE)?;
        list.remove(at)["name"].as_str().unwrap_or("").clone_into(&mut name);
        Ok(())
    });
    if let Err(why) = removed {
        return detail(if why == GONE { 404 } else { 500 }, why);
    }
    c.host.note(&parts, "dmx.delete", "Deleted a DMX snapshot", &name, None).await;
    Json(c.service.snapshot()).into_response()
}

/// Recall a look and record who did.
pub async fn recall_as(c: &Ctx, parts: Option<&Parts>, what: &str) -> Result<String, &'static str> {
    let label = c.service.recall(what).await?;
    if let Some(parts) = parts {
        c.host.note(parts, "dmx.recall", "Sent a DMX look", &label, None).await;
    }
    Ok(label)
}

/// Stop sending and record who did.
pub async fn release_as(c: &Ctx, parts: Option<&Parts>) {
    if c.service.release().await {
        if let Some(parts) = parts {
            c.host.note(parts, "dmx.release", "Released DMX back to the console", "", None).await;
        }
    }
}

async fn recall(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    if payload["confirm"] != json!(true) {
        return detail(400, "Confirm first: this takes over the lights.");
    }
    match recall_as(&c, Some(&parts), payload["what"].as_str().unwrap_or("")).await {
        Ok(_) => Json(c.service.snapshot()).into_response(),
        Err(why) => detail(409, why),
    }
}

async fn release(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    release_as(&c, Some(&parts)).await;
    Json(c.service.snapshot()).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "dmx.view", r);
    let control = |r| gate(&h, "dmx.control", r);
    // Recalling or releasing a look takes a role in the building of every universe it touches (#1024).
    let (recalled, released) = (c.clone(), c.clone());
    let of_recall: Buildings = Arc::new(move |asked| recalled.service.buildings_of(Some(asked.body.get("what")?.as_str()?)));
    let of_release: Buildings = Arc::new(move |_| released.service.buildings_of(None));
    let manage = |r| gate(&h, "dmx.manage", r);
    Router::new()
        .route("/api/admin/dmx", view(get(state)))
        .route("/api/admin/dmx/settings", manage(put(save)))
        .route("/api/admin/dmx/discover", manage(post(discover)))
        .route("/api/admin/dmx/snapshots", control(post(capture)))
        .route("/api/admin/dmx/snapshots/{id}", manage(delete(remove)))
        .route("/api/admin/dmx/recall", gate_in(&h, "dmx.control", of_recall, post(recall)))
        .route("/api/admin/dmx/release", gate_in(&h, "dmx.control", of_release, post(release)))
        .with_state(c)
}

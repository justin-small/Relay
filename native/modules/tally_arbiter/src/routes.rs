//! The admin routes (`routes.py`). Mounted by the registry, so each answers 404 while the module is off.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::json;

use crate::service::Service;
use crate::settings::{clean_settings, device_ok, strip, DEFAULT_PORT, MAX_PIN};
use crate::web::object;
use crate::KEY;

const NOT_SAVED: &str = "The settings could not be saved.";

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub service: Arc<Service>,
}

/// `{"error": text}`: what the admin page's script reads (this module's Python answered with that, not FastAPI's `detail`).
fn error(text: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error": text}))).into_response()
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
    let host = payload.get("host").cloned().unwrap_or_else(|| json!(""));
    let Some(host) = host.as_str() else { return error("Enter Tally Arbiter's address.") };
    let s = clean_settings(&json!({"host": host, "port": payload.get("port").cloned().unwrap_or_else(|| json!(DEFAULT_PORT))}));
    if !strip(host).is_empty() && s["host"] == json!("") {
        return error("That is not an address: use the computer's IP address or name.");
    }
    // The pinned cameras stay: at another server their devices are not listed, and the page says so.
    let saved = c.host.update_settings(KEY, |stored| {
        stored["host"] = s["host"].clone();
        stored["port"] = s["port"].clone();
        *stored = clean_settings(stored);
        Ok::<(), ()>(())
    });
    if !matches!(saved, Ok(Ok(()))) {
        return error(NOT_SAVED);
    }
    c.service.restart().await;
    let target = s["host"].as_str().filter(|h| !h.is_empty()).unwrap_or("(none)");
    c.host.note(&parts, "tally_arbiter.settings", "Changed Tally Arbiter's address", target, None).await;
    Json(c.service.snapshot()).into_response()
}

/// Fix a camera number to a device, or let it follow the list again: `{"n": 2, "device": "<id>"}`, with an empty `device` to unpin.
async fn admin_pin(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(n) = payload["n"].as_u64().filter(|n| (1..=MAX_PIN).contains(n)) else { return error("Enter a camera number from 1 to 64.") };
    let Some(device) = payload["device"].as_str() else { return error("Choose a device.") };
    // Only a device the server lists now, so a pin is never a guess.
    let listed = c.service.snapshot()["devices"].as_array().and_then(|all| all.iter().find(|d| d["id"] == device && device_ok(device)).cloned());
    if !device.is_empty() && listed.is_none() {
        return error("Tally Arbiter does not list that device now.");
    }
    let saved = c.host.update_settings(KEY, |stored| {
        let mut next = clean_settings(stored);
        let mut pins = next["pins"].as_array().cloned().unwrap_or_default();
        pins.retain(|p| p["n"] != n);
        if let Some(d) = &listed {
            pins.push(json!({"n": n, "device": device, "name": d["name"]}));
        }
        next["pins"] = json!(pins);
        *stored = clean_settings(&next);
        Ok::<(), ()>(())
    });
    if !matches!(saved, Ok(Ok(()))) {
        return error(NOT_SAVED);
    }
    c.service.publish();
    let what = if listed.is_some() { "Pinned a camera number to a Tally Arbiter device" } else { "Unpinned a camera number" };
    let target = listed.as_ref().map_or_else(|| format!("Camera {n}"), |d| format!("Camera {n}: {}", d["name"].as_str().unwrap_or("")));
    c.host.note(&parts, "tally_arbiter.pin", what, &target, None).await;
    Json(c.service.snapshot()).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "tally_arbiter.view", r);
    let manage = |r| gate(&h, "tally_arbiter.manage", r);
    Router::new()
        .route("/api/admin/tally-arbiter", view(get(admin_state)))
        .route("/api/admin/tally-arbiter/settings", manage(put(admin_settings)))
        .route("/api/admin/tally-arbiter/pins", manage(put(admin_pin)))
        .with_state(c)
}

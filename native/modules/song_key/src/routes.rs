//! The admin routes. Mounted by the registry, so each answers 404 while the module is off.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use http_body_util::BodyExt;
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::{json, Value};

use crate::service::Service;
use crate::{key, KEY};

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub service: Arc<Service>,
}

const MAX_BODY: usize = 8 * 1024;

fn error(status: StatusCode, text: &str) -> Response {
    (status, Json(json!({"detail": text}))).into_response()
}

async fn object(body: Body) -> Result<Value, Response> {
    let bytes = http_body_util::Limited::new(body, MAX_BODY).collect().await.map_err(|_| error(StatusCode::PAYLOAD_TOO_LARGE, "That request is too large."))?.to_bytes();
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(v @ Value::Object(_)) => Ok(v),
        _ => Err(error(StatusCode::UNPROCESSABLE_ENTITY, "That request is not valid.")),
    }
}

async fn page(c: &Ctx) -> Response {
    let mut out = c.service.snapshot();
    out["midi_ports"] = json!(c.service.midi_ports().await);
    Json(out).into_response()
}

async fn admin_state(State(c): State<Ctx>) -> Response {
    page(&c).await
}

async fn admin_settings(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let cleaned = crate::settings::clean(&payload);
    // A mistyped host is cleaned to blank, which would switch that output off without saying so.
    if ["osc_host", "rtp_host"].iter().any(|k| payload[*k].as_str().is_some_and(|h| !h.trim().is_empty()) && cleaned[*k] == "") {
        return error(StatusCode::BAD_REQUEST, "Enter a host name or address only, such as 10.0.0.5.");
    }
    if c.host.replace_settings(KEY, &cleaned).is_err() {
        return error(StatusCode::BAD_REQUEST, "The settings could not be saved.");
    }
    c.service.restart();
    c.host.note(&parts, "song_key.settings", "Changed where song keys are sent", "", None).await;
    page(&c).await
}

/// Send a typed key, or the last one again when none is typed.
async fn admin_send(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let typed = payload["key"].as_str().unwrap_or("").trim();
    let key = if typed.is_empty() { c.service.last_key() } else { key::parse(typed) };
    let Some(key) = key else {
        return error(StatusCode::BAD_REQUEST, "Enter a key such as G, Bb or F#m.");
    };
    c.service.send(&key, "", "Sent by hand").await;
    c.host.note(&parts, "song_key.send", "Sent a song key", &key.name, None).await;
    page(&c).await
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    Router::new()
        .route("/api/admin/song-key", gate(&h, "song_key.view", get(admin_state)))
        .route("/api/admin/song-key/settings", gate(&h, "song_key.manage", put(admin_settings)))
        .route("/api/admin/song-key/send", gate(&h, "song_key.control", post(admin_send)))
        .with_state(c)
}

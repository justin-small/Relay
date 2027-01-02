//! The admin page's routes and the panel's press. Mounted by the registry, so each answers 404 while the module is off.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use http_body_util::{BodyExt, Limited};
use relay_core::caps::OFFERED_CHANGED;
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::{json, Value};

use crate::press::{Presser, BODY_MAX_BYTES};
use crate::{settings, KEY};

/// The most a settings save may send.
const SAVE_MAX_BYTES: usize = 32 * 1024;

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub presser: Arc<Presser>,
}

/// `{"detail": text}`: what the admin page's script reads.
fn detail(status: u16, text: &str) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST), Json(json!({"detail": text}))).into_response()
}

/// The body as a JSON object of at most `max` bytes.
async fn object(body: Body, max: usize) -> Result<Value, Response> {
    let Ok(read) = Limited::new(body, max).collect().await else { return Err(detail(413, "request too large")) };
    match serde_json::from_slice::<Value>(&read.to_bytes()) {
        Ok(v @ Value::Object(_)) => Ok(v),
        _ => Err(detail(400, "body must be a JSON object")),
    }
}

fn page(c: &Ctx) -> Value {
    let mut out = c.presser.settings();
    out["last_error"] = json!(c.presser.last_error());
    out
}

async fn admin_get(State(c): State<Ctx>) -> Response {
    Json(page(&c)).into_response()
}

async fn admin_save(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body, SAVE_MAX_BYTES).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let clean = match settings::validate(&payload) {
        Ok(v) => v,
        Err(why) => return detail(400, why),
    };
    if c.host.replace_settings(KEY, &clean).is_err() {
        return detail(500, "The settings could not be saved.");
    }
    c.host.announce(OFFERED_CHANGED, "");
    let count = clean["buttons"].as_array().map_or(0, Vec::len);
    c.host.note(&parts, "button_surface.change", "Changed the panel buttons", "", Some(json!({"buttons": count}))).await;
    Json(page(&c)).into_response()
}

async fn admin_press(State(c): State<Ctx>, Path(button): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let result = c.presser.send(&button, "Relay admin").await;
    let ok = result.is_ok();
    // The summary is all the timeline keeps, so it says how the press went. Accepted is all that is known, not that anything moved.
    let (detail, outcome) = match result.map_err(|r| r.0) {
        Ok(()) => ("Pressed.", "the request was accepted"),
        Err("unknown_button") => ("Save the button first.", "there is no such button"),
        Err("refused") => ("It answered with an error.", "it answered with an error"),
        Err(_) => ("It did not answer.", "it did not answer"),
    };
    c.host.note(&parts, "button_surface.press", &format!("Pressed a panel button from the admin page: {outcome}"), "", Some(json!({"ok": ok}))).await;
    Json(json!({"ok": ok, "detail": detail})).into_response()
}

async fn panel_press(State(c): State<Ctx>, Path((panel, button)): Path<(String, String)>, req: Request) -> Response {
    if !c.presser.knows_panel(&panel) {
        return detail(404, "unknown panel");
    }
    let body = match object(req.into_body(), BODY_MAX_BYTES).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let (status, answer) = Presser::answer(c.presser.press(&panel, &button, &body).await);
    (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), Json(answer)).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "button_surface.view", r);
    let manage = |r| gate(&h, "button_surface.manage", r);
    let base = "/api/admin/button-surface";
    Router::new()
        .route(base, view(get(admin_get)).merge(manage(post(admin_save))))
        .route(&format!("{base}/press/{{button}}"), manage(post(admin_press)))
        .route("/api/panels/{panel}/buttons/{button}", post(panel_press))
        .with_state(c)
}

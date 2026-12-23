//! The admin routes (`routes.py`). Mounted by the registry, so each answers 404 while the module is off.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::{json, Value};

use crate::service::Service;
use crate::settings::{clean_settings, strip};
use crate::web::object;
use crate::KEY;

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
    let group = payload.get("group").cloned().unwrap_or_else(|| json!(""));
    let Some(group) = group.as_str() else { return error("Enter a multicast address such as 239.1.1.1, or leave it empty.") };
    if payload.get("port").is_some_and(|p| !p.as_i64().is_some_and(|p| (1..=65535).contains(&p))) {
        return error("Enter a port from 1 to 65535.");
    }
    let s = clean_settings(&payload);
    if !strip(group).is_empty() && s["group"] == json!("") {
        return error("That is not a multicast address. Use one from 224.0.0.0 to 239.255.255.255, or leave it empty to listen for plain UDP.");
    }
    if c.host.replace_settings(KEY, &s).is_err() {
        return error("The settings could not be saved.");
    }
    c.service.restart();
    let group = s["group"].as_str().filter(|g| !g.is_empty()).unwrap_or("UDP");
    let target = format!("{group}:{}", s["port"].as_i64().unwrap_or(0));
    c.host.note(&parts, "open_sound_meter.settings", "Changed where Open Sound Meter is heard", &target, None).await;
    Json::<Value>(c.service.snapshot()).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "open_sound_meter.view", r);
    let manage = |r| gate(&h, "open_sound_meter.manage", r);
    Router::new().route("/api/admin/open-sound-meter", view(get(admin_state))).route("/api/admin/open-sound-meter/settings", manage(put(admin_settings))).with_state(c)
}

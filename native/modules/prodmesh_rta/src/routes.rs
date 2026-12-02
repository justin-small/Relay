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
    let url = payload.get("url").cloned().unwrap_or_else(|| json!(""));
    let s = clean_settings(&payload);
    let refused = match url.as_str() {
        Some(u) => !strip(u).is_empty() && s["url"] == json!(""),
        None => true,
    };
    if refused {
        return error("Enter the analyser's address as ws://host:port/path (or wss://).");
    }
    if c.host.replace_settings(KEY, &s).is_err() {
        return error("The settings could not be saved.");
    }
    c.service.restart().await;
    let target = s["url"].as_str().filter(|u| !u.is_empty()).unwrap_or("(none)");
    c.host.note(&parts, "prodmesh_rta.settings", "Changed the ProdMesh analyser's address", target, None).await;
    Json(c.service.snapshot()).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "prodmesh_rta.view", r);
    let manage = |r| gate(&h, "prodmesh_rta.manage", r);
    Router::new().route("/api/admin/prodmesh-rta", view(get(admin_state))).route("/api/admin/prodmesh-rta/settings", manage(put(admin_settings))).with_state(c)
}

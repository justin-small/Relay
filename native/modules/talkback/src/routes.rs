//! The admin routes (`routes.py`). Mounted by the registry, so each answers 404 while the module is off.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::{json, Value};

use crate::service::{Refused, Service};
use crate::settings::clean_settings;
use crate::web::object;
use crate::KEY;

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

async fn admin_state(State(c): State<Ctx>) -> Response {
    Json(c.service.snapshot()).into_response()
}

async fn admin_settings(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let s = clean_settings(&payload);
    let asked = match payload.get("backend") {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::String(b)) => !b.is_empty(),
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(Value::Bool(true)) => true,
    };
    if asked && s["backend"] == json!("") {
        return error(StatusCode::BAD_REQUEST, "Pick a transcription backend from the list.", None);
    }
    if c.host.replace_settings(KEY, &s).is_err() {
        return error(StatusCode::BAD_REQUEST, "The settings could not be saved.", None);
    }
    if c.service.running() {
        if let Err(r) = c.service.restart().await {
            return refused(&r, false);
        }
    }
    let target = match s["lane"].as_i64().unwrap_or(0) {
        0 => "no lane".to_owned(),
        n => format!("lane {n}"),
    };
    c.host.note(&parts, "talkback.settings", "Changed the talkback settings", &target, None).await;
    Json(c.service.snapshot()).into_response()
}

async fn run(c: Ctx, req: Request, action: &'static str, what: &'static str) -> Response {
    let (parts, _) = req.into_parts();
    let done = match action {
        "start" => c.service.start().await.map(|_| ()),
        "stop" => {
            c.service.stop().await;
            Ok(())
        }
        _ => c.service.restart().await.map(|_| ()),
    };
    if let Err(r) = done {
        return refused(&r, true);
    }
    c.host.note(&parts, &format!("talkback.{action}"), what, "", None).await;
    Json(c.service.snapshot()).into_response()
}

async fn admin_start(State(c): State<Ctx>, req: Request) -> Response {
    run(c, req, "start", "Started talkback transcription").await
}

async fn admin_stop(State(c): State<Ctx>, req: Request) -> Response {
    run(c, req, "stop", "Stopped talkback transcription").await
}

async fn admin_restart(State(c): State<Ctx>, req: Request) -> Response {
    run(c, req, "restart", "Restarted talkback transcription").await
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "talkback.view", r);
    let control = |r| gate(&h, "talkback.control", r);
    let manage = |r| gate(&h, "talkback.manage", r);
    Router::new()
        .route("/api/admin/talkback", view(get(admin_state)))
        .route("/api/admin/talkback/settings", manage(put(admin_settings)))
        .route("/api/admin/talkback/start", control(post(admin_start)))
        .route("/api/admin/talkback/stop", control(post(admin_stop)))
        .route("/api/admin/talkback/restart", control(post(admin_restart)))
        .with_state(c)
}

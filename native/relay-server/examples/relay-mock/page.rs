//! The control page: every fake, what to enter in Relay, what it holds now, and buttons to change it.

use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::device::Device;

type Devices = Arc<Vec<Device>>;

const PAGE: &str = include_str!("page.html");

pub fn router(devices: Devices) -> Router {
    Router::new()
        .route("/", get(|| async { Html(PAGE) }))
        .route("/state", get(state))
        .route("/act/{device}/{action}", post(act))
        .layer(middleware::from_fn(local_only))
        .with_state(devices)
}

/// Only a browser that typed this computer's own address: a site that points its name at 127.0.0.1 is turned away.
async fn local_only(req: Request, next: Next) -> Response {
    let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    if matches!(name, "127.0.0.1" | "localhost") {
        next.run(req).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    }
}

async fn state(State(devices): State<Devices>) -> Json<Value> {
    Json(Value::Array(devices.iter().map(Device::describe).collect()))
}

/// A JSON body, so another site's page cannot send one without a preflight this server never answers.
async fn act(State(devices): State<Devices>, Path((device, action)): Path<(String, String)>, Json(body): Json<Value>) -> Response {
    let Some(found) = devices.iter().find(|d| d.id == device) else {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "There is no such device."}))).into_response();
    };
    match found.act(&action, body["value"].as_str().unwrap_or("")) {
        Ok(()) => Json(json!({})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

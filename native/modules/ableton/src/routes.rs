//! The admin routes; each answers 404 while the module is off.

use std::sync::Arc;

use axum::extract::State;
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use relay_core::gate::gate;
use serde_json::{json, Value};

use crate::service::Service;
use crate::{settings, KEY};

fn refuse(text: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"detail": text}))).into_response()
}

async fn view(State(s): State<Arc<Service>>) -> Json<Value> {
    Json(s.view())
}

async fn sets(State(s): State<Arc<Service>>) -> Response {
    match s.helper("list", json!({})).await {
        Ok(out) => Json(out).into_response(),
        Err(why) => refuse(&why),
    }
}

/// `{"op": "set_tempo", "bpm": 98}`: the operation and its arguments side by side, which is how a command's fixed and
/// asked-for fields arrive.
async fn control(State(s): State<Arc<Service>>, parts: Parts, Json(mut body): Json<Value>) -> Response {
    let Some(op) = body.as_object_mut().and_then(|m| m.remove("op")).and_then(|o| o.as_str().map(str::to_owned)) else {
        return refuse("Say what Live should do.");
    };
    match s.control(&op, body).await {
        Ok(_) => {
            s.host().note(&parts, "ableton.control", &format!("Told Live: {op}"), &op, None).await;
            Json(json!({"ok": true})).into_response()
        }
        Err(why) => refuse(&why),
    }
}

/// `{"action": "open", "name": "Sunday Project/Sunday.als"}`: starting, quitting or opening a Set on the Live computer.
async fn app(State(s): State<Arc<Service>>, parts: Parts, Json(body): Json<Value>) -> Response {
    let action = body["action"].as_str().unwrap_or("");
    match s.app(action, body["name"].as_str().unwrap_or("")).await {
        Ok(out) => {
            s.host().note(&parts, "ableton.app", &format!("Told Live to {action}"), body["name"].as_str().unwrap_or(""), None).await;
            Json(out).into_response()
        }
        Err(why) => refuse(&why),
    }
}

async fn save(State(s): State<Arc<Service>>, parts: Parts, Json(payload): Json<Value>) -> Response {
    let cleaned = settings::clean(&payload);
    if s.host().replace_settings(KEY, &cleaned).is_err() {
        return refuse("The settings could not be saved.");
    }
    s.wake();
    s.host().note(&parts, "ableton.settings", "Changed the Ableton settings", "", None).await;
    Json(s.view()).into_response()
}

pub fn router(s: Arc<Service>) -> Router {
    let host = s.host().clone();
    Router::new()
        .route("/api/admin/ableton", gate(&host, "ableton.view", get(view)))
        .route("/api/admin/ableton/sets", gate(&host, "ableton.view", get(sets)))
        .route("/api/admin/ableton/control", gate(&host, "ableton.control", post(control)))
        .route("/api/admin/ableton/app", gate(&host, "ableton.control", post(app)))
        .route("/api/admin/ableton/settings", gate(&host, "ableton.manage", put(save)))
        .with_state(s)
}

//! The admin routes; each answers 404 while the module is off.

use std::sync::Arc;

use axum::extract::State;
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use relay_core::gate::gate;
use serde_json::{json, Value};

use crate::service::Service;
use crate::{scope, settings, KEY};

pub(crate) fn refuse(text: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"detail": text}))).into_response()
}

async fn view(State(s): State<Arc<Service>>) -> Json<Value> {
    Json(s.view())
}

async fn save(State(s): State<Arc<Service>>, parts: Parts, Json(payload): Json<Value>) -> Response {
    let asked = payload["ranges"].as_array().map_or(0, Vec::len);
    if asked > settings::MOST_RANGES {
        return refuse("Relay searches at most 8 ranges.");
    }
    let checked = settings::clean(&payload);
    if checked["ranges"].as_array().map_or(0, Vec::len) != asked {
        return refuse("A range is a private address, such as 10.0.1.0/24, 192.168.1.10-60 or 192.168.1.10, no wider than /22 or 1024 addresses.");
    }
    let ranges: Vec<String> = checked["ranges"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    let over = scope::left_out(&ranges);
    if over > 0 {
        return refuse(&format!("Relay searches at most {} addresses, and these ranges have {over} more. Take some out or narrow them.", scope::MOST));
    }
    let host = s.host();
    let kept = host.update_settings(KEY, |stored| {
        let mut next = settings::clean(stored);
        next["ranges"] = checked["ranges"].clone();
        next["every_min"] = checked["every_min"].clone();
        // An empty box keeps the stored community string, which the page is never sent.
        if checked["community"].as_str().is_some_and(|c| !c.is_empty()) {
            next["community"] = checked["community"].clone();
        }
        *stored = next;
        Ok::<(), ()>(())
    });
    if kept.is_err() {
        return refuse("The settings could not be saved.");
    }
    s.search_now();
    host.note(&parts, "network_discovery.settings", "Changed what network discovery searches", &asked.to_string(), None).await;
    Json(s.view()).into_response()
}

async fn search(State(s): State<Arc<Service>>, parts: Parts) -> Response {
    s.search_now();
    s.host().note(&parts, "network_discovery.search", "Searched the network", "", None).await;
    Json(s.view()).into_response()
}

async fn forget(State(s): State<Arc<Service>>, parts: Parts) -> Response {
    if !s.forget() {
        return refuse("The list could not be cleared.");
    }
    s.host().note(&parts, "network_discovery.forget", "Cleared what network discovery found", "", None).await;
    Json(s.view()).into_response()
}

pub fn router(s: Arc<Service>) -> Router {
    let host = s.host().clone();
    Router::new()
        .route("/api/admin/discovery", gate(&host, "network_discovery.view", get(view)))
        .route("/api/admin/discovery/settings", gate(&host, "network_discovery.manage", put(save)))
        .route("/api/admin/discovery/search", gate(&host, "network_discovery.manage", post(search)))
        .route("/api/admin/discovery/found", gate(&host, "network_discovery.manage", delete(forget)))
        .with_state(s)
}

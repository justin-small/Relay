//! The admin routes; each answers 404 while the module is off.

use std::sync::Arc;

use axum::extract::State;
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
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

async fn save(State(s): State<Arc<Service>>, parts: Parts, Json(payload): Json<Value>) -> Response {
    let asked = payload["units"].as_array().map_or(0, Vec::len);
    if asked > settings::MOST_UNITS {
        return refuse("Relay watches at most 16 UPSs.");
    }
    let mut cleaned = settings::clean(&payload);
    if cleaned["units"].as_array().map_or(0, Vec::len) != asked {
        return refuse("Each UPS needs an address: an IP address or a host name.");
    }
    let mut seen = std::collections::BTreeSet::new();
    let twice = cleaned["units"].as_array().into_iter().flatten().any(|u| {
        !seen.insert((u["host"].as_str().unwrap_or("").to_ascii_lowercase(), u["port"].as_u64()))
    });
    if twice {
        return refuse("Two UPSs have the same address and port. Each needs its own.");
    }
    let host = s.host();
    // An empty box keeps the stored community string, which the page is never sent: the one saved now, not before.
    let keep = payload["clear_community"] != true && payload["community"].as_str().is_none_or(str::is_empty);
    let saved = host.update_settings(KEY, |stored| {
        if keep {
            cleaned["community"] = settings::clean(stored)["community"].clone();
        }
        *stored = cleaned;
        Ok::<(), ()>(())
    });
    if saved.is_err() {
        return refuse("The settings could not be saved.");
    }
    s.wake();
    host.note(&parts, "ups.settings", "Changed which UPSs are watched", &asked.to_string(), None).await;
    Json(s.view()).into_response()
}

pub fn router(s: Arc<Service>) -> Router {
    let host = s.host().clone();
    Router::new()
        .route("/api/admin/ups", gate(&host, "ups.view", get(view)))
        .route("/api/admin/ups/settings", gate(&host, "ups.manage", put(save)))
        .with_state(s)
}

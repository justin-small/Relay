//! The routes of Find devices; each answers 404 while the module is off.

use std::sync::Arc;

use axum::extract::State;
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use relay_core::gate::gate;
use serde_json::{json, Value};

use crate::routes::refuse;
use crate::scan::Finder;
use crate::{settings, KEY};

async fn view(State(f): State<Arc<Finder>>) -> Json<Value> {
    Json(f.view())
}

async fn find(State(f): State<Arc<Finder>>, parts: Parts) -> Response {
    if f.start() {
        f.host().note(&parts, "network_discovery.find", "Looked for devices on the network", "", None).await;
    }
    Json(f.view()).into_response()
}

async fn save_ranges(State(f): State<Arc<Finder>>, parts: Parts, Json(payload): Json<Value>) -> Response {
    let asked = payload["ranges"].as_array().map_or(0, Vec::len);
    if asked > settings::MOST_RANGES {
        return refuse("Relay looks at most 8 other ranges.");
    }
    let checked = settings::clean(&json!({"scan_ranges": payload["ranges"]}));
    if checked["scan_ranges"].as_array().map_or(0, Vec::len) != asked {
        return refuse("A range is private addresses, such as 10.0.1.0/24 or 192.168.1.10-60, no wider than /22 or 1024 addresses.");
    }
    let kept = f.host().update_settings(KEY, |stored| {
        let mut next = settings::clean(stored);
        next["scan_ranges"] = checked["scan_ranges"].clone();
        *stored = next;
        Ok::<(), ()>(())
    });
    if kept.is_err() {
        return refuse("The ranges could not be saved.");
    }
    f.host().note(&parts, "network_discovery.find_ranges", "Changed the other ranges Find devices looks at", &asked.to_string(), None).await;
    Json(f.view()).into_response()
}

async fn add(State(f): State<Arc<Finder>>, parts: Parts, Json(payload): Json<Value>) -> Response {
    let Some(who) = f.host().caller(&parts).await else {
        return (StatusCode::FORBIDDEN, Json(json!({"detail": "Sign in to add a device."}))).into_response();
    };
    // The module's own route checks this person's permission and writes its own entry in the log.
    match f.add(&payload, who).await {
        Ok(said) => {
            f.host().note(&parts, "network_discovery.add", "Added a found device", payload["ip"].as_str().unwrap_or(""), None).await;
            let mut out = f.view();
            out["said"] = json!(said);
            Json(out).into_response()
        }
        Err(why) => refuse(&why),
    }
}

pub fn router(f: Arc<Finder>) -> Router {
    let host = f.host().clone();
    Router::new()
        .route("/api/admin/discovery/devices", gate(&host, "network_discovery.view", get(view)))
        .route("/api/admin/discovery/devices/find", gate(&host, "network_discovery.manage", post(find)))
        .route("/api/admin/discovery/devices/ranges", gate(&host, "network_discovery.manage", put(save_ranges)))
        .route("/api/admin/discovery/devices/add", gate(&host, "network_discovery.manage", post(add)))
        .with_state(f)
}

//! The Modules page's list and switch (#767): `GET /api/admin/modules` and `POST /api/admin/modules/{mid}`. The test route is the
//! registry's own.


use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use relay_core::Registry;
use serde_json::{json, Value};

use crate::accounts::{detail, Shared};
use crate::schedules_routes::body_of;
use crate::serve::Conn;

type Ctx = State<(Shared, Arc<Registry>)>;
type Peer = Option<axum::Extension<Conn>>;

async fn list(State((acc, registry)): Ctx, conn: Peer, headers: HeaderMap) -> Response {
    if let Err(r) = acc.caller(&headers, conn.map(|c| c.0), Some("modules.view")).await {
        return r;
    }
    let modules: Vec<Value> = registry.ids().into_iter().filter_map(|id| registry.describe(id)).collect();
    Json(json!({ "modules": modules })).into_response()
}

async fn switch(State((acc, registry)): Ctx, Path(mid): Path<String>, conn: Peer, req: Request) -> Response {
    let who = match acc.caller(req.headers(), conn.map(|c| c.0), Some("modules.manage")).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let payload = match body_of(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(name) = registry.modules().iter().map(|m| m.manifest()).find(|m| m.id == mid).map(|m| m.name) else { return detail(404, "no such module") };
    let Some(on) = payload["enabled"].as_bool() else {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "enabled must be true or false"}))).into_response();
    };
    // The switch is saved before the module starts, so one that will not start is on and shows why in its health.
    // A task of its own: a browser that goes away must not leave the module half started or stopped.
    let (owner, id) = (Arc::clone(&registry), mid.clone());
    let switched = tokio::spawn(async move { owner.set_enabled(&id, on).await }).await;
    let Ok(switched) = switched else { return detail(500, "The module could not be switched.") };
    if let Err(e) = switched {
        tracing::error!(module = mid, "module did not switch: {e}");
        if registry.enabled(&mid) != on {
            return detail(500, "The settings could not be saved.");
        }
    }
    let said = format!("Switched the {name} module {}", if on { "on" } else { "off" });
    acc.record(&who, "module.switch", &said, &mid, None).await;
    Json(registry.describe(&mid)).into_response()
}

pub fn routes(acc: Shared, registry: Arc<Registry>) -> Router {
    Router::new().route("/api/admin/modules", get(list)).route("/api/admin/modules/{mid}", post(switch)).with_state((acc, registry))
}

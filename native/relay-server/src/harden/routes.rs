//! The Security page's data (#691): `GET /api/admin/security`, for anyone who may view settings (no new permission). It lists which
//! protections are on, the limits in force, the Host names Relay answers to, who is locked out, and the rejected-request log.
//! Read-only: the limits are changed in config.json's `"security"`, and take effect within a few seconds.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;

use super::Hardening;
use crate::accounts::Shared;
use crate::forward::Conn;

/// How many recent refusals the page lists.
const RECENT: usize = 100;

#[derive(Clone)]
struct Api {
    hard: Arc<Hardening>,
    acc: Shared,
}

async fn security(State(api): State<Api>, conn: Option<axum::Extension<Conn>>, req: Request) -> Response {
    let headers: &HeaderMap = req.headers();
    if let Err(r) = api.acc.require(headers, conn.map(|c| c.0), "settings.view").await {
        return r;
    }
    let lockouts: Vec<_> = api
        .acc
        .lockouts()
        .into_iter()
        .map(|(who, seconds)| match who.strip_prefix("user:") {
            Some(name) => json!({"kind": "account", "who": name, "seconds": seconds}),
            None => json!({"kind": "address", "who": who, "seconds": seconds}),
        })
        .collect();
    Json(json!({
        "protections": api.hard.protections(),
        "limits": api.hard.limits().describe(),
        "hosts": api.hard.hosts.list(),
        "connections": {"open": api.hard.conns.open()},
        "lockouts": lockouts,
        "rejections": api.hard.rejections.describe(RECENT),
    }))
    .into_response()
}

pub fn routes(hard: Arc<Hardening>, acc: Shared) -> Router {
    Router::new().route("/api/admin/security", get(security)).with_state(Api { hard, acc })
}

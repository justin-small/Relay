//! The reading page for the crew (#97), on the viewer port: `/talkback`, `POST /talkback/api/unlock` and `GET /talkback/api/lanes`; the text itself comes from the
//! feed. Nothing links here, and with no PIN set the page is 404. The page holds no text: it asks for it with the token.

use std::net::IpAddr;
use std::time::Instant;

use axum::extract::{Request, State};
use axum::http::{header, request::Parts, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use relay_core::access::Peer;
use serde_json::{json, Value};

use crate::access::{self, COOKIE, TOKEN_LIFE};
use crate::feed::LOCKED;
use crate::routes::Ctx;
use crate::web::{detail, object};

const PAGE: &str = include_str!("../../../../app/modules/talkback/templates/viewer.html");
/// What every wrong PIN is told, whether or not a PIN is set or anything is listening.
const WRONG: &str = "That PIN is not right.";

/// Who is asking: the connection's address, or, from a proxy on this computer (a tunnel), the first address it says it forwards for.
fn client(parts: &Parts) -> IpAddr {
    let peer = parts.extensions.get::<Peer>().map_or(IpAddr::from([0, 0, 0, 0]), |p| p.0);
    if !peer.to_canonical().is_loopback() {
        return peer;
    }
    let forwarded = parts.headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()).and_then(|v| v.split(',').next());
    forwarded.and_then(|v| v.trim().parse().ok()).unwrap_or(peer)
}

fn no_store(mut r: Response) -> Response {
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

async fn page(State(c): State<Ctx>) -> Response {
    if c.service.pin_hash().is_none() {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }
    no_store(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], PAGE).into_response())
}

/// `{"pin": "123456"}`: a token in a cookie for the right one. Tries are limited per address and altogether, and each wrong one is written to the audit log.
async fn unlock(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let who = client(&parts);
    let at = Instant::now();
    if let Err(wait) = c.service.access.attempt(who, at) {
        let mut r = detail(429, "Too many wrong PINs. Wait a few minutes.");
        r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(wait.as_secs().max(1)));
        return r;
    }
    let pin = payload.get("pin").and_then(Value::as_str).unwrap_or("").to_owned();
    let generation = c.service.access.generation();
    let stored = c.service.pin_hash();
    let right = tokio::task::spawn_blocking(move || access::verify_pin(&pin, stored.as_deref())).await.unwrap_or(false);
    let token = if right { c.service.access.issue(generation, Instant::now()) } else { None };
    let Some(token) = token else {
        tracing::warn!("talkback: a wrong reading PIN from {who}");
        c.host.record("talkback.pin_failed", "A wrong talkback PIN was entered", &who.to_string()).await;
        return detail(401, WRONG);
    };
    c.service.access.forgive(who, at);
    let mut r = Json(json!({"ok": true})).into_response();
    // Not `Secure`: the viewer port is plain HTTP.
    let cookie = format!("{COOKIE}={token}; Path=/; Max-Age={}; HttpOnly; SameSite=Strict", TOKEN_LIFE.as_secs());
    if let Ok(v) = HeaderValue::from_str(&cookie) {
        r.headers_mut().insert(header::SET_COOKIE, v);
    }
    no_store(r)
}

/// The lanes to pick from, for a reader with a token.
async fn lanes(State(c): State<Ctx>, req: Request) -> Response {
    if c.service.access.reader(req.headers(), Instant::now()).is_none() {
        return no_store(detail(403, LOCKED));
    }
    let lanes: Vec<Value> = c.service.lanes().iter().map(|l| json!({"id": l.id(), "name": l.name()})).collect();
    no_store(Json(json!({"lanes": lanes})).into_response())
}

pub fn router(c: Ctx) -> Router {
    Router::new()
        .route("/talkback", get(page))
        .route("/talkback/api/unlock", post(unlock))
        .route("/talkback/api/lanes", get(lanes))
        .with_state(c)
}

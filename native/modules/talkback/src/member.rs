//! What a signed-in member reads on the crew page (#843), over HTTPS only: `GET /talkback/member/lanes` and `GET /talkback/member/stream[?lane=<id>]`.
//! A member is a Relay account the operator put on a lane: it is told of its own lanes and no others.

use std::time::Instant;

use axum::extract::{Request, State};
use axum::http::{header, request::Parts, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use relay_core::access::Caller;
use serde_json::{json, Value};

use crate::feed::{self, Reader};
use crate::routes::Ctx;
use crate::web::detail;

/// The permission that shows the crew tab. Which lanes it holds is the membership, not the permission.
pub const PERMISSION: &str = "talkback.read";

async fn signed_in(c: &Ctx, parts: &Parts) -> Result<Caller, Response> {
    match c.host.caller(parts).await {
        Some(who) if who.can(PERMISSION) => Ok(who),
        Some(_) => Err(detail(403, "You cannot read talkback.")),
        None => Err(detail(401, "Sign in to read talkback.")),
    }
}

async fn lanes(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let who = match signed_in(&c, &parts).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let lanes: Vec<Value> = c.service.lanes_of(who.id).iter().map(|l| json!({"id": l.id(), "name": l.name()})).collect();
    let mut r = Json(json!({"lanes": lanes})).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

async fn stream(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    // Taken before the account is checked, so a sign-out in between is not missed.
    let changes = c.service.access.watch_members();
    let before = changes.borrow().clone();
    let who = match signed_in(&c, &parts).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let wanted = parts.uri.query().unwrap_or("").split('&').find_map(|p| p.strip_prefix("lane="));
    let reader = Reader::Member { user: who.id, mark: before.mark(who.id), changes, looked: Instant::now() };
    feed::serve(&c.service, &c.service.lanes_of(who.id), wanted, &parts.headers, reader)
}

pub fn router(c: Ctx) -> Router {
    Router::new().route("/talkback/member/lanes", get(lanes)).route("/talkback/member/stream", get(stream)).with_state(c)
}

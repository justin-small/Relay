//! What a signed-in member reads on the crew page (#843), over HTTPS only: `GET /talkback/member/lanes` and `GET /talkback/member/stream[?lane=<id>]`.
//! A member is a Relay account the operator put on a lane: it is told of its own lanes and no others. Another part of Relay shows a member the same lanes through
//! [`relay_core::caps::TalkbackLines`] (#716), so who may read is still decided here.

use std::sync::Arc;
use std::time::Instant;

use axum::extract::{Request, State};
use axum::http::{header, request::Parts, HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use relay_core::access::Caller;
use serde_json::{json, Value};

use crate::feed::{self, Reader};
use crate::routes::Ctx;
use crate::service::Service;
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

fn named(service: &Service, user: i64) -> Vec<Value> {
    service.lanes_of(user).iter().map(|l| json!({"id": l.id(), "name": l.name()})).collect()
}

/// The lanes of `user`, if the account may read talkback.
pub(crate) async fn lanes_for(service: &Service, user: i64) -> Vec<Value> {
    if service.shared.host.user_can(user, PERMISSION).await { named(service, user) } else { Vec::new() }
}

/// The feed of one of `user`'s lanes, for a caller that already knows who is asking.
pub(crate) async fn follow(service: &Arc<Service>, user: i64, lane: &str, headers: &HeaderMap) -> Response {
    // Taken before the account is checked, so a sign-out in between is not missed.
    let changes = service.access.watch_members();
    let mark = changes.borrow().mark(user);
    if lane.is_empty() || !service.shared.host.user_can(user, PERMISSION).await {
        return detail(404, feed::NO_LANE);
    }
    let mut asked = Request::new(axum::body::Body::empty());
    asked.headers_mut().clone_from(headers);
    let session = service.shared.host.session(&asked.into_parts().0).await.map(|(_, key)| key);
    let reader = Reader::Member { user, session, mark, changes, looked: Instant::now() };
    feed::serve(service, &service.lanes_of(user), Some(lane), headers, reader)
}

async fn lanes(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let who = match signed_in(&c, &parts).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let mut r = Json(json!({"lanes": named(&c.service, who.id)})).into_response();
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
    let session = c.host.session(&parts).await.map(|(_, key)| key);
    let reader = Reader::Member { user: who.id, session, mark: before.mark(who.id), changes, looked: Instant::now() };
    feed::serve(&c.service, &c.service.lanes_of(who.id), wanted, &parts.headers, reader)
}

pub fn router(c: Ctx) -> Router {
    Router::new().route("/talkback/member/lanes", get(lanes)).route("/talkback/member/stream", get(stream)).with_state(c)
}

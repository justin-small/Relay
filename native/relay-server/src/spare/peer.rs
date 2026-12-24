//! What each computer answers the other on the link. Every request carries the secret the two share; nothing else is served.

use std::sync::Arc;

use axum::extract::{Query, Request, State};
use axum::http::StatusCode;
use axum::middleware::{from_fn_with_state, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use subtle::ConstantTimeEq;

use super::state::Beat;
use super::{link, lock, Spare};
use crate::accounts::detail;

/// The largest beat: a list of ports, names and sentences.
const MAX_BEAT: usize = 256 << 10;

type St = State<Arc<Spare>>;

pub async fn serve(spare: Arc<Spare>, listener: tokio::net::TcpListener) {
    let found = super::blocking(|| crate::tls::on_disk(&crate::tls::cert_dir())).await.flatten();
    let Some((_, tls)) = found else {
        tracing::error!("the link to the other Relay has no certificate, so it is not served");
        return;
    };
    link::serve(listener, tls, routes(spare)).await;
}

fn routes(spare: Arc<Spare>) -> Router {
    Router::new()
        .route("/beat", post(beat))
        .route("/manifest", get(manifest))
        .route("/file", get(file))
        .route("/db", get(database))
        .layer(from_fn_with_state(Arc::clone(&spare), check))
        .with_state(spare)
}

async fn check(State(spare): St, req: Request, next: Next) -> Response {
    let given = req.headers().get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("").to_owned();
    let secret = lock(&spare.inner).secret.clone();
    if secret.is_empty() || !bool::from(secret.as_bytes().ct_eq(given.as_bytes())) {
        return detail(401, "This Relay is not paired with that one.");
    }
    next.run(req).await
}

async fn beat(State(spare): St, req: Request) -> Response {
    let from = req.extensions().get::<link::From>().map(|f| f.0);
    let Ok(body) = axum::body::to_bytes(req.into_body(), MAX_BEAT).await else { return StatusCode::PAYLOAD_TOO_LARGE.into_response() };
    let Ok(said) = serde_json::from_slice::<Beat>(&body) else { return detail(422, "That is not a beat.") };
    spare.hear(said, from, false).await;
    match spare.beat() {
        Some(mine) => Json(mine).into_response(),
        None => detail(410, "This Relay is not paired any more."),
    }
}

#[derive(Deserialize)]
struct Tag {
    #[serde(default)]
    tag: String,
}

async fn manifest(State(spare): St, Query(q): Query<Tag>) -> Response {
    spare.give_list(&q.tag).await
}

#[derive(Deserialize)]
struct Wanted {
    path: String,
}

async fn file(State(spare): St, Query(q): Query<Wanted>) -> Response {
    spare.give_file(&q.path).await
}

async fn database(State(spare): St) -> Response {
    spare.give_database().await
}

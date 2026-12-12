//! One camera in a bare player page: for a signed-in board tile (`/cameras/view/<id>`), and for a share link (`/camera-share/<token>`) on
//! a plain-HTTP port of its own. The link's secret is its whole authority: it is off until someone turns it on, turning it off ends it at
//! once, and it answers only on this network (Remote access does not reach this port).

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use relay_core::gate::gate;

use crate::routes;
use crate::service::Service;
use crate::settings;

/// Where share links live; also the signage listener's prefix.
pub const PREFIX: &str = "/camera-share";

const PLAYER_JS: &str = include_str!("../../../../app/modules/cameras/static/player.js");
const VIEW_JS: &str = include_str!("../../../../app/modules/cameras/static/view.js");
const VIEW_CSS: &str = include_str!("../../../../app/modules/cameras/static/view.css");
const TOKENS_CSS: &str = include_str!("../../../../app/static/tokens.css");

type Ctx = Arc<Service>;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The page. `base` is where its script and style are, `stream` its picture.
fn page(name: &str, base: &str, stream: &str, ancestors: &str) -> Response {
    let html = format!(
        r#"<!doctype html><html lang="en" data-preset="relay" data-theme="dark"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="robots" content="noindex"><title>{name}</title><link rel="stylesheet" href="{base}/tokens.css"><link rel="stylesheet" href="{base}/view.css"></head><body><video id="v" aria-label="{name}" data-src="{stream}" autoplay muted playsinline></video><p id="note" role="status"></p><script src="{base}/player.js"></script><script src="{base}/view.js"></script></body></html>"#,
        name = escape(name),
    );
    // Its own policy: a share link is made to be embedded in other pages.
    let policy = format!("default-src 'self'; media-src blob:; object-src 'none'; base-uri 'none'; frame-ancestors {ancestors}");
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8".to_owned()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::REFERRER_POLICY, "no-referrer".to_owned()),
            (header::CONTENT_SECURITY_POLICY, policy),
        ],
        html,
    )
        .into_response()
}

fn file(kind: &'static str, body: &'static str) -> Response {
    ([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "no-cache")], body).into_response()
}

fn script(body: &'static str) -> Response {
    file("text/javascript; charset=utf-8", body)
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "Not found").into_response()
}

/// A request that came in through a tunnel or proxy at the edge is from outside this network.
fn from_outside(headers: &HeaderMap) -> bool {
    ["cf-ray", "cf-connecting-ip", "cf-visitor"].iter().any(|h| headers.contains_key(HeaderName::from_static(h)))
}

/// The camera a link opens. Every miss is the same plain 404.
fn shared(c: &Ctx, headers: &HeaderMap, token: &str) -> Option<settings::Camera> {
    if from_outside(headers) || !settings::token_ok(token) {
        return None;
    }
    let saved = c.saved();
    settings::cameras(&saved).into_iter().find(|cam| settings::share(&saved, &cam.id).is_some_and(|t| t == token))
}

async fn view(State(c): State<Ctx>, Path(id): Path<String>) -> Response {
    match c.cameras().into_iter().find(|x| x.id == id) {
        Some(cam) => page(&cam.name, "/cameras", &format!("/cameras/stream/{}", cam.id), "'self'"),
        None => not_found(),
    }
}

async fn share_page(State(c): State<Ctx>, headers: HeaderMap, Path(token): Path<String>) -> Response {
    match shared(&c, &headers, &token) {
        Some(cam) => page(&cam.name, PREFIX, &format!("{PREFIX}/{token}/stream"), "*"),
        None => not_found(),
    }
}

async fn share_stream(State(c): State<Ctx>, headers: HeaderMap, Path(token): Path<String>) -> Response {
    match shared(&c, &headers, &token) {
        Some(cam) => routes::picture(&c, &cam.id).await,
        None => not_found(),
    }
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let signed_in = |r| gate(&h, "cameras.view", r);
    Router::new()
        .route("/cameras/view/{id}", signed_in(get(view)))
        .route("/cameras/player.js", signed_in(get(|| async { script(PLAYER_JS) })))
        .route("/cameras/view.js", signed_in(get(|| async { script(VIEW_JS) })))
        .route("/cameras/view.css", signed_in(get(|| async { file("text/css; charset=utf-8", VIEW_CSS) })))
        .route("/cameras/tokens.css", signed_in(get(|| async { file("text/css; charset=utf-8", TOKENS_CSS) })))
        .route("/camera-share/tokens.css", get(|| async { file("text/css; charset=utf-8", TOKENS_CSS) }))
        .route("/camera-share/player.js", get(|| async { script(PLAYER_JS) }))
        .route("/camera-share/view.js", get(|| async { script(VIEW_JS) }))
        .route("/camera-share/view.css", get(|| async { file("text/css; charset=utf-8", VIEW_CSS) }))
        .route("/camera-share/{token}", get(share_page))
        .route("/camera-share/{token}/stream", get(share_stream))
        .with_state(c)
}

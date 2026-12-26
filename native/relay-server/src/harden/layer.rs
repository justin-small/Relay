//! The request layer (#691): one tower layer (`axum::middleware::from_fn_with_state`) applied to every listener, outside the port
//! rules. In order it checks the `Host`, the `Origin` of a write or a websocket upgrade, the rate limits, and the size of the body
//! (up front by `Content-Length`, then on the stream); then it runs the route and puts the security headers (and, on a page, the
//! Content-Security-Policy) on whatever answered, a refusal included.

use std::net::IpAddr;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Instant;

use axum::body::{to_bytes, Body, HttpBody};
use axum::extract::{Request, State};
use axum::http::header::{HeaderName, HeaderValue, CONTENT_LENGTH, CONTENT_TYPE, COOKIE, HOST, ORIGIN, RETRY_AFTER};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use relay_core::access::Peer;
use serde_json::json;

use super::body::{Guarded, Mark, CUT_LARGE, CUT_STALLED, NOT_CUT};
use super::csp;
use super::hosts::host_of;
use super::limits::Class;
use super::pages;
use super::reject::Why;
use super::Hardening;
use crate::gate::{decoded_path, under};

/// A page bigger than this is not held in memory to be hashed; it goes out without a policy.
const PAGE_MAX: usize = 16 << 20;

/// A declared body no bigger than this is taken off the connection before anything answers. A route (or a refusal) that answers on
/// the head alone leaves the body unread, and hyper then closes a kept-alive connection under a client about to use it again.
const HELD_MAX: u64 = 64 << 10;

const LOGIN: [&str; 5] = ["/admin/login", "/admin/password", "/admin/setup", "/api/admin/me/password", "/api/admin/me/pin"];
const PAIRING: [&str; 6] = ["/api/spare/pair","/crew/api/devices", "/crew-join", "/api/admin/trusted-devices", "/api/admin/remote-access/enroll", "/api/admin/crew/join"];

#[derive(Clone)]
pub struct GuardState {
    pub hard: Arc<Hardening>,
}

/// The stricter class a request counts against besides the default one.
pub fn class_of(method: &Method, path: &str) -> Option<Class> {
    if method != Method::POST {
        return None;
    }
    if under(path, &LOGIN) {
        Some(Class::Login)
    } else if under(path, &PAIRING) {
        Some(Class::Pairing)
    } else {
        None
    }
}

fn refuse(status: StatusCode, sentence: &str) -> Response {
    (status, Json(json!({"detail": sentence}))).into_response()
}

fn set_if_absent(resp: &mut Response, name: &'static str, value: &str) {
    let name = HeaderName::from_static(name);
    if !resp.headers().contains_key(&name) {
        if let Ok(v) = HeaderValue::from_str(value) {
            resp.headers_mut().insert(name, v);
        }
    }
}

/// Who is asking, as the limits count them ([`relay_core::access::client_ip`], which the accounts use too). A client reaching Relay through the
/// tunnel is one person each, not all `127.0.0.1`.
pub fn client_ip(peer: Option<IpAddr>, headers: &axum::http::HeaderMap) -> String {
    peer.map_or_else(|| "unknown".to_owned(), |p| relay_core::access::client_ip(p, headers).to_string())
}

fn is_upgrade(req: &Request) -> bool {
    req.headers().get("upgrade").and_then(|v| v.to_str().ok()).is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
}

fn writes(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn too_many(hard: &Hardening, class: Class, wait: std::time::Duration, peer: &str, path: &str, shows_page: bool) -> Response {
    hard.rejections.record(Why::RateLimited, peer, &format!("{path} [{}]", class.name()));
    let seconds = wait.as_secs().max(1);
    let mut resp = if shows_page { pages::too_many(seconds) } else { refuse(StatusCode::TOO_MANY_REQUESTS, "Too many requests. Wait a moment.") };
    if let Ok(v) = HeaderValue::from_str(&seconds.to_string()) {
        resp.headers_mut().insert(RETRY_AFTER, v);
    }
    resp
}

pub async fn guard(State(state): State<GuardState>, req: Request, next: Next) -> Response {
    let hard = &state.hard;
    let limits = hard.limits();
    let path = decoded_path(req.uri().path());
    let peer_ip: Option<IpAddr> = req.extensions().get::<Peer>().map(|p| p.0);
    let peer = client_ip(peer_ip, req.headers());
    let now = Instant::now();

    // A browser opening a page is answered with one it can read.
    let shows_page = matches!(*req.method(), Method::GET | Method::HEAD) && pages::navigation(req.headers());
    let host = req.headers().get(HOST).and_then(|v| v.to_str().ok()).map(str::to_owned).or_else(|| req.uri().authority().map(|a| a.as_str().to_owned()));
    let mut refused = None;
    let host_ok = host.as_deref().is_some_and(|h| hard.hosts.allows(h) || limits.allowed_hosts.iter().any(|a| host_of(a) == host_of(h)));
    // A request with no Host at all is HTTP/1.0 (a browser always sends one); it cannot be a rebinding page, so an old device may use it.
    let hostless_old = host.is_none() && req.version() < axum::http::Version::HTTP_11;
    if !hard.hosts.open() && !host_ok && !hostless_old {
        hard.rejections.record(Why::BadHost, &peer, &path);
        refused = Some(refuse(StatusCode::MISDIRECTED_REQUEST, "That address is not one this Relay answers to."));
    }

    if refused.is_none() && (writes(req.method()) || is_upgrade(&req)) {
        if let Some(origin) = req.headers().get(ORIGIN).and_then(|v| v.to_str().ok()) {
            if !super::hosts::origin_ok(origin, host.as_deref().unwrap_or(""), &limits.allowed_origins) {
                hard.rejections.record(Why::BadOrigin, &peer, &path);
                refused = Some(refuse(StatusCode::FORBIDDEN, "That request came from another site."));
            }
        }
    }

    let bearer = req.headers().get("authorization").and_then(|v| v.to_str().ok()).is_some_and(|v| v.len() > 7 && v[..7].eq_ignore_ascii_case("bearer "));
    if refused.is_none() {
        let asset = matches!(*req.method(), Method::GET | Method::HEAD) && path.starts_with("/static/");
        let base = if asset { Class::Static } else { Class::Default };
        for mut class in [Some(base), class_of(req.method(), &path)].into_iter().flatten() {
            let mut over = hard.rate.hit(class, &peer, limits.rate(class), now);
            // The session is only looked up (and the headers copied for it) once the ordinary allowance is used up.
            if class == Class::Default && over.is_some() && req.headers().contains_key(COOKIE) {
                let headers = req.headers().clone();
                if hard.is_operator(headers).await {
                    class = Class::Operator;
                    over = hard.rate.hit(class, &peer, limits.rate(class), now);
                }
            }
            if let Some(wait) = over {
                refused = Some(too_many(hard, class, wait, &peer, &path, shows_page));
                break;
            }
        }
        if refused.is_none() && bearer {
            // Only failures count, and they are counted after the answer; a peer that has used up its failures is turned away here.
            if let Some(wait) = hard.rate.check(Class::Token, &peer, limits.token, now) {
                refused = Some(too_many(hard, Class::Token, wait, &peer, &path, shows_page));
            }
        }
    }

    let mut req = req;
    let cut = Arc::new(AtomicU8::new(NOT_CUT));
    let declared = req.headers().get(CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
    if refused.is_none() {
        let cap = limits.body_cap(&path);
        if declared.is_some_and(|n| n > cap) {
            hard.rejections.record(Why::TooLarge, &peer, &path);
            refused = Some(refuse(StatusCode::PAYLOAD_TOO_LARGE, "That upload is too large."));
        } else {
            let mark = Mark { log: Arc::clone(&hard.rejections), peer: peer.clone(), path: path.clone(), cut: Arc::clone(&cut) };
            let (parts, body) = req.into_parts();
            req = Request::from_parts(parts, Body::new(Guarded::new(body, cap, limits.body_timeout, mark)));
        }
    }

    if declared.is_some_and(|n| n > 0 && n <= HELD_MAX) && !is_upgrade(&req) {
        let (parts, body) = req.into_parts();
        // A body the guard wraps has its own silence limit; one of a request already refused is given the same.
        let held = if let Ok(Ok(bytes)) = tokio::time::timeout(limits.body_timeout, to_bytes(body, HELD_MAX as usize)).await { Body::from(bytes) } else {
            if refused.is_none() {
                refused = Some(match cut.load(Ordering::Relaxed) {
                    CUT_LARGE => refuse(StatusCode::PAYLOAD_TOO_LARGE, "That upload is too large."),
                    CUT_STALLED => refuse(StatusCode::REQUEST_TIMEOUT, "The request took too long to arrive."),
                    _ => refuse(StatusCode::BAD_REQUEST, "The request did not arrive whole."),
                });
            }
            Body::empty()
        };
        req = Request::from_parts(parts, held);
    }

    let is_read = req.method() == Method::GET || req.method() == Method::HEAD;
    let mut resp = if let Some(r) = refused { r } else {
        let resp = next.run(req).await;
        // A body cut off mid-stream leaves the route with an error of its own (a 400). The
        // client is told what really happened.
        let resp = match cut.load(Ordering::Relaxed) {
            CUT_LARGE => refuse(StatusCode::PAYLOAD_TOO_LARGE, "That upload is too large."),
            CUT_STALLED => refuse(StatusCode::REQUEST_TIMEOUT, "The request took too long to arrive."),
            _ => resp,
        };
        if bearer && resp.status() == StatusCode::UNAUTHORIZED {
            hard.rate.hit(Class::Token, &peer, limits.token, Instant::now());
        }
        resp
    };

    if shows_page && resp.status() == StatusCode::NOT_FOUND {
        resp = readable_404(resp).await;
    }

    set_if_absent(&mut resp, "x-content-type-options", "nosniff");
    // Not "no-referrer": with it a browser sends `Origin: null` on a form post, and the Origin check refuses the sign-in forms.
    set_if_absent(&mut resp, "referrer-policy", "same-origin");
    // A page made to be shown inside another of Relay's ports says so with this header, which stays inside the server.
    let asks = resp.headers_mut().remove("x-relay-framed-by").is_some_and(|v| v == "own-ports");
    // The panel's gate has already said SAMEORIGIN, and that stands.
    let own_ports = if asks && !resp.headers().contains_key("x-frame-options") { host.as_deref().and_then(csp::any_port_of) } else { None };
    if own_ports.is_none() {
        // This header cannot name other ports, so a page that allows them leaves it to the policy.
        set_if_absent(&mut resp, "x-frame-options", "SAMEORIGIN");
    }
    set_if_absent(&mut resp, "permissions-policy", crate::gate::permissions_policy_for(&path));
    if limits.csp && is_read && !resp.headers().contains_key("content-security-policy") {
        resp = with_policy(resp, own_ports.as_deref()).await;
    }
    if let Some(ports) = &own_ports {
        // With the policy switched off (or a page it leaves out), who may frame this is still limited.
        set_if_absent(&mut resp, "content-security-policy", &format!("frame-ancestors 'self' {ports}"));
    }
    resp
}

/// The bare "Not found" of a path nothing serves becomes a page; a route's own 404, which says what is missing, is left alone.
async fn readable_404(resp: Response) -> Response {
    const BARE: &[u8] = br#"{"detail":"Not found"}"#;
    if resp.body().size_hint().exact() != Some(BARE.len() as u64) {
        return resp;
    }
    let (parts, body) = resp.into_parts();
    match to_bytes(body, BARE.len()).await {
        Ok(bytes) if bytes != BARE => Response::from_parts(parts, Body::from(bytes)),
        _ => pages::not_found(),
    }
}

/// Put the Content-Security-Policy on an HTML page. The page is read whole to find its inline scripts; anything else goes out as it is.
async fn with_policy(resp: Response, own_ports: Option<&str>) -> Response {
    let is_html = resp.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.to_ascii_lowercase().starts_with("text/html"));
    if !is_html {
        return resp;
    }
    let too_big = resp.headers().get(CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<usize>().ok()).is_some_and(|n| n > PAGE_MAX);
    if too_big {
        return resp;
    }
    let (mut parts, body) = resp.into_parts();
    let Ok(bytes) = to_bytes(body, PAGE_MAX).await else {
        return refuse(StatusCode::BAD_GATEWAY, "That page could not be read.");
    };
    let html = String::from_utf8_lossy(&bytes);
    // A page that shows other sites (a signage screen) says so with this header, which stays inside the server.
    let frames_any = parts.headers.remove("x-relay-frames").is_some_and(|v| v == "any");
    let mut policy = csp::policy(&csp::inline_scripts(&html));
    if frames_any {
        // Before it shows a site the screen checks that it can reach it, so it may ask where it may frame.
        policy = policy
            .replacen("frame-src 'self';", "frame-src 'self' http: https:;", 1)
            .replacen("connect-src 'self';", "connect-src 'self' http: https:;", 1);
    }
    if let Some(ports) = own_ports {
        policy = policy.replacen("frame-ancestors 'self'", &format!("frame-ancestors 'self' {ports}"), 1);
    }
    if let Ok(v) = HeaderValue::from_str(&policy) {
        parts.headers.insert(HeaderName::from_static("content-security-policy"), v);
    }
    parts.headers.remove(CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(bytes))
}

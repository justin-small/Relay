//! The request layer (#691): one tower layer (`axum::middleware::from_fn_with_state`) applied to every listener, outside the port
//! rules. In order it checks the `Host`, the `Origin` of a write or a websocket upgrade, the rate limits, and the size of the body
//! (up front by `Content-Length`, then on the stream); then it runs the route and puts the security headers (and, on a page, the
//! Content-Security-Policy) on whatever answered, a refusal included.

use std::net::IpAddr;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Instant;

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::header::{HeaderName, HeaderValue, CONTENT_LENGTH, CONTENT_TYPE, HOST, ORIGIN, RETRY_AFTER};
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
use super::reject::Why;
use super::Hardening;
use crate::gate::{decoded_path, under};

/// A page bigger than this is not held in memory to be hashed; it goes out without a policy.
const PAGE_MAX: usize = 16 << 20;

/// A declared body no bigger than this is taken off the connection before anything answers. A route (or a refusal) that answers on
/// the head alone leaves the body unread, and hyper then closes a kept-alive connection under a client about to use it again.
const HELD_MAX: u64 = 64 << 10;

const LOGIN: [&str; 4] = ["/admin/login", "/admin/password", "/admin/setup", "/api/admin/me/password"];
const PAIRING: [&str; 5] = ["/crew/api/devices", "/crew-join", "/api/admin/trusted-devices", "/api/admin/remote-access/enroll", "/api/admin/crew/join"];

#[derive(Clone)]
pub struct GuardState {
    pub hard: Arc<Hardening>,
}

/// The stricter class a request counts against besides the default one.
pub fn class_of(method: &Method, path: &str) -> Option<Class> {
    if method != Method::POST {
        return None;
    }
    let owned = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    if under(path, &owned(&LOGIN)) {
        Some(Class::Login)
    } else if under(path, &owned(&PAIRING)) {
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

/// Who is asking: the connection's peer, or, from a loopback peer (the tunnel's `cloudflared`, a reverse proxy), the first address of
/// `X-Forwarded-For`, which is how the accounts see it too. A client reaching Relay through the tunnel is one person each, not all
/// `127.0.0.1`.
pub fn client_ip(peer: Option<IpAddr>, headers: &axum::http::HeaderMap) -> String {
    let Some(peer) = peer else { return "unknown".to_owned() };
    let loopback = peer.is_loopback() || matches!(peer, IpAddr::V6(v6) if v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()));
    if loopback {
        let forwarded = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()).and_then(|v| v.split(',').next()).map(str::trim);
        if let Some(ip) = forwarded.and_then(|v| v.parse::<IpAddr>().ok()) {
            return ip.to_string();
        }
    }
    peer.to_string()
}

fn is_upgrade(req: &Request) -> bool {
    req.headers().get("upgrade").and_then(|v| v.to_str().ok()).is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
}

fn writes(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn too_many(hard: &Hardening, class: Class, wait: std::time::Duration, peer: &str, path: &str) -> Response {
    hard.rejections.record(Why::RateLimited, peer, &format!("{path} [{}]", class.name()));
    let mut resp = refuse(StatusCode::TOO_MANY_REQUESTS, "Too many requests. Wait a moment.");
    if let Ok(v) = HeaderValue::from_str(&wait.as_secs().max(1).to_string()) {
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
        let mut classes = vec![Class::Default];
        classes.extend(class_of(req.method(), &path));
        for class in classes {
            if let Some(wait) = hard.rate.hit(class, &peer, limits.rate(class), now) {
                refused = Some(too_many(hard, class, wait, &peer, &path));
                break;
            }
        }
        if refused.is_none() && bearer {
            // Only failures count, and they are counted after the answer; a peer that has used up its failures is turned away here.
            if let Some(wait) = hard.rate.check(Class::Token, &peer, limits.token, now) {
                refused = Some(too_many(hard, Class::Token, wait, &peer, &path));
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
        let held = match tokio::time::timeout(limits.body_timeout, to_bytes(body, HELD_MAX as usize)).await {
            Ok(Ok(bytes)) => Body::from(bytes),
            _ => {
                if refused.is_none() {
                    refused = Some(match cut.load(Ordering::Relaxed) {
                        CUT_LARGE => refuse(StatusCode::PAYLOAD_TOO_LARGE, "That upload is too large."),
                        CUT_STALLED => refuse(StatusCode::REQUEST_TIMEOUT, "The request took too long to arrive."),
                        _ => refuse(StatusCode::BAD_REQUEST, "The request did not arrive whole."),
                    });
                }
                Body::empty()
            }
        };
        req = Request::from_parts(parts, held);
    }

    let is_read = req.method() == Method::GET || req.method() == Method::HEAD;
    let mut resp = match refused {
        Some(r) => r,
        None => {
            let resp = next.run(req).await;
            // A body cut off mid-stream leaves the route with an error of its own (a 400, or a 502 from the app behind). The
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
        }
    };

    set_if_absent(&mut resp, "x-content-type-options", "nosniff");
    // Not "no-referrer": with it a browser sends `Origin: null` on a form post, and the Origin check refuses the sign-in forms.
    set_if_absent(&mut resp, "referrer-policy", "same-origin");
    set_if_absent(&mut resp, "x-frame-options", "SAMEORIGIN");
    set_if_absent(&mut resp, "permissions-policy", crate::gate::permissions_policy_for(&path));
    if limits.csp && is_read && !resp.headers().contains_key("content-security-policy") {
        resp = with_policy(resp).await;
    }
    resp
}

/// Put the Content-Security-Policy on an HTML page. The page is read whole to find its inline scripts; anything else goes out as it is.
async fn with_policy(resp: Response) -> Response {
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
    let policy = csp::policy(&csp::inline_scripts(&html));
    if let Ok(v) = HeaderValue::from_str(&policy) {
        parts.headers.insert(HeaderName::from_static("content-security-policy"), v);
    }
    parts.headers.remove(CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(bytes))
}

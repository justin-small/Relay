//! The phone app from outside the building: a short list of routes under [`PREFIX`] on the viewer port, which is the one
//! the remote access tunnel points at.
//!
//! Nothing is reachable until a module that is on lists routes for the caller (`Module::outside_routes`): then those, plus
//! the few account routes a signed-in phone needs. Everything else under the prefix is a 404, and the panel stays off the
//! viewer port as before. [`rewrite`] runs before the request layer, so the sign-in limits see the real path; [`check`]
//! runs after it and decides who may pass.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use relay_core::access::Caller;
use relay_core::Registry;
use serde_json::json;

use crate::accounts::Accounts;
use crate::net::serve::Conn;

pub const PREFIX: &str = "/remote-app";
const SIGN_IN: &str = "/admin/login";
/// Where a phone asks for this Relay's outside address, inside or out.
pub const ADDRESS: &str = "/api/admin/me/outside";
/// The account routes a signed-in phone needs, open to anyone a module has let in.
const ACCOUNT: [(&str, &str); 4] =
    [("GET", "/api/admin/me"), ("POST", "/api/admin/me/password"), ("POST", "/admin/logout"), ("GET", ADDRESS)];

/// A request that came in under [`PREFIX`]; only [`rewrite`] puts it on one.
#[derive(Clone, Copy, Debug)]
pub struct Outside;

pub struct Door {
    pub accounts: Arc<Accounts>,
    pub registry: Arc<Registry>,
    /// SHA-256 of the panel certificate's public key, lowercase hex.
    pub key_pin: String,
}

fn said(status: StatusCode, detail: &str) -> Response {
    (status, Json(json!({"detail": detail}))).into_response()
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({"detail": "Not found"}))).into_response()
}

/// `/remote-app/x?q` as `/x?q`. `None` for a path that could be read two ways: an escape, a doubled slash or a dot segment.
fn inside(uri: &Uri) -> Option<Uri> {
    let rest = uri.path().strip_prefix(PREFIX)?;
    let plain = rest.starts_with('/') && !rest.contains('%') && !rest.split('/').skip(1).any(|s| s.is_empty() || s == "." || s == "..");
    if !plain {
        return None;
    }
    let tail = uri.query().map_or_else(|| rest.to_owned(), |q| format!("{rest}?{q}"));
    tail.parse().ok()
}

fn listed(routes: &[(&str, &str)], method: &Method, path: &str) -> bool {
    routes.iter().any(|(m, p)| {
        *m == method.as_str()
            && p.strip_suffix('*').map_or_else(|| *p == path, |under| path.len() > under.len() && path.starts_with(under))
    })
}

/// Takes the prefix off and marks the request, on the viewer port only.
pub async fn rewrite(mut req: Request, next: Next) -> Response {
    let path = req.uri().path();
    if path == PREFIX || path.strip_prefix(PREFIX).is_some_and(|r| r.starts_with('/')) {
        let Some(uri) = inside(req.uri()) else { return not_found() };
        *req.uri_mut() = uri;
        req.extensions_mut().insert(Outside);
    }
    next.run(req).await
}

impl Door {
    async fn caller(&self, headers: &HeaderMap, conn: Option<Conn>) -> Option<Caller> {
        let c = self.accounts.caller(headers, conn, None).await.ok()?;
        Some(Caller {
            id: c.user.id,
            username: c.user.username.clone(),
            name: c.user.name.clone(),
            role: c.user.role.clone(),
            permissions: c.user.all_permissions(),
        })
    }
}

/// Lets an outside request through only to a listed route, for someone a module has let in.
pub async fn check(State(door): State<Arc<Door>>, req: Request, next: Next) -> Response {
    let Some(Outside) = req.extensions().get::<Outside>().copied() else { return next.run(req).await };
    let conn = req.extensions().get::<Conn>().copied();
    if req.method() == Method::POST && req.uri().path() == SIGN_IN {
        return sign_in(&door, conn, req, next).await;
    }
    let Some(caller) = door.caller(req.headers(), conn).await else { return said(StatusCode::UNAUTHORIZED, "Sign in required") };
    let routes = door.registry.outside_routes(&caller);
    if routes.is_empty() {
        return said(StatusCode::FORBIDDEN, "Your account may not connect from outside the building.");
    }
    if !listed(&ACCOUNT, req.method(), req.uri().path()) && !listed(&routes, req.method(), req.uri().path()) {
        return not_found();
    }
    next.run(req).await
}

/// The ordinary sign-in, but an account no module lets in is answered like a wrong password and gets no session.
async fn sign_in(door: &Door, conn: Option<Conn>, req: Request, next: Next) -> Response {
    let mut headers = req.headers().clone();
    let resp = next.run(req).await;
    if resp.status() == StatusCode::TOO_MANY_REQUESTS {
        return resp;
    }
    let session = resp
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok()?.split(';').next())
        .find(|v| v.starts_with("relay_admin=") && v.len() > "relay_admin=".len())
        .and_then(|v| HeaderValue::from_str(v).ok());
    if let Some(cookie) = session {
        headers.insert(COOKIE, cookie);
        if door.caller(&headers, conn).await.is_some_and(|c| !door.registry.outside_routes(&c).is_empty()) {
            return resp;
        }
    }
    said(StatusCode::UNAUTHORIZED, "That username or password did not work.")
}

/// `GET /api/admin/me/outside`: the address this account's phone may use away from the building, or an empty one, and the
/// pin of Relay's public key, so that a phone paired by certificate goes on trusting Relay when the certificate is replaced.
pub async fn address(State(door): State<Arc<Door>>, conn: Option<axum::Extension<Conn>>, headers: HeaderMap) -> Response {
    let Some(caller) = door.caller(&headers, conn.map(|c| c.0)).await else { return said(StatusCode::UNAUTHORIZED, "Sign in required") };
    let tunnel = door.registry.status().get("remote_url").and_then(|v| v.as_str()).unwrap_or("").to_owned();
    let url = if tunnel.is_empty() || door.registry.outside_routes(&caller).is_empty() { String::new() } else { tunnel + PREFIX };
    Json(json!({"url": url, "key": door.key_pin})).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rewritten(path: &str) -> Option<String> {
        inside(&path.parse().ok()?).map(|u| u.to_string())
    }

    #[test]
    fn only_a_plain_path_under_the_prefix_is_rewritten() {
        assert_eq!(rewritten("/remote-app/crew/api/chat/history?channel=role%3Aa"), Some("/crew/api/chat/history?channel=role%3Aa".to_owned()));
        for bad in ["/remote-app", "/remote-app/", "/remote-app//admin", "/remote-app/crew/%2e%2e/admin", "/remote-app/crew/../admin", "/remote-appx/a"] {
            assert_eq!(rewritten(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_route_needs_its_method_and_its_path() {
        let routes = [("GET", "/crew/api/today"), ("DELETE", "/crew/api/chat/message/*")];
        assert!(listed(&routes, &Method::GET, "/crew/api/today"));
        assert!(listed(&routes, &Method::DELETE, "/crew/api/chat/message/7"));
        assert!(!listed(&routes, &Method::POST, "/crew/api/today"));
        assert!(!listed(&routes, &Method::GET, "/crew/api/today/x"));
        assert!(!listed(&routes, &Method::DELETE, "/crew/api/chat/message/"));
    }
}

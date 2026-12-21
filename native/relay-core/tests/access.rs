#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! What modules get from `Host` (#662): a gated route refuses until the server hands over its accounts and then asks them for
//! the named permission, and settings read and save through the store.

use std::sync::Arc;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use relay_core::gate::gate;
use relay_core::future::BoxFuture;
use relay_core::{AppError, Authorizer, Config, ErrorCode, Host, Shutdown};
use serde_json::json;
use tower::ServiceExt;

#[test]
fn a_forwarded_address_is_the_last_one_and_only_from_this_computer() {
    use axum::http::{HeaderMap, HeaderValue};
    use relay_core::access::client_ip;
    let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
    let headers = |values: &[&str]| {
        let mut h = HeaderMap::new();
        for v in values {
            h.append("x-forwarded-for", HeaderValue::from_str(v).unwrap());
        }
        h
    };
    let two = headers(&["6.6.6.6, 7.7.7.7"]);
    for peer in ["127.0.0.1", "::1", "::ffff:127.0.0.1"] {
        assert_eq!(client_ip(ip(peer), &two), ip("7.7.7.7"), "{peer}");
    }
    assert_eq!(client_ip(ip("192.168.1.9"), &two), ip("192.168.1.9"), "a device's own header is not believed");
    let local = ip("127.0.0.1");
    assert_eq!(client_ip(local, &headers(&["6.6.6.6", "7.7.7.7"])), ip("7.7.7.7"), "the proxy's own header line comes last");
    assert_eq!(client_ip(local, &headers(&["7.7.7.7, junk"])), local, "an earlier address is not fallen back on");
    assert_eq!(client_ip(local, &headers(&[])), local);
}

/// Lets a caller through when it sends `x-role: <permission>` matching what the route needs.
struct Header;

impl Authorizer for Header {
    fn require<'a>(&'a self, request: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            match request.headers.get("x-can").and_then(|v| v.to_str().ok()) {
                Some(p) if p == permission => Ok(()),
                Some(_) => Err(AppError::new(ErrorCode::NotAllowed).into_response()),
                None => Err(AppError::new(ErrorCode::SignInRequired).into_response()),
            }
        })
    }
}

fn status(app: &Router, can: Option<&str>) -> StatusCode {
    let mut req = Request::builder().uri("/x");
    if let Some(p) = can {
        req = req.header("x-can", p);
    }
    let app = app.clone();
    let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    rt.block_on(async move { app.oneshot(req.body(Body::empty()).unwrap()).await.unwrap().status() })
}

#[test]
fn a_gated_route_refuses_until_accounts_are_handed_over_then_asks_them() {
    let host = Host::new(Shutdown::new());
    let app = Router::new().route("/x", gate(&host, "demo.manage", get(|| async { "ok" })));
    assert_eq!(status(&app, Some("demo.manage")), StatusCode::UNAUTHORIZED, "no accounts yet: closed");
    host.set_authorizer(Arc::new(Header));
    assert_eq!(status(&app, None), StatusCode::UNAUTHORIZED);
    assert_eq!(status(&app, Some("demo.view")), StatusCode::FORBIDDEN);
    assert_eq!(status(&app, Some("demo.manage")), StatusCode::OK);
}

#[test]
fn settings_read_and_save_through_the_store() {
    let dir = std::env::temp_dir().join(format!("relay-core-store-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    std::fs::write(&path, json!({ "demo": { "a": 1 } }).to_string()).unwrap();
    let config = Arc::new(Config::load(&path).unwrap());
    let host = Host::new(Shutdown::new());
    let _registry = relay_core::Registry::new(Arc::clone(&config), host.clone());
    assert_eq!(host.settings("demo"), Some(json!({ "a": 1 })));
    host.save_settings("demo", &json!({ "b": 2 })).unwrap();
    assert_eq!(host.settings("demo"), Some(json!({ "a": 1, "b": 2 })));
    assert_eq!(host.settings("missing"), None);

    // The building of a module's equipment is core's: none of the module's own writes drops or changes it (#1028).
    let youth = "building:relay:bbbb";
    config.update(|root| {
        root.insert("gear".into(), json!({"units": [{"id": "u1", "building": youth}, {"id": "u2"}]}));
    })
    .unwrap();
    let kept = json!([{"id": "u1", "name": "A", "building": youth}, {"id": "u2"}, {"id": "u3"}]);
    let sent = json!({"units": [{"id": "u1", "name": "A"}, {"id": "u2", "building": youth}, {"id": "u3"}]});
    host.save_settings("gear", &sent).unwrap();
    assert_eq!(host.settings("gear").unwrap()["units"], kept);
    host.replace_settings("gear", &sent).unwrap();
    assert_eq!(host.settings("gear").unwrap()["units"], kept);
    host.update_settings("gear", |v| {
        *v = sent.clone();
        Ok::<(), ()>(())
    })
    .unwrap()
    .unwrap();
    assert_eq!(host.settings("gear").unwrap()["units"], kept);
    let _ = std::fs::remove_dir_all(dir);
}

#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! A rig that gives the lighting module recording stand-ins for what core offers it (the settings store, the audit log, who may do what), and a way to ask
//! its routes the way the server does.
#![allow(dead_code, reason = "a helper that not every test uses")]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::access::Peer;
use relay_core::future::BoxFuture;
use relay_core::{Authorizer, Host, SettingsStore, Shutdown};
use relay_module_lighting::backend::Timing;
use relay_module_lighting::Lighting;
use serde_json::{json, Value};
use tower::ServiceExt;

#[derive(Default)]
pub struct Board {
    /// (action, summary) of what a signed-in caller did.
    pub notes: Mutex<Vec<(String, String)>>,
    /// (action, summary, target) of what the module did on its own.
    pub audit: Mutex<Vec<(String, String, String)>>,
    /// Permissions the caller does not hold.
    pub refuse: Mutex<Vec<&'static str>>,
}

impl Authorizer for Board {
    fn require<'a>(&'a self, _r: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            if self.refuse.lock().unwrap().contains(&permission) {
                let mut r = Response::new(Body::empty());
                *r.status_mut() = StatusCode::FORBIDDEN;
                return Err(r);
            }
            Ok(())
        })
    }
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, summary: &'a str, _t: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.notes.lock().unwrap().push((action.to_owned(), summary.to_owned())) })
    }
    fn record<'a>(&'a self, action: &'a str, summary: &'a str, target: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.audit.lock().unwrap().push((action.to_owned(), summary.to_owned(), target.to_owned())) })
    }
}

pub struct Store(pub Mutex<HashMap<String, Value>>);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn save(&self, key: &str, changes: &Value) -> Result<(), relay_core::AppError> {
        let mut m = self.0.lock().unwrap();
        let mut cur = m.get(key).cloned().unwrap_or_else(|| json!({}));
        for (k, v) in changes.as_object().into_iter().flatten() {
            cur[k] = v.clone();
        }
        m.insert(key.to_owned(), cur);
        Ok(())
    }
    fn replace(&self, key: &str, value: &Value) -> Result<(), relay_core::AppError> {
        self.0.lock().unwrap().insert(key.to_owned(), value.clone());
        Ok(())
    }
    fn add_secret(&self, _key: &str, _field: &str) {}
}

pub struct Rig {
    pub module: Arc<Lighting>,
    pub host: Host,
    pub store: Arc<Store>,
    pub board: Arc<Board>,
}

/// Short waits, so a test is not held up by the seconds a real program is given.
pub fn quick() -> Timing {
    Timing {
        timeout: Duration::from_secs(2),
        refresh: Duration::from_millis(300),
        retry: Duration::from_millis(100),
        retry_min: Duration::from_millis(100),
        retry_max: Duration::from_millis(400),
        drain: Duration::from_millis(30),
        tap: Duration::from_millis(5),
        flash_hold: Duration::from_millis(20),
        settle: Duration::from_millis(20),
    }
}

pub fn rig() -> Rig {
    let store = Arc::new(Store(Mutex::new(HashMap::new())));
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    let module = Arc::new(Lighting::new().with_timing(quick()));
    relay_core::Module::attach(&*module, &host);
    Rig { module, host, store, board }
}

impl Rig {
    pub fn save(&self, settings: Value) {
        self.store.replace("lighting", &settings).unwrap();
    }

    pub async fn start(&self) {
        relay_core::Module::start(&*self.module, self.host.clone(), json!({})).await.expect("start");
    }

    pub async fn stop(&self) {
        relay_core::Module::stop(&*self.module).await;
    }

    pub fn ctx(&self) -> &relay_module_lighting::routes::Ctx {
        self.module.ctx().unwrap()
    }

    pub fn saved(&self) -> Value {
        self.store.read("lighting").unwrap_or_default()
    }

    pub fn health(&self) -> relay_core::Health {
        relay_core::Module::health(&*self.module)
    }

    /// Who is asking: `admin` holds everything; `operator` cannot manage; `viewer` can only look.
    pub fn as_role(&self, role: &str) {
        *self.board.refuse.lock().unwrap() = match role {
            "operator" => vec!["lighting.manage"],
            "viewer" => vec!["lighting.manage", "lighting.control"],
            _ => vec![],
        };
    }

    pub async fn send_from(&self, peer: [u8; 4], method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value, String) {
        let mut req = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("host", "relay.local:8443").body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        req.extensions_mut().insert(Peer(peer.into()));
        let res = relay_core::Module::routes(&*self.module).oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let mut text = String::from_utf8_lossy(&bytes).into_owned();
        // Keep the headers a test reads at the end of the text, where `contains` finds them.
        for (k, v) in &headers {
            text.push_str(&format!("\n{}: {}", k, v.to_str().unwrap_or("")));
        }
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null), text)
    }

    pub async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value, String) {
        self.send_from([10, 0, 0, 9], method, uri, body).await
    }

    pub async fn get(&self, uri: &str) -> (StatusCode, Value, String) {
        self.send(Method::GET, uri, None).await
    }

    pub async fn post(&self, uri: &str, body: Value) -> (StatusCode, Value, String) {
        self.send(Method::POST, uri, Some(body)).await
    }

    pub async fn put(&self, uri: &str, body: Value) -> (StatusCode, Value, String) {
        self.send(Method::PUT, uri, Some(body)).await
    }

    pub fn notes(&self) -> Vec<String> {
        self.board.notes.lock().unwrap().iter().map(|(_, s)| s.clone()).collect()
    }

    pub fn audit(&self) -> Vec<String> {
        self.board.audit.lock().unwrap().iter().map(|(_, s, _)| s.clone()).collect()
    }
}

/// Wait up to `seconds` for `pred` to hold, looking often.
pub async fn until(seconds: f64, mut pred: impl FnMut() -> bool) -> bool {
    let end = std::time::Instant::now() + Duration::from_secs_f64(seconds);
    while std::time::Instant::now() < end {
        if pred() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    pred()
}

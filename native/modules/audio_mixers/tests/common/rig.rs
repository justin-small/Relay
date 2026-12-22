//! What the module is given in a test: a settings store, an authorizer that can refuse, core's routes (kept in memory), the crew's notify and the plan's
//! rundown. Everything of the module's own is real.
#![allow(dead_code, clippy::type_complexity, reason = "a helper that not every test uses; the types are spelled out where they are used")]

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::access::Caller;
use relay_core::caps::{CrewNotify, CREW_NOTIFY};
use relay_core::future::BoxFuture;
use relay_core::routes::{RouteProvider, RouteResult, Routes, RoutesCap, ROUTES};
use relay_core::{Authorizer, Host, Module, SettingsStore, Shutdown};
use relay_module_audio_mixers::drivers::Tuning;
use relay_module_audio_mixers::service::Service;
use relay_module_audio_mixers::settings::clean_settings;
use relay_module_audio_mixers::AudioMixers;
use serde_json::{json, Value};
use tower::ServiceExt;

use super::fakes::lock;

pub const A: &str = "/api/admin/audio_mixers";

pub struct Store(pub Mutex<HashMap<String, Value>>);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        lock(&self.0).get(key).cloned()
    }
    fn save(&self, key: &str, changes: &Value) -> Result<(), relay_core::AppError> {
        let mut m = lock(&self.0);
        let mut cur = m.get(key).cloned().unwrap_or_else(|| json!({}));
        for (k, v) in changes.as_object().into_iter().flatten() {
            cur[k] = v.clone();
        }
        m.insert(key.to_owned(), cur);
        Ok(())
    }
    fn replace(&self, key: &str, value: &Value) -> Result<(), relay_core::AppError> {
        lock(&self.0).insert(key.to_owned(), value.clone());
        Ok(())
    }
    fn add_secret(&self, _key: &str, _field: &str) {}
}

/// The accounts: refuses the permissions it is told to, and says who is signed in.
#[derive(Default)]
pub struct Board {
    pub notes: Mutex<Vec<(String, String)>>,
    pub refuse: Mutex<Vec<&'static str>>,
    pub held: Mutex<BTreeSet<String>>,
    pub people: Mutex<Vec<Value>>,
}

impl Authorizer for Board {
    fn require<'a>(&'a self, _r: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            if lock(&self.refuse).contains(&permission) {
                let mut r = Response::new(Body::empty());
                *r.status_mut() = StatusCode::FORBIDDEN;
                return Err(r);
            }
            Ok(())
        })
    }
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, summary: &'a str, _t: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { lock(&self.notes).push((action.to_owned(), summary.to_owned())) })
    }
    fn caller<'a>(&'a self, _r: &'a Parts) -> BoxFuture<'a, Option<Caller>> {
        Box::pin(async move { Some(Caller { id: 1, username: "op".into(), name: String::new(), role: "operator".into(), permissions: lock(&self.held).clone() }) })
    }
    fn people(&self) -> BoxFuture<'_, Option<Vec<Value>>> {
        Box::pin(async move { Some(lock(&self.people).clone()) })
    }
    fn record<'a>(&'a self, _a: &'a str, _s: &'a str, _t: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

/// Core's channels and routes, in memory: what a provider reports is what the catalog holds.
#[derive(Default)]
pub struct FakeRoutes {
    pub reported: Mutex<Vec<Value>>,
    pub providers: Mutex<HashMap<String, Arc<dyn RouteProvider>>>,
}

impl FakeRoutes {
    pub fn provider(&self, id: &str) -> Arc<dyn RouteProvider> {
        Arc::clone(lock(&self.providers).get(id).expect("a provider"))
    }

    /// The channel ref core gave `key`.
    pub fn channel_ref(&self, key: &str) -> Option<String> {
        lock(&self.reported).iter().position(|c| c["key"] == json!(key)).map(|i| format!("channel:relay:{}", i + 1))
    }
}

impl Routes for FakeRoutes {
    fn ensure<'a>(&'a self, _p: &'a str, _k: &'a str, _kind: &'a str, _d: &'a str, _g: &'a str) -> BoxFuture<'a, RouteResult<Option<String>>> {
        Box::pin(async { Ok(None) })
    }
    fn channels(&self) -> BoxFuture<'_, RouteResult<Vec<Value>>> {
        Box::pin(async move {
            Ok(lock(&self.reported)
                .iter()
                .enumerate()
                .map(|(i, c)| json!({"ref": format!("channel:relay:{}", i + 1), "ends": [{"provider": "audio_mixers", "key": c["key"], "direction": c["direction"], "gear_name": c["gear_name"], "missing": false}]}))
                .collect())
        })
    }
    fn views<'a>(&'a self, _p: &'a str) -> BoxFuture<'a, RouteResult<Vec<Value>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn report<'a>(&'a self, _p: &'a str, reported: Vec<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { *lock(&self.reported) = reported })
    }
    fn set<'a>(&'a self, _d: &'a str, _s: &'a str) -> BoxFuture<'a, RouteResult<Vec<String>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn clear<'a>(&'a self, _d: &'a str) -> BoxFuture<'a, RouteResult<Vec<String>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn reapply<'a>(&'a self, _p: &'a str) -> BoxFuture<'a, RouteResult<Vec<String>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn salvos<'a>(&'a self, _s: &'a str) -> BoxFuture<'a, RouteResult<Vec<Value>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn save_salvo<'a>(&'a self, _n: &'a str, _d: Vec<String>, _s: &'a str, _sid: Option<i64>) -> BoxFuture<'a, RouteResult<Value>> {
        Box::pin(async { Ok(Value::Null) })
    }
    fn delete_salvo(&self, _sid: i64) -> BoxFuture<'_, RouteResult<()>> {
        Box::pin(async { Ok(()) })
    }
    fn take_salvo(&self, _sid: i64) -> BoxFuture<'_, RouteResult<Vec<String>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn forget<'a>(&'a self, _c: &'a str) -> BoxFuture<'a, RouteResult<()>> {
        Box::pin(async { Ok(()) })
    }
    fn register(&self, provider: &str, api: Arc<dyn RouteProvider>) {
        lock(&self.providers).insert(provider.to_owned(), api);
    }
    fn withdraw(&self, provider: &str) {
        lock(&self.providers).remove(provider);
    }
}

/// Short waits, so a test that runs a desk's connection for real is quick.
pub fn tuning() -> Tuning {
    Tuning {
        connect_timeout: Duration::from_secs(1),
        backoff: [Duration::from_millis(50); 4],
        name_poll: Duration::from_secs(60),
        keepalive: Duration::from_millis(300),
        lost: Duration::from_secs(5),
        pace: Duration::from_millis(1),
        watch_settle: Duration::from_millis(50),
        relay_grace: Duration::from_millis(100),
        ahnet_renew: Duration::from_secs(5),
        ahnet_retry: Duration::from_millis(100),
    }
}

pub struct Rig {
    pub module: Arc<AudioMixers>,
    pub host: Host,
    pub store: Arc<Store>,
    pub board: Arc<Board>,
    pub routes: Arc<FakeRoutes>,
    pub notified: Arc<Mutex<Vec<(String, Vec<i64>)>>>,
}

/// A module with `settings` saved, attached but not started.
pub fn rig(settings: Value) -> Rig {
    rig_with(settings, tuning())
}

/// [`rig`] with other waits.
pub fn rig_with(settings: Value, tuning: Tuning) -> Rig {
    let store = Arc::new(Store(Mutex::new(HashMap::new())));
    lock(&store.0).insert("audio_mixers".to_owned(), clean_settings(&settings));
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    let routes = Arc::new(FakeRoutes::default());
    host.provide("core", ROUTES, Arc::new(RoutesCap(std::sync::Arc::clone(&routes) as _)));
    let module = Arc::new(AudioMixers::with_tuning(tuning));
    module.attach(&host);
    Rig { module, host, store, board, routes, notified: Arc::default() }
}

impl Rig {
    pub async fn start(&self) {
        self.module.start(self.host.clone(), json!({})).await.expect("start");
    }

    pub fn service(&self) -> &Arc<Service> {
        self.module.service().expect("attached")
    }

    /// The crew module is on: it takes a notification and says who it went to.
    pub fn crew_on(&self) {
        let sink = Arc::clone(&self.notified);
        self.host.provide("crew", CREW_NOTIFY, Arc::new(CrewNotify(Box::new(move |message: String, ids: Vec<i64>| {
            let sink = Arc::clone(&sink);
            Box::pin(async move {
                lock(&sink).push((message, ids));
                Some(1)
            })
        }))));
    }

    pub async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.raw(method, uri, body.map_or_else(Vec::new, |b| b.to_string().into_bytes()), "application/json").await
    }

    pub async fn raw(&self, method: Method, uri: &str, body: Vec<u8>, content_type: &str) -> (StatusCode, Value) {
        let req = Request::builder().method(method).uri(uri).header("content-type", content_type).header("host", "relay.local:8443").body(Body::from(body)).expect("request");
        let res = self.module.routes().oneshot(req).await.expect("answer");
        let status = res.status();
        let bytes = res.into_body().collect().await.expect("body").to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
}

/// A desk entry for the settings.
pub fn desk(id: &str, name: &str, model: &str, port: u16) -> Value {
    // Base channel 1, the channel the fake desks' pushes are written for (an Avantis would otherwise default to 12).
    json!({"id": id, "name": name, "model": model, "host": "127.0.0.1", "port": port, "midi_channel": 1})
}

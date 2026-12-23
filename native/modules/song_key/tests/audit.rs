#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The audit findings for Song key out (PRES-32, PRES-33).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use relay_core::future::BoxFuture;
use relay_core::{Authorizer, Host, Module, SettingsStore, Shutdown};
use relay_module_song_key::midiport::{Out, Ports};
use relay_module_song_key::rtp::Timing;
use relay_module_song_key::{key, SongKey};
use serde_json::{json, Value};
use tower::ServiceExt;

struct Store(Mutex<HashMap<String, Value>>);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn save(&self, key: &str, value: &Value) -> Result<(), relay_core::AppError> {
        self.replace(key, value)
    }
    fn replace(&self, key: &str, value: &Value) -> Result<(), relay_core::AppError> {
        self.0.lock().unwrap().insert(key.to_owned(), value.clone());
        Ok(())
    }
    fn add_secret(&self, _key: &str, _field: &str) {}
}

struct NoPorts;

impl Ports for NoPorts {
    fn names(&self) -> Vec<String> {
        Vec::new()
    }
    fn open(&self, _name: &str) -> Option<Box<dyn Out>> {
        None
    }
}

struct Open;

impl Authorizer for Open {
    fn require<'a>(&'a self, _r: &'a Parts, _permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async { Ok(()) })
    }
}

async fn rig(saved: Value) -> (SongKey, Arc<Store>) {
    let store = Arc::new(Store(Mutex::new(HashMap::from([("song_key".to_owned(), saved)]))));
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::new(Open));
    let second = Duration::from_secs(1);
    let module = SongKey::with(Arc::new(NoPorts), second, Timing { invite: second, sync: second, lost: second });
    module.attach(&host);
    module.start(host.clone(), json!({})).await.unwrap();
    (module, store)
}

#[tokio::test]
async fn a_key_that_no_output_took_is_said_to_be_not_sent() {
    let (module, _store) = rig(json!({"midi_port": "Desk"})).await;
    let service = module.service().unwrap();
    service.send(&key::parse("G").unwrap(), "", "Sent by hand").await;
    assert_eq!(service.snapshot()["last"]["missed"], json!(["the MIDI port is not there"]));
    module.stop().await;
}

#[tokio::test]
async fn a_mistyped_host_is_refused_and_the_old_one_kept() {
    let (module, store) = rig(json!({"osc_host": "10.0.0.5"})).await;
    let req = Request::builder().method(Method::PUT).uri("/api/admin/song-key/settings").body(Body::from(json!({"osc_host": "osc://10.0.0.6"}).to_string())).unwrap();
    assert_eq!(module.routes().oneshot(req).await.unwrap().status(), StatusCode::BAD_REQUEST);
    assert_eq!(store.read("song_key").unwrap()["osc_host"], "10.0.0.5");
    module.stop().await;
}

#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! A talkback keyword end to end (#840), over real sockets: words said on a lane flash a panel through the server's own alerts, and reach another
//! product's webhook through the Alert events module. Neither module names the other; only the server knows both.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use axum::response::Response;
use relay_auth::{Auth, Cost};
use relay_core::access::Authorizer;
use relay_core::caps::{
    AlertButtonsCap, AlertEventsCap, OnText, Session, SessionRefused, SessionRequest, Transcription, TranscriptionCap, ALERT_BUTTONS, ALERT_EVENTS, TRANSCRIPTION,
};
use relay_core::future::BoxFuture;
use relay_core::{Host, Module, SettingsStore, Shutdown};
use relay_server::accounts::Accounts;
use relay_server::modcaps::{AlertButtonsForModules, AlertEventsForModules};
use relay_server::pages::Pages;
use relay_server::serve::Conn;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tower::ServiceExt;

#[derive(Default)]
struct Store(Mutex<HashMap<String, Value>>);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn save(&self, key: &str, changes: &Value) -> Result<(), relay_core::AppError> {
        let mut all = self.0.lock().unwrap();
        let entry = all.entry(key.to_owned()).or_insert_with(|| json!({}));
        for (k, v) in changes.as_object().into_iter().flatten() {
            entry[k] = v.clone();
        }
        Ok(())
    }
    fn replace(&self, key: &str, value: &Value) -> Result<(), relay_core::AppError> {
        self.0.lock().unwrap().insert(key.to_owned(), value.clone());
        Ok(())
    }
    fn add_secret(&self, _key: &str, _field: &str) {}
}

#[derive(Default)]
struct Log(Mutex<Vec<(String, String)>>);

impl Authorizer for Log {
    fn require<'a>(&'a self, _r: &'a axum::http::request::Parts, _p: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async { Ok(()) })
    }
    fn note<'a>(&'a self, _r: &'a axum::http::request::Parts, _a: &'a str, _s: &'a str, _t: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
    fn record<'a>(&'a self, action: &'a str, summary: &'a str, _t: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.0.lock().unwrap().push((action.to_owned(), summary.to_owned())) })
    }
}

/// The one thing stood in for: the speech-to-text service. `say` is what it heard.
#[derive(Default)]
struct Ear(Mutex<Option<(OnText, OnText)>>);

impl Ear {
    fn say(&self, text: &str) {
        let (delta, done) = self.0.lock().unwrap().clone().expect("a lane is listening");
        delta(text);
        done(text);
    }
}

struct Silent;

impl Session for Silent {
    fn health(&self) -> Value {
        json!({"state": "connected", "audio_s": 0.0})
    }
    fn state(&self) -> (&'static str, Option<String>) {
        ("connected", None)
    }
    fn audio(&self) -> Value {
        json!({})
    }
    fn backend(&self) -> Value {
        json!({})
    }
    fn language(&self) -> String {
        String::new()
    }
    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

impl Transcription for Ear {
    fn demo(&self) -> bool {
        false
    }
    fn environment(&self) -> Value {
        json!({})
    }
    fn main_billed(&self) -> Value {
        json!({})
    }
    fn idle_audio(&self) -> Value {
        json!({})
    }
    fn plan(&self, _backend: &str, _language: &str) -> Result<Value, SessionRefused> {
        Ok(json!({"label": "Test"}))
    }
    fn open(&self, request: SessionRequest) -> BoxFuture<'_, Result<Arc<dyn Session>, SessionRefused>> {
        *self.0.lock().unwrap() = Some((request.on_delta, request.on_final));
        Box::pin(async { Ok(Arc::new(Silent) as Arc<dyn Session>) })
    }
}

/// Read from `stream` into `got` until it holds `want`.
async fn read_until(stream: &mut TcpStream, got: &mut String, want: &str) {
    let mut chunk = [0u8; 2048];
    while !got.contains(want) {
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk)).await.unwrap_or_else(|_| panic!("no {want} in {got}")).unwrap();
        assert!(n > 0, "closed before {want}: {got}");
        got.push_str(&String::from_utf8_lossy(&chunk[..n]));
    }
}

async fn request(to: SocketAddr, head: &str, body: &str) -> TcpStream {
    let mut stream = TcpStream::connect(to).await.unwrap();
    let wire = format!("{head} HTTP/1.1\r\nHost: {to}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    stream.write_all(wire.as_bytes()).await.unwrap();
    stream
}

#[tokio::test(flavor = "multi_thread")]
async fn a_word_said_on_talkback_flashes_a_panel_and_reaches_a_webhook() {
    let dir = std::env::temp_dir().join(format!("relay-keyword-alerts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), "{}").unwrap();
    // Talkback keeps its saved names here, not in this computer's own Relay folder. This test has its own process (nextest).
    std::env::set_var("RELAY_HOME", &dir);

    // the server's own alerts and panels, on a real database and a real port
    let auth = Auth::open(&dir.join("relay.db"), Cost::fast()).await.unwrap();
    let pool = auth.pool().clone();
    let accounts = Accounts::new(auth, Pages::new(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app")), dir.join("config.json"));
    let shutdown = Shutdown::new();
    let api = relay_server::show::start(pool, accounts, Arc::new(relay_config::Settings::new(&dir.join("config.json"))), shutdown.clone()).await.expect("the tables are there");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = listener.local_addr().unwrap();
    let conn = Conn { peer: "192.168.1.50:5000".parse().unwrap(), local_port: 8000, secure: false };
    let routes = relay_server::show::routes(Arc::clone(&api)).layer(axum::Extension(conn));
    tokio::spawn(async move { axum::serve(listener, routes).await });

    let panel = "0000000000000000000000000000000a";
    let mut got = String::new();
    let mut checkin = request(server, "POST /api/panels/checkin", &json!({"id": panel, "name": "Wedge", "version": "0.5.0", "scripts": ["latin"], "feeds": [{"stream": "alert"}]}).to_string()).await;
    read_until(&mut checkin, &mut got, "interval_s").await;
    api.alerts.save(&json!({"auto_stop_s": 60, "buttons": [{"name": "Stage", "panels": [panel]}]})).unwrap();
    let button = api.alerts.settings()["buttons"][0]["id"].as_str().unwrap().to_owned();
    let mut flashes = request(server, &format!("GET /api/panels/{panel}/events"), "").await;
    let mut seen = String::new();
    read_until(&mut flashes, &mut seen, "text/event-stream").await;

    // another product's webhook
    let hook = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/talk", hook.local_addr().unwrap());

    // the two modules, as the server wires them
    let store = Arc::new(Store::default());
    store.replace("talkback", &json!({
        "lanes": [{"id": "production", "name": "Production", "lane": 3}],
        "alerts": [{"id": "cue", "name": "Cue", "phrases": ["stand by"], "share": true, "action": {"kind": "flash", "target": button}}],
    })).unwrap();
    store.replace("alert_events", &json!({"webhook": {"enabled": true, "url": url}, "keywords": true})).unwrap();
    let host = Host::new(shutdown.clone()).with_store(Arc::clone(&store) as _);
    let log = Arc::new(Log::default());
    host.set_authorizer(Arc::clone(&log) as _);
    let ear = Arc::new(Ear::default());
    host.provide("core", TRANSCRIPTION, Arc::new(TranscriptionCap(Arc::clone(&ear) as _)));
    host.provide("core", ALERT_BUTTONS, Arc::new(AlertButtonsCap(Arc::new(AlertButtonsForModules(Arc::clone(&api.alerts))))));
    host.provide("core", ALERT_EVENTS, Arc::new(AlertEventsCap(Arc::new(AlertEventsForModules(Arc::clone(&api.alerts))))));
    let modules: Vec<Arc<dyn Module>> = relay_server::modules::all().into_iter().filter(|m| ["talkback", "alert_events"].contains(&m.manifest().id)).collect();
    assert_eq!(modules.len(), 2);
    for module in &modules {
        module.attach(&host);
        module.start(host.clone(), json!({})).await.unwrap();
    }
    let talkback = modules.iter().find(|m| m.manifest().id == "talkback").unwrap();
    let start = Request::post("/api/admin/talkback/start").body(Body::empty()).unwrap();
    assert!(talkback.routes().oneshot(start).await.unwrap().status().is_success());

    ear.say("Camera two, stand by.");

    read_until(&mut flashes, &mut seen, "\"type\": \"alert\"").await;
    assert!(seen.contains("\"to\": \"Stage\"") && seen.contains("\"from\": \"Talkback\""), "{seen}");
    assert!(!seen.contains("Camera two"), "the words said never reach a screen: {seen}");

    // the webhook is told of the alert it raised, and of the keyword
    let mut posted = String::new();
    while !posted.contains("keyword.heard") {
        let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), hook.accept()).await.expect("a post arrives").unwrap();
        let mut one = String::new();
        read_until(&mut stream, &mut one, "\"at\":").await;
        read_until(&mut stream, &mut one, "}").await;
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
        posted.push_str(&one);
    }
    assert!(posted.contains("\"matched\":\"stand by\"") && posted.contains("\"line\":\"Camera two, stand by.\""), "{posted}");

    let wrote = tokio::time::timeout(Duration::from_secs(5), async {
        while !log.0.lock().unwrap().iter().any(|(a, s)| a == "talkback.alert_action" && s.ends_with("Raised an alert.")) {
            tokio::time::sleep(Duration::from_millis(5)).await; // allow-sleep: the poll interval of a wait_for
        }
    });
    wrote.await.expect("the action is in the audit log");

    for module in &modules {
        module.stop().await;
    }
    shutdown.trigger();
    let _ = std::fs::remove_dir_all(&dir);
}

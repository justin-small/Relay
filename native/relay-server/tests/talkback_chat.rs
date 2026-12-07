#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Talkback in crew chat end to end (#716), over real sockets with both real modules: a read-only channel per lane a person is on, each line once and
//! in order across a reconnect, and nothing of the talk written anywhere. Neither module names the other; only the server knows both.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use relay_core::access::{Authorizer, Caller};
use relay_core::caps::{OnText, Session, SessionRefused, SessionRequest, Transcription, TranscriptionCap, TRANSCRIPTION};
use relay_core::future::BoxFuture;
use relay_core::{Host, Module, SettingsStore, Shutdown};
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

/// Accounts by the `x-user` header: 2 and 3 may use the chat and read talkback; 4 may use the chat only. 3 also moderates.
struct People;

fn caller_of(id: i64) -> Caller {
    let permissions: &[&str] = match id {
        2 => &["crew.chat", "talkback.read"],
        3 => &["crew.chat", "crew.moderate", "talkback.read"],
        4 => &["crew.chat"],
        _ => &[],
    };
    Caller { id, username: format!("user{id}"), permissions: permissions.iter().map(|p| (*p).to_owned()).collect(), ..Caller::default() }
}

fn asking(parts: &Parts) -> Option<Caller> {
    parts.headers.get("x-user")?.to_str().ok()?.parse().ok().map(caller_of)
}

impl Authorizer for People {
    fn require<'a>(&'a self, r: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        // The talkback admin routes are the test's own doing, with no x-user.
        let ok = asking(r).is_none_or(|c| c.can(permission));
        Box::pin(async move { if ok { Ok(()) } else { Err(StatusCode::FORBIDDEN.into_response()) } })
    }
    fn caller<'a>(&'a self, r: &'a Parts) -> BoxFuture<'a, Option<Caller>> {
        Box::pin(async move { asking(r) })
    }
    fn user_can<'a>(&'a self, id: i64, permission: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { caller_of(id).can(permission) })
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

async fn get(to: SocketAddr, path: &str, user: i64, more: &str) -> TcpStream {
    let mut stream = TcpStream::connect(to).await.unwrap();
    let wire = format!("GET {path} HTTP/1.1\r\nHost: {to}\r\nx-user: {user}\r\nConnection: close\r\n{more}\r\n");
    stream.write_all(wire.as_bytes()).await.unwrap();
    stream
}

/// The whole of an answer that ends.
async fn answer(to: SocketAddr, path: &str, user: i64) -> String {
    let mut got = String::new();
    let mut stream = get(to, path, user, "").await;
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_string(&mut got)).await.expect("an answer").unwrap();
    got
}

/// Every file under `dir` that holds `text`.
fn holding(dir: &Path, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(holding(&path, text));
        } else if std::fs::read(&path).unwrap().windows(text.len()).any(|w| w == text.as_bytes()) {
            found.push(path.display().to_string());
        }
    }
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lanes_talk_is_a_read_only_chat_channel_for_its_members_only() {
    let dir = std::env::temp_dir().join(format!("relay-talkback-chat-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Talkback keeps its saved names here, not in this computer's own Relay folder. This test has its own process (nextest).
    std::env::set_var("RELAY_HOME", &dir);
    let auth = relay_auth::Auth::open(&dir.join("relay.db"), relay_auth::Cost::fast()).await.unwrap();

    let store = Arc::new(Store::default());
    store.replace("talkback", &json!({
        "lanes": [{"id": "production", "name": "Production", "lane": 3}, {"id": "audio", "name": "Audio", "lane": 4}],
        // 4 is on the lane but may not read talkback; 3 moderates the chat but is on no lane.
        "members": {"production": [2, 4]},
    })).unwrap();
    let shutdown = Shutdown::new();
    let host = Host::new(shutdown.clone()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::new(People));
    host.provide("core", relay_core::screens::DB, Arc::new(auth.pool().clone()));
    let ear = Arc::new(Ear::default());
    host.provide("core", TRANSCRIPTION, Arc::new(TranscriptionCap(Arc::clone(&ear) as _)));
    let modules: Vec<Arc<dyn Module>> = relay_server::modules::all().into_iter().filter(|m| ["talkback", "crew"].contains(&m.manifest().id)).collect();
    assert_eq!(modules.len(), 2);
    for module in &modules {
        module.attach(&host);
        module.start(host.clone(), json!({})).await.unwrap();
    }
    let talkback = modules.iter().find(|m| m.manifest().id == "talkback").unwrap();
    let crew = modules.iter().find(|m| m.manifest().id == "crew").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = listener.local_addr().unwrap();
    let routes = crew.routes();
    tokio::spawn(async move { axum::serve(listener, routes).await });
    let start = Request::post("/api/admin/talkback/lanes/production/start").body(Body::empty()).unwrap();
    assert!(talkback.routes().oneshot(start).await.unwrap().status().is_success());

    // The channel is there for the member, and for nobody else.
    let channels = answer(server, "/crew/api/chat/channels", 2).await;
    assert!(channels.contains("talkback:production") && channels.contains("Talkback: Production") && !channels.contains("Audio"), "{channels}");
    for other in [3, 4] {
        let channels = answer(server, "/crew/api/chat/channels", other).await;
        assert!(channels.contains("\"team\"") && !channels.contains("talkback:"), "{other}: {channels}");
        let refused = answer(server, "/crew/api/chat/talkback?lane=production", other).await;
        assert!(refused.starts_with("HTTP/1.1 404"), "{other}: {refused}");
    }
    for lane in ["audio", "nowhere", ""] {
        let refused = answer(server, &format!("/crew/api/chat/talkback?lane={lane}"), 2).await;
        assert!(refused.starts_with("HTTP/1.1 404"), "{lane}: {refused}");
    }

    // Lines said before and while the channel is open arrive.
    ear.say("zebra one");
    let mut first = get(server, "/crew/api/chat/talkback?lane=production", 2, "").await;
    let mut got = String::new();
    read_until(&mut first, &mut got, "zebra one").await;
    ear.say("zebra two");
    read_until(&mut first, &mut got, "\"seq\":2").await;
    let last = got.rsplit("id: ").next().unwrap().lines().next().unwrap().to_owned();
    drop(first);

    // A reconnect is told only what it missed, each line once and in order.
    ear.say("zebra three");
    ear.say("zebra four");
    let mut again = get(server, "/crew/api/chat/talkback?lane=production", 2, &format!("Last-Event-ID: {last}\r\n")).await;
    let mut got = String::new();
    read_until(&mut again, &mut got, "\"speakers\"").await;
    ear.say("zebra five");
    read_until(&mut again, &mut got, "\"seq\":5").await;
    let lines: Vec<u64> = got.lines().filter_map(|l| l.strip_prefix("data: ")).filter_map(|d| serde_json::from_str::<Value>(d).ok()).filter(|e| e["type"] == "line").map(|e| e["seq"].as_u64().unwrap()).collect();
    assert_eq!(lines, [3, 4, 5], "{got}");

    // Read-only, and not kept: no history, no posting, no notification, and the words are in no file of the server's.
    let history = answer(server, "/crew/api/chat/history?channel=talkback:production", 2).await;
    assert!(history.starts_with("HTTP/1.1 403"), "{history}");
    for (path, body) in [("send", json!({"channel": "talkback:production", "body": "hello"})), ("push", json!({"channel": "talkback:production", "on": true}))] {
        let method = if path == "send" { "POST" } else { "PUT" };
        let request = Request::builder().method(method).uri(format!("/crew/api/chat/{path}")).header("x-user", "2").header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
        let status = crew.routes().oneshot(request).await.unwrap().status();
        assert!(status.is_client_error(), "{path}: {status}");
    }
    assert_eq!(holding(&dir, "zebra"), Vec::<String>::new());

    // Taken off the lane: the open stream ends and the channel goes.
    let off = Request::put("/api/admin/talkback/lanes/production/members").header("content-type", "application/json").body(Body::from(r#"{"members": []}"#)).unwrap();
    assert!(talkback.routes().oneshot(off).await.unwrap().status().is_success());
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), again.read_to_end(&mut rest)).await.expect("the stream ends").unwrap();
    assert!(!answer(server, "/crew/api/chat/channels", 2).await.contains("talkback:"));

    // Talkback off: no talkback channel, and the chat is as it was.
    let on = Request::put("/api/admin/talkback/lanes/production/members").header("content-type", "application/json").body(Body::from(r#"{"members": [2]}"#)).unwrap();
    assert!(talkback.routes().oneshot(on).await.unwrap().status().is_success());
    assert!(answer(server, "/crew/api/chat/channels", 2).await.contains("talkback:production"));
    talkback.stop().await;
    host.withdraw_all("talkback");
    let channels = answer(server, "/crew/api/chat/channels", 2).await;
    assert!(channels.contains("\"team\"") && !channels.contains("talkback:"), "{channels}");
    assert!(answer(server, "/crew/api/chat/talkback?lane=production", 2).await.starts_with("HTTP/1.1 404"));

    crew.stop().await;
    shutdown.trigger();
    let _ = std::fs::remove_dir_all(&dir);
}

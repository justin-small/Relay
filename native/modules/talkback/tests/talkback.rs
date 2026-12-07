#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Talkback (`tests/test_talkback.py` ported): the settings, the refusals (no lane, no key, rehearsal, no lane to open), text arriving, the cost beside the main
//! feed's, a restart, following the captions' backend and language, the lines other modules ask for, and the admin routes with the module on and off.
//!
//! The transcription service is a [`Transcription`] of this test's own, as a module registers a backend: it records what a session was asked to listen to and
//! says what it is told to. Everything of Talkback's is real.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::caps::{
    ScheduleWindowsCap, Session, SessionRefused, SessionRequest, TalkbackLines, Transcription, TranscriptionCap, SCHEDULE_WINDOWS, TALKBACK_LINES, TRANSCRIPTION,
};
use relay_core::future::BoxFuture;
use relay_core::schedules::Window;
use relay_core::{Authorizer, HealthState, Host, Module, SettingsStore, Shutdown};
use relay_module_talkback::service::{start_message, Lane, Refused};
use relay_module_talkback::settings::clean_settings;
use relay_module_talkback::Talkback;
use serde_json::{json, Value};
use tower::ServiceExt;

const A: &str = "/api/admin/talkback";

// ------------------------------------------------------------------ the settings
#[test]
fn cleans_settings() {
    let one = |lane: Value| clean_settings(&lane)["lanes"][0].clone();
    assert_eq!(clean_settings(&Value::Null), json!({"lanes": [stored(0, "")]}), "the defaults are one lane named Talkback with no bus lane, the captions' backend and language");
    let lanes: Vec<i64> = [json!(0), json!(33), json!(-1), json!(true), json!("4"), json!(7), json!(3.0), json!(32)].iter().map(|n| one(json!({"lane": n}))["lane"].as_i64().unwrap()).collect();
    assert_eq!(lanes, [0, 0, 0, 0, 0, 7, 0, 32], "a lane outside 1 to 32 is no lane");
    assert_eq!(one(json!({"backend": " TbFake ", "source_language": "NOWHERE"})), stored(0, "tbfake"), "a backend is kept lower case and a language only when it exists");
    assert_eq!(one(json!({"lane": 9, "junk": 1})), stored(9, ""), "only what the module allows is kept");
    assert_eq!(one(json!({"backend": "x".repeat(60)}))["backend"].as_str().unwrap().len(), 40, "a backend is cut at 40");
    assert_eq!(one(json!({"source_language": "ENGLISH"}))["source_language"], json!("ENGLISH"));
}

/// A lane as the module saves it: the one an older config became (id and name `Talkback`'s own), on bus lane `lane`, with `backend`.
fn stored(lane: i64, backend: &str) -> Value {
    json!({"id": "talkback", "name": "Talkback", "lane": lane, "backend": backend, "source_language": "", "shared_ok": false, "follow": false, "lead_min": 15, "stop_min": 0, "also_stop": false})
}

fn lanes_of(list: &[Value]) -> Value {
    json!({"lanes": list})
}

fn lane_entry(id: &str, name: &str, lane: i64) -> Value {
    json!({"id": id, "name": name, "lane": lane, "backend": "tbfake", "source_language": "", "shared_ok": false, "follow": false, "lead_min": 15, "stop_min": 0, "also_stop": false})
}

// ------------------------------------------------------------------ what the module is given
struct Store(Mutex<HashMap<String, Value>>);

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

#[derive(Default)]
struct Board {
    notes: Mutex<Vec<(String, String)>>,
    /// What the module wrote to the audit log on its own (`Host::record`): action, summary, target.
    records: Mutex<Vec<(String, String, String)>>,
    refuse: Mutex<Vec<&'static str>>,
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
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, _s: &'a str, target: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.notes.lock().unwrap_or_else(PoisonError::into_inner).push((action.to_owned(), target.to_owned())) })
    }
    fn record<'a>(&'a self, a: &'a str, s: &'a str, t: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.records.lock().unwrap_or_else(PoisonError::into_inner).push((a.to_owned(), s.to_owned(), t.to_owned())) })
    }
}

/// A transcription backend that never leaves the machine: $1 a second, so cost is easy to read.
struct FakeSession {
    request_on_delta: relay_core::caps::OnText,
    request_on_final: relay_core::caps::OnText,
    backend: String,
    language: String,
    audio_s: Mutex<f64>,
    reconnects: AtomicU64,
    stopped: AtomicBool,
    /// The bus lane it was opened on.
    bus_lane: usize,
    /// The session's connection has failed.
    failed: AtomicBool,
}

impl FakeSession {
    fn say(&self, text: &str) {
        (self.request_on_delta)(text);
        (self.request_on_final)(text);
    }
    fn sent(&self, seconds: f64) {
        *self.audio_s.lock().unwrap() += seconds;
    }
}

impl Session for FakeSession {
    fn health(&self) -> Value {
        let s = *self.audio_s.lock().unwrap();
        json!({"name": "talkback", "state": "connected", "reconnects": self.reconnects.load(Ordering::SeqCst), "audio_s": s, "price_per_hour": 3600.0, "cost_usd": s})
    }
    fn state(&self) -> (&'static str, Option<String>) {
        if self.failed.load(Ordering::SeqCst) { ("error", Some("The transcription socket dropped.".to_owned())) } else { ("connected", None) }
    }
    fn audio(&self) -> Value {
        json!({"running": !self.stopped.load(Ordering::SeqCst), "device": "Lane"})
    }
    fn backend(&self) -> Value {
        json!({"id": self.backend, "label": "Fake", "warning": null, "price_per_hour": 3600.0})
    }
    fn language(&self) -> String {
        self.language.clone()
    }
    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move { self.stopped.store(true, Ordering::SeqCst) })
    }
}

#[derive(Default)]
struct Service {
    demo: AtomicBool,
    /// The key the chosen backend lacks, if any.
    missing_key: Mutex<Option<&'static str>>,
    /// Why the lane cannot be opened, if it cannot.
    no_capture: Mutex<Option<String>>,
    asked: Mutex<Vec<(usize, String, String)>>,
    sessions: Mutex<Vec<Arc<FakeSession>>>,
    main: Mutex<Value>,
    /// How many sessions may be open at once.
    max: AtomicUsize,
}

impl Service {
    fn last(&self) -> Arc<FakeSession> {
        self.sessions.lock().unwrap().last().cloned().expect("a session was opened")
    }
    /// The newest session opened on bus lane `lane`.
    fn on(&self, lane: usize) -> Arc<FakeSession> {
        self.sessions.lock().unwrap().iter().rev().find(|s| s.bus_lane == lane).cloned().expect("a session was opened on that lane")
    }
}

impl Transcription for Service {
    fn demo(&self) -> bool {
        self.demo.load(Ordering::SeqCst)
    }
    fn environment(&self) -> Value {
        json!({"lanes": [{"lane": 3, "name": "Talkback"}, {"lane": 4, "name": "Room"}], "max_lane": 32, "bus_running": true,
               "backends": [{"id": "tbfake", "label": "Fake", "available": true}, {"id": "tbkey", "label": "Keyed", "available": false}],
               "main_backend": "scribe", "source_language": "ENGLISH"})
    }
    fn main_billed(&self) -> Value {
        self.main.lock().unwrap().clone()
    }
    fn idle_audio(&self) -> Value {
        json!({"running": false})
    }
    fn max_sessions(&self) -> usize {
        self.max.load(Ordering::SeqCst)
    }
    fn plan(&self, backend: &str, _language: &str) -> Result<Value, SessionRefused> {
        match *self.missing_key.lock().unwrap() {
            Some(key) => Err(SessionRefused { key, message: start_message(key).unwrap().to_owned() }),
            None => Ok(json!({"label": "Fake", "price_per_hour": 3600.0, "warning": if backend == "tbkey" { json!("Keyed needs a key, so Fake is used.") } else { Value::Null }})),
        }
    }
    fn open(&self, request: SessionRequest) -> BoxFuture<'_, Result<Arc<dyn Session>, SessionRefused>> {
        Box::pin(async move {
            if let Some(message) = self.no_capture.lock().unwrap().clone() {
                return Err(SessionRefused { key: "capture", message });
            }
            self.asked.lock().unwrap().push((request.lane, request.backend.clone(), request.language.clone()));
            let s = Arc::new(FakeSession {
                request_on_delta: request.on_delta,
                request_on_final: request.on_final,
                backend: if request.backend.is_empty() { "scribe".to_owned() } else { request.backend },
                language: if request.language.is_empty() { "ENGLISH".to_owned() } else { request.language },
                audio_s: Mutex::new(0.0),
                reconnects: AtomicU64::new(0),
                stopped: AtomicBool::new(false),
                bus_lane: request.lane,
                failed: AtomicBool::new(false),
            });
            self.sessions.lock().unwrap().push(Arc::clone(&s));
            Ok(s as Arc<dyn Session>)
        })
    }
}

struct Rig {
    module: Arc<Talkback>,
    host: Host,
    store: Arc<Store>,
    board: Arc<Board>,
    service: Arc<Service>,
}

fn rig() -> Rig {
    let store = Arc::new(Store(Mutex::new(HashMap::new())));
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    let service = Arc::new(Service { main: Mutex::new(json!({"running": false, "audio_s": 0.0, "cost_usd": null})), max: AtomicUsize::new(4), ..Service::default() });
    host.provide("core", TRANSCRIPTION, Arc::new(TranscriptionCap(std::sync::Arc::clone(&service) as _)));
    let module = Arc::new(Talkback::new());
    module.attach(&host);
    Rig { module, host, store, board, service }
}

impl Rig {
    async fn start_module(&self) {
        self.module.start(self.host.clone(), json!({})).await.expect("start");
    }
    fn settings(&self, v: Value) {
        self.store.replace("talkback", &v).unwrap();
    }
    /// The first lane: the one an older config means, and what the tests of one lane drive.
    fn engine(&self) -> Arc<Lane> {
        self.module.service().unwrap().first()
    }
    fn all(&self) -> &Arc<relay_module_talkback::service::Service> {
        self.module.service().unwrap()
    }
    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let req = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("host", "relay.local:8443").body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        let res = self.module.routes().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
}

fn refusal(r: Result<Value, Refused>) -> Option<&'static str> {
    r.err().map(|e| e.key)
}

// ------------------------------------------------------------------ tests
#[tokio::test(flavor = "multi_thread")]
async fn a_start_that_cannot_go_ahead_says_why() {
    let r = rig();
    // before the module is on there is nothing to start
    assert_eq!(refusal(r.engine().start().await), Some("no_loop"));
    r.start_module().await;

    assert_eq!(refusal(r.engine().start().await), Some("no_lane"), "no lane chosen: refused");
    assert!(r.engine().status()["error"].as_str().unwrap().contains("lane"), "the sentence is shown in status");
    r.settings(json!({"lane": 3, "backend": "tbkey"}));
    *r.service.missing_key.lock().unwrap() = Some("no_vercel_key");
    assert_eq!(refusal(r.engine().start().await), Some("no_vercel_key"), "a backend whose key is missing names it");
    assert_eq!(r.engine().status()["error"], json!(start_message("no_vercel_key").unwrap()));

    *r.service.missing_key.lock().unwrap() = None;
    r.service.demo.store(true, Ordering::SeqCst);
    assert_eq!(refusal(r.engine().start().await), Some("rehearsal"), "rehearsal mode refuses, like the main engine");
    assert_eq!(r.engine().status()["error"], Value::Null, "and leaves no sticky error");
    assert!(r.service.sessions.lock().unwrap().is_empty(), "and opened no session");
    r.service.demo.store(false, Ordering::SeqCst);

    *r.service.no_capture.lock().unwrap() = Some("The audio bus is not running.".to_owned());
    let e = r.engine().start().await.unwrap_err();
    assert_eq!((e.key, e.sentence()), ("capture", "The talkback lane could not be opened. Check the audio bus is on and a mic is patched to it."), "with the audio bus off it is the capture's own refusal");
    assert_eq!(r.engine().status()["error"], json!("The audio bus is not running."));
    assert_eq!(r.engine().status()["running"], json!(false), "a refused start leaves it stopped");
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Error, "The audio bus is not running."));
}

#[tokio::test(flavor = "multi_thread")]
async fn talkback_text_arrives_and_is_told_to_others() {
    let r = rig();
    r.start_module().await;
    r.settings(json!({"lane": 3, "backend": "tbfake"}));
    let heard = Arc::new(Mutex::new(Vec::<Value>::new()));
    let sink = Arc::clone(&heard);
    let lines = r.host.using::<TalkbackLines>(TALKBACK_LINES).expect("it offers its lines to other modules");
    let leave = (lines.subscribe)(Box::new(move |e| sink.lock().unwrap().push(e.clone())));

    let st = r.engine().start().await.unwrap();
    assert_eq!((st["running"].clone(), st["lane"].clone(), st["backend"]["id"].clone()), (json!(true), json!(3), json!("tbfake")), "running on its lane and backend");
    assert_eq!(r.service.asked.lock().unwrap().clone(), vec![(3, "tbfake".to_owned(), String::new())]);
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Ok, "Listening to the talkback mic"));

    r.service.last().say("Camera two, tight on the pastor.");
    let texts = |v: Vec<Value>| v.iter().map(|l| l["text"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    assert_eq!(texts(r.engine().recent(50)), ["Camera two, tight on the pastor."], "the line is kept");
    assert_eq!(heard.lock().unwrap().iter().map(|e| e["type"].as_str().unwrap().to_owned()).collect::<Vec<_>>(), ["delta", "line"], "and told to listeners as a delta, then a line");
    assert_eq!(heard.lock().unwrap()[1]["seq"], json!(1));
    assert_eq!((lines.recent)(50)[0]["text"], json!("Camera two, tight on the pastor."), "the lines other modules ask for are the same ones");
    assert!((lines.recent)(50)[0]["ts"].as_f64().unwrap() > 1.0e9, "with the time they were said");

    // an empty line is not kept, and ends the open one
    let before = heard.lock().unwrap().len();
    r.service.last().say("   ");
    assert_eq!(r.engine().recent(50).len(), 1);
    assert_eq!(r.engine().status()["partial"], json!(""));
    assert_eq!(heard.lock().unwrap().len(), before + 1, "only the delta is told");

    // the open line grows, and is cut at the end
    let s = r.service.last();
    (s.request_on_delta)("one ");
    (s.request_on_delta)("two");
    assert_eq!(r.engine().status()["partial"], json!("one two"));
    (s.request_on_delta)(&"é".repeat(2500));
    assert_eq!(r.engine().status()["partial"].as_str().unwrap().chars().count(), 2000, "the newest 2000 characters");
    (s.request_on_final)(&format!("  {}  ", "é".repeat(2500)));
    assert_eq!(r.engine().recent(50).last().unwrap()["text"].as_str().unwrap().chars().count(), 2000, "a line is cut at 2000 characters");

    // a listener that has left hears no more, and one that fails stops nothing
    leave();
    let n = heard.lock().unwrap().len();
    s.say("After.");
    assert_eq!(heard.lock().unwrap().len(), n, "a listener that left hears no more");
    let _ = (lines.subscribe)(Box::new(|_| panic!("a listener's fault")));
    s.say("Still here.");
    assert_eq!(r.engine().recent(50).last().unwrap()["text"], json!("Still here."), "a failing listener never stops the session");

    // the ring keeps 200 lines, the newest
    for i in 0..210 {
        s.say(&format!("line {i}"));
    }
    let all = r.engine().recent(1000);
    assert_eq!((all.len(), all.last().unwrap()["text"].clone()), (200, json!("line 209")));
    assert_eq!(r.engine().recent(0).len(), 1, "at least one is asked for");
    assert!(all.windows(2).all(|w| w[0]["seq"].as_u64() < w[1]["seq"].as_u64()), "in order");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_word_reaches_every_consumer_unchanged() {
    // The captions' word blocklist is not applied to Talkback (#847): one path, so every consumer sees the same text.
    let r = rig();
    r.start_module().await;
    r.settings(json!({"lane": 3, "backend": "tbfake"}));
    let heard = Arc::new(Mutex::new(Vec::<Value>::new()));
    let sink = Arc::clone(&heard);
    let lines = r.host.using::<TalkbackLines>(TALKBACK_LINES).unwrap();
    let _leave = (lines.subscribe)(Box::new(move |e| sink.lock().unwrap().push(e.clone())));
    r.engine().start().await.unwrap();
    let said = "Damn, camera two lost the shot.";
    r.service.last().say(said);

    let text = |v: &Value| v["text"].as_str().unwrap().to_owned();
    assert_eq!(text(&r.engine().recent(50)[0]), said, "recent");
    assert_eq!(text(&(lines.recent)(50)[0]), said, "talkback.lines recent");
    assert_eq!(heard.lock().unwrap().iter().filter(|e| e["type"] == "line").map(text).collect::<Vec<_>>(), [said], "the line event");
    assert_eq!(heard.lock().unwrap().iter().filter(|e| e["type"] == "delta").map(text).collect::<Vec<_>>(), [said], "the open line");
    let (_, state) = r.send(Method::GET, A, None).await;
    assert_eq!(text(&state["lines"][0]), said, "the admin state");
    let (_, state) = r.send(Method::GET, &format!("{A}?since=0"), None).await;
    assert_eq!(text(&state["lines"][0]), said, "a catch-up");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reconnect_gets_what_it_missed() {
    let r = rig();
    r.start_module().await;
    r.settings(json!({"lane": 3, "backend": "tbfake"}));
    r.engine().start().await.unwrap();
    let s = r.service.last();
    for i in 1..=5 {
        s.say(&format!("line {i}"));
    }
    let texts = |state: &Value| state["lines"].as_array().unwrap().iter().map(|l| l["text"].as_str().unwrap().to_owned()).collect::<Vec<_>>();

    let (_, state) = r.send(Method::GET, A, None).await;
    let epoch = state["epoch"].as_str().unwrap().to_owned();
    assert_eq!((state["last_seq"].clone(), state["catchup"].clone()), (json!(5), Value::Null), "the page learns the newest id and the epoch");
    assert_eq!((state["lines"][0]["id"].clone(), state["lines"][0]["ts"].as_f64().is_some()), (json!(1), true), "each line has an id and a time");

    // a reconnect that saw line 3 gets lines 4 and 5, once, in order
    let (status, state) = r.send(Method::GET, &format!("{A}?since=3&epoch={epoch}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((texts(&state), state["catchup"].clone()), (vec!["line 4".to_owned(), "line 5".to_owned()], json!({"since": 3, "lost": 0, "reset": false})));
    let (_, state) = r.send(Method::GET, &format!("{A}?since=5&epoch={epoch}"), None).await;
    assert_eq!(texts(&state), Vec::<String>::new(), "a client that is up to date is given nothing");

    // one that is older than the ring is told how many it lost
    for i in 6..=210 {
        s.say(&format!("line {i}"));
    }
    let (_, state) = r.send(Method::GET, &format!("{A}?since=3&epoch={epoch}"), None).await;
    assert_eq!((state["catchup"].clone(), state["lines"].as_array().unwrap().len(), state["lines"][0]["id"].clone()), (json!({"since": 3, "lost": 7, "reset": false}), 200, json!(11)), "lines 4 to 10 left the ring");

    // another epoch (the server restarted), or an id ahead of anything said, starts over
    let (_, state) = r.send(Method::GET, &format!("{A}?since=3&epoch=elsewhere"), None).await;
    assert_eq!((state["catchup"]["reset"].clone(), state["lines"].as_array().unwrap().len()), (json!(true), 200));
    let (_, state) = r.send(Method::GET, &format!("{A}?since=9999"), None).await;
    assert_eq!(state["catchup"]["reset"], json!(true));
    assert_eq!(r.send(Method::GET, &format!("{A}?since=abc"), None).await.0, StatusCode::BAD_REQUEST, "an id that is not a number is refused");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cost_restart_and_the_captions_beside_it() {
    let r = rig();
    r.start_module().await;
    r.settings(json!({"lane": 3, "backend": "tbfake"}));
    r.engine().start().await.unwrap();
    let first = r.service.last();
    first.sent(2.0);
    *r.service.main.lock().unwrap() = json!({"running": true, "audio_s": 5.5, "cost_usd": 0.0006});
    let st = r.engine().status();
    assert_eq!(st["billed"], json!({"audio_s": 2.0, "cost_usd": 2.0}));
    assert_eq!(st["main_billed"], json!({"running": true, "audio_s": 5.5, "cost_usd": 0.0006}), "status shows talkback's time beside the main feed's");
    first.reconnects.store(1, Ordering::SeqCst);
    assert_eq!(r.engine().status()["session"]["reconnects"], json!(1), "a reconnect is counted");

    let st = r.engine().restart().await.unwrap();
    assert_eq!(r.service.sessions.lock().unwrap().len(), 2, "a restart opens a new session");
    assert!(first.stopped.load(Ordering::SeqCst), "and closes the old one");
    assert_eq!((st["running"].clone(), st["billed"].clone()), (json!(true), json!({"audio_s": 2.0, "cost_usd": 2.0})), "and keeps what was billed so far");
    r.service.last().sent(0.25);
    assert_eq!(r.engine().status()["billed"], json!({"audio_s": 2.3, "cost_usd": 2.25}), "seconds to a tenth, cost to a hundredth of a cent");

    let st = r.engine().stop().await;
    assert_eq!((st["running"].clone(), st["session"].clone(), st["backend"].clone(), st["billed"]["audio_s"].clone()), (json!(false), Value::Null, Value::Null, json!(2.3)), "stopping keeps the billing");
    assert_eq!(r.engine().restart().await.unwrap()["running"], json!(false), "restarting what is stopped does not start it");
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Idle, "Not running"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_without_a_price_has_no_cost() {
    let r = rig();
    r.start_module().await;
    assert_eq!(r.engine().status()["billed"], json!({"audio_s": 0.0, "cost_usd": null}), "nothing streamed, no cost");
    assert_eq!(r.engine().status()["audio"], json!({"running": false}), "the tap at rest, not nothing");
}

#[tokio::test(flavor = "multi_thread")]
async fn it_follows_the_captions_until_told_otherwise() {
    let r = rig();
    r.start_module().await;
    r.settings(json!({"lane": 3}));
    let st = r.engine().start().await.unwrap();
    assert_eq!((st["backend"]["id"].clone(), st["language"].clone()), (json!("scribe"), json!("ENGLISH")), "the captions' backend and language");
    r.engine().stop().await;
    r.settings(json!({"lane": 4, "backend": "tbkey", "source_language": "ENGLISH"}));
    let st = r.engine().start().await.unwrap();
    assert_eq!((st["backend"]["id"].clone(), st["language"].clone(), st["lane"].clone()), (json!("tbkey"), json!("ENGLISH"), json!(4)), "a backend of its own wins over the captions'");
    assert_eq!(r.service.asked.lock().unwrap().last().cloned(), Some((4, "tbkey".to_owned(), "ENGLISH".to_owned())));
    r.engine().stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_connection_test_says_ready_or_why_not() {
    let r = rig();
    r.start_module().await;
    assert_eq!(r.module.test().await, json!({"ok": false, "detail": "Pick the audio bus lane that carries the talkback mic."}));
    r.settings(json!({"lane": 3, "backend": "tbkey"}));
    assert_eq!(r.module.test().await, json!({"ok": true, "detail": "Ready: lane 3 through Fake. Keyed needs a key, so Fake is used."}));
    r.settings(json!({"lane": 3}));
    assert_eq!(r.module.test().await, json!({"ok": true, "detail": "Ready: lane 3 through Fake."}));
    *r.service.missing_key.lock().unwrap() = Some("no_key");
    assert_eq!(r.module.test().await, json!({"ok": false, "detail": "No OpenAI API key set. Add one in the admin panel."}));
    assert!(r.module.has_test());
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_the_module_off_stops_it() {
    let r = rig();
    r.start_module().await;
    r.settings(json!({"lane": 3, "backend": "tbfake"}));
    r.engine().start().await.unwrap();
    let session = r.service.last();
    r.module.stop().await;
    assert!(session.stopped.load(Ordering::SeqCst), "the session is closed");
    assert_eq!(r.engine().status()["running"], json!(false), "nothing is left running");
    assert_eq!(refusal(r.engine().start().await), Some("no_loop"), "and it does not start until it is on again");
    r.module.detach(&r.host);
    assert!(r.host.using::<TalkbackLines>(TALKBACK_LINES).is_none(), "the lines go with the module");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_admin_routes() {
    let r = rig();
    r.start_module().await;
    r.settings(json!({"lane": 3, "backend": "tbfake"}));
    let (status, state) = r.send(Method::GET, A, None).await;
    assert_eq!(status, StatusCode::OK);
    let keys: Vec<&str> = state.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["settings", "status", "lines", "catchup", "epoch", "last_seq", "lanes", "max_lane", "bus_running", "backends", "main_backend", "languages", "source_language", "talk_lanes", "totals", "limits", "now"]);
    assert_eq!(state["settings"], json!({"lane": 3, "backend": "tbfake", "source_language": ""}));
    assert_eq!((state["max_lane"].clone(), state["bus_running"].clone(), state["languages"].clone()), (json!(32), json!(true), json!([{"id": "ENGLISH", "label": "English"}])));
    assert_eq!(state["lanes"][0], json!({"lane": 3, "name": "Talkback"}));
    assert_eq!(state["status"]["running"], json!(false));
    assert_eq!(state["status"]["lane"], json!(3), "stopped, it shows the lane it would use");

    // start
    let (status, state) = r.send(Method::POST, &format!("{A}/start"), None).await;
    assert_eq!((status, state["status"]["running"].clone()), (StatusCode::OK, json!(true)));
    r.service.last().say("Standby.");
    assert_eq!(r.send(Method::GET, A, None).await.1["lines"][0]["text"], json!("Standby."), "the page lists the lines");

    // a change while running restarts it
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"backend": 5}))).await, (StatusCode::BAD_REQUEST, json!({"error": "Pick a transcription backend from the list."})));
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!([1]))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(r.store.read("talkback"), Some(json!({"lane": 3, "backend": "tbfake"})), "a refused change saves nothing");
    let (status, state) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"lane": 4, "backend": " TbFake ", "junk": 1}))).await;
    assert_eq!((status, state["settings"].clone(), state["status"]["lane"].clone()), (StatusCode::OK, json!({"lane": 4, "backend": "tbfake", "source_language": ""}), json!(4)));
    assert_eq!(r.service.sessions.lock().unwrap().len(), 2, "a running session starts again on the new lane");
    assert_eq!(r.store.read("talkback"), Some(lanes_of(&[stored(4, "tbfake")])), "saved as a list of lanes, with none of the old keys");

    // a change that cannot run is refused, not saved, and leaves the running session running (#845)
    let running = r.service.last();
    *r.service.missing_key.lock().unwrap() = Some("no_backend_key");
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"lane": 5}))).await, (StatusCode::CONFLICT, json!({"error": "The transcription backend needs a key that is not set. Add it in the admin panel."})));
    *r.service.missing_key.lock().unwrap() = None;
    let (_, state) = r.send(Method::GET, A, None).await;
    assert_eq!((state["status"]["running"].clone(), state["status"]["lane"].clone(), state["status"]["error"].clone()), (json!(true), json!(4), Value::Null), "a plan that is refused keeps it running on its lane, with no error");
    assert!(!running.stopped.load(Ordering::SeqCst), "the old session was never closed");
    assert_eq!(r.store.read("talkback"), Some(lanes_of(&[stored(4, "tbfake")])), "and the settings that cannot run are not saved");
    // the second open can be refused too
    *r.service.no_capture.lock().unwrap() = Some("a device sentence".to_owned());
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"lane": 6}))).await.0, StatusCode::CONFLICT);
    *r.service.no_capture.lock().unwrap() = None;
    assert_eq!(r.service.sessions.lock().unwrap().len(), 2, "no session opened");
    assert!(!running.stopped.load(Ordering::SeqCst), "the old session still runs");
    assert_eq!(r.store.read("talkback"), Some(lanes_of(&[stored(4, "tbfake")])), "nothing saved");
    running.say("Still on air.");
    assert_eq!(r.engine().recent(50).last().unwrap()["text"], json!("Still on air."), "and it still hears");
    assert_eq!(r.send(Method::POST, &format!("{A}/restart"), None).await.1["status"]["running"], json!(true));
    r.send(Method::POST, &format!("{A}/start"), None).await;

    let (status, state) = r.send(Method::POST, &format!("{A}/restart"), None).await;
    assert_eq!((status, state["status"]["running"].clone()), (StatusCode::OK, json!(true)));
    let (status, state) = r.send(Method::POST, &format!("{A}/stop"), None).await;
    assert_eq!((status, state["status"]["running"].clone()), (StatusCode::OK, json!(false)));

    // a refused start says why, with its key
    r.settings(json!({}));
    assert_eq!(r.send(Method::POST, &format!("{A}/start"), None).await, (StatusCode::CONFLICT, json!({"error": "Pick the audio bus lane that carries the talkback mic.", "key": "no_lane"})));
    r.settings(json!({"lane": 3}));
    *r.service.no_capture.lock().unwrap() = Some("a device sentence".to_owned());
    assert_eq!(r.send(Method::POST, &format!("{A}/start"), None).await, (StatusCode::CONFLICT, json!({"error": "The talkback lane could not be opened. Check the audio bus is on and a mic is patched to it.", "key": "capture"})), "a fixed sentence, never the device's own");

    // who may do what
    r.board.refuse.lock().unwrap().extend(["talkback.control", "talkback.manage"]);
    assert_eq!(r.send(Method::POST, &format!("{A}/start"), None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(r.send(Method::POST, &format!("{A}/stop"), None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(r.send(Method::POST, &format!("{A}/restart"), None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"lane": 1}))).await.0, StatusCode::FORBIDDEN);
    assert_eq!(r.send(Method::GET, A, None).await.0, StatusCode::OK, "a viewer can look");
    r.board.refuse.lock().unwrap().clear();

    let notes = r.board.notes.lock().unwrap().clone();
    assert_eq!(
        notes,
        [("talkback.start", ""), ("talkback.settings", "lane 4"), ("talkback.restart", ""), ("talkback.start", ""), ("talkback.restart", ""), ("talkback.stop", "")].map(|(a, t)| (a.to_owned(), t.to_owned())),
        "each change is recorded, a refused one is not"
    );
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_saves_no_lane_as_no_lane() {
    let r = rig();
    r.start_module().await;
    let (status, state) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"lane": 0}))).await;
    assert_eq!((status, state["settings"]["lane"].clone()), (StatusCode::OK, json!(0)));
    assert_eq!(r.board.notes.lock().unwrap().clone(), vec![("talkback.settings".to_owned(), "no lane".to_owned())]);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_transcription_seam_it_says_it_is_not_ready() {
    let store = Arc::new(Store(Mutex::new(HashMap::new())));
    let host = Host::new(Shutdown::new()).with_store(store);
    let module = Talkback::new();
    module.attach(&host);
    module.start(host.clone(), json!({})).await.unwrap();
    let s = module.service().unwrap();
    assert_eq!(refusal(s.first().start().await), Some("no_loop"));
    let st = s.snapshot();
    assert_eq!((st["lanes"].clone(), st["bus_running"].clone(), st["backends"].clone()), (json!([]), json!(false), json!([])), "the page lists nothing to pick from");
    assert_eq!(module.test().await["ok"], json!(false));
}

// ------------------------------------------------------------------ more than one lane (#842)
fn two_lanes() -> Value {
    lanes_of(&[lane_entry("production", "Production", 3), lane_entry("audio", "Audio", 4)])
}

fn running(state: &Value, id: &str) -> Value {
    state["talk_lanes"].as_array().unwrap().iter().find(|l| l["id"] == json!(id)).map_or(Value::Null, |l| l["status"]["running"].clone())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_one_lane_config_becomes_one_lane_with_the_old_keys_gone() {
    let r = rig();
    r.settings(json!({"lane": 3, "backend": "tbfake", "source_language": "ENGLISH"}));
    let one = json!({"id": "talkback", "name": "Talkback", "lane": 3, "backend": "tbfake", "source_language": "ENGLISH", "shared_ok": false, "follow": false, "lead_min": 15, "stop_min": 0, "also_stop": false});
    assert_eq!(clean_settings(&r.store.read("talkback").unwrap()), lanes_of(std::slice::from_ref(&one)), "it loads as one lane");
    r.start_module().await;
    assert_eq!(r.store.read("talkback"), Some(lanes_of(&[one])), "and is saved that way, so `lane`, `backend` and `source_language` are really removed");
    let again = r.store.read("talkback");
    r.module.stop().await;
    r.start_module().await;
    assert_eq!(r.store.read("talkback"), again, "loading it again changes nothing");

    let st = r.all().snapshot();
    assert_eq!(st["settings"], json!({"lane": 3, "backend": "tbfake", "source_language": "ENGLISH"}), "a page written for one lane still reads its three keys");
    assert_eq!(st["talk_lanes"].as_array().unwrap().len(), 1);
    let started = r.engine().start().await.unwrap();
    assert_eq!((started["running"].clone(), started["lane"].clone(), started["name"].clone()), (json!(true), json!(3), json!("Talkback")), "and it runs as it did");
    assert_eq!(r.service.asked.lock().unwrap().clone(), vec![(3, "tbfake".to_owned(), "ENGLISH".to_owned())]);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_lanes_run_apart_each_with_its_own_text_cost_and_health() {
    let r = rig();
    r.start_module().await;
    r.settings(two_lanes());
    let heard = Arc::new(Mutex::new(Vec::<Value>::new()));
    let sink = Arc::clone(&heard);
    let lines = r.host.using::<TalkbackLines>(TALKBACK_LINES).unwrap();
    let _leave = (lines.subscribe)(Box::new(move |e| sink.lock().unwrap().push(e.clone())));

    let started = r.all().start_all().await;
    assert!(started.iter().all(|(_, s)| s.is_ok()), "both start: {started:?}");
    assert_eq!(r.service.asked.lock().unwrap().clone(), vec![(3, "tbfake".to_owned(), String::new()), (4, "tbfake".to_owned(), String::new())], "each on its own bus lane");

    r.service.on(3).say("Camera two, tight on the pastor.");
    r.service.on(4).say("Mic five is hot.");
    let text = |v: Vec<Value>| v.iter().map(|l| l["text"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let (production, audio) = (r.all().lane("production").unwrap(), r.all().lane("audio").unwrap());
    assert_eq!(text(production.recent(50)), ["Camera two, tight on the pastor."], "a transcript for each");
    assert_eq!(text(audio.recent(50)), ["Mic five is hot."]);
    assert_eq!((production.last_seq(), audio.last_seq()), (1, 1), "ids count within a lane");
    assert_eq!(text((lines.recent)(50)), ["Camera two, tight on the pastor.", "Mic five is hot."], "the lines other modules ask for are all lanes together");
    let said: Vec<(String, String, String)> = heard.lock().unwrap().iter().filter(|e| e["type"] == "line").map(|e| (e["lane_id"].as_str().unwrap().to_owned(), e["lane_name"].as_str().unwrap().to_owned(), e["text"].as_str().unwrap().to_owned())).collect();
    assert_eq!(said, [("production".to_owned(), "Production".to_owned(), "Camera two, tight on the pastor.".to_owned()), ("audio".to_owned(), "Audio".to_owned(), "Mic five is hot.".to_owned())], "each event says which lane");
    assert_eq!((lines.recent)(50)[1]["lane_name"], json!("Audio"), "and so does each line");
    assert!(heard.lock().unwrap().iter().filter(|e| e["type"] == "delta").all(|e| e["lane_id"].is_string()), "and each open line");

    // a partial line belongs to its lane
    (r.service.on(3).request_on_delta)("one ");
    assert_eq!((production.status()["partial"].clone(), audio.status()["partial"].clone()), (json!("one "), json!("")));

    // cost: each lane's own, and both together on the page
    r.service.on(3).sent(2.0);
    r.service.on(4).sent(1.0);
    assert_eq!((production.status()["billed"].clone(), audio.status()["billed"].clone()), (json!({"audio_s": 2.0, "cost_usd": 2.0}), json!({"audio_s": 1.0, "cost_usd": 1.0})));
    let st = r.all().snapshot();
    assert_eq!(st["totals"], json!({"lanes": 2, "running": 2, "audio_s": 3.0, "cost_usd": 3.0}), "combined totals");
    assert_eq!(st["talk_lanes"][1]["lines"][0]["text"], json!("Mic five is hot."), "the page has each lane's lines");
    assert_eq!(st["talk_lanes"][1]["status"]["name"], json!("Audio"));

    // stopping one leaves the other running
    production.stop().await;
    assert!(r.service.on(3).stopped.load(Ordering::SeqCst) && !r.service.on(4).stopped.load(Ordering::SeqCst), "only the one stopped is closed");
    assert_eq!((production.running(), audio.running()), (false, true));
    r.service.on(4).say("Still here.");
    assert_eq!(text(audio.recent(50)), ["Mic five is hot.", "Still here."], "and it still hears");
    assert_eq!(r.all().totals()["audio_s"], json!(3.0), "stopping keeps the billing");

    // failing one leaves the other running, and the module's health names it
    r.all().lane("production").unwrap().start().await.unwrap();
    r.service.on(3).failed.store(true, Ordering::SeqCst);
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Error, "Production: The transcription socket dropped."), "the worst lane shows, by name");
    assert_eq!(audio.health().state, HealthState::Ok, "the other is well");
    r.service.on(4).say("Unaffected.");
    assert_eq!(text(audio.recent(50)).last().unwrap(), "Unaffected.");
    r.module.stop().await;
    assert!(r.service.on(4).stopped.load(Ordering::SeqCst), "switching the module off closes every lane");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_start_on_one_lane_does_not_stop_the_others() {
    let r = rig();
    r.start_module().await;
    r.settings(lanes_of(&[lane_entry("production", "Production", 3), lane_entry("spare", "Spare", 0)]));
    let (status, state) = r.send(Method::POST, &format!("{A}/start"), None).await;
    assert_eq!((status, running(&state, "production"), running(&state, "spare")), (StatusCode::OK, json!(true), json!(false)), "one lane started, one was refused, and the answer is not an error");
    assert_eq!(state["talk_lanes"][1]["status"]["error"], json!(start_message("no_lane").unwrap()), "the lane that was refused says why");
    let (status, body) = r.send(Method::POST, &format!("{A}/lanes/spare/start"), None).await;
    assert_eq!((status, body), (StatusCode::CONFLICT, json!({"error": start_message("no_lane").unwrap(), "key": "no_lane"})), "asked for alone it is a refusal");
    assert!(r.all().lane("production").unwrap().running(), "and the other lane is untouched");

    r.settings(lanes_of(&[lane_entry("production", "Production", 0), lane_entry("spare", "Spare", 0)]));
    r.engine().stop().await;
    assert_eq!(r.send(Method::POST, &format!("{A}/start"), None).await, (StatusCode::CONFLICT, json!({"error": start_message("no_lane").unwrap(), "key": "no_lane"})), "when every lane is refused it is the first refusal");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_routes_run_one_lane_by_id() {
    let r = rig();
    r.start_module().await;
    r.settings(two_lanes());
    let (status, state) = r.send(Method::POST, &format!("{A}/lanes/audio/start"), None).await;
    assert_eq!((status, running(&state, "audio"), running(&state, "production")), (StatusCode::OK, json!(true), json!(false)), "one lane starts alone");
    assert_eq!(r.service.asked.lock().unwrap().clone(), vec![(4, "tbfake".to_owned(), String::new())]);
    r.send(Method::POST, &format!("{A}/lanes/production/start"), None).await;
    let (_, state) = r.send(Method::POST, &format!("{A}/lanes/audio/restart"), None).await;
    assert_eq!(r.service.sessions.lock().unwrap().len(), 3, "a restart opens a new session for that lane only");
    assert_eq!((running(&state, "audio"), running(&state, "production")), (json!(true), json!(true)));
    let (_, state) = r.send(Method::POST, &format!("{A}/lanes/audio/stop"), None).await;
    assert_eq!((running(&state, "audio"), running(&state, "production")), (json!(false), json!(true)), "one lane stops alone");
    assert_eq!(r.send(Method::POST, &format!("{A}/lanes/nowhere/start"), None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(r.send(Method::GET, &format!("{A}?lane=nowhere"), None).await.0, StatusCode::NOT_FOUND);
    r.board.refuse.lock().unwrap().push("talkback.control");
    assert_eq!(r.send(Method::POST, &format!("{A}/lanes/audio/start"), None).await.0, StatusCode::FORBIDDEN, "a lane needs the same permission as all of them");
    r.board.refuse.lock().unwrap().clear();

    // a page asks for one lane's lines
    r.service.on(3).say("Production line.");
    let (_, state) = r.send(Method::GET, &format!("{A}?lane=production&since=0"), None).await;
    assert_eq!((state["lines"][0]["text"].clone(), state["settings"]["lane"].clone(), state["last_seq"].clone(), state["status"]["id"].clone()), (json!("Production line."), json!(3), json!(1), json!("production")));
    let (_, state) = r.send(Method::GET, A, None).await;
    assert_eq!(state["lines"][0]["text"], json!("Production line."), "with no lane named, the top level is the first lane's: older pages read what they always did");
    r.service.on(4).say("Audio line.");
    assert_eq!(r.send(Method::GET, A, None).await.1["lines"].as_array().unwrap().len(), 1, "and does not include the others'");

    let notes = r.board.notes.lock().unwrap().clone();
    assert_eq!(notes.iter().map(|(a, t)| (a.as_str(), t.as_str())).collect::<Vec<_>>(), [("talkback.start", "Audio"), ("talkback.start", "Production"), ("talkback.restart", "Audio"), ("talkback.stop", "Audio")], "each is recorded with the lane it was for");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lanes_are_added_changed_and_removed_through_the_settings() {
    let r = rig();
    r.start_module().await;
    let (status, state) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"lanes": [{"name": "Production", "lane": 3, "backend": "tbfake"}, {"name": "Audio", "lane": 4}, "junk", {"name": "Camera", "lane": 5, "id": "Bad Id!"}]}))).await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<String> = state["talk_lanes"].as_array().unwrap().iter().map(|l| l["id"].as_str().unwrap().to_owned()).collect();
    assert_eq!(ids, ["talkback", "lane-2", "lane-3"], "a lane saved with no good id is given one");
    assert_eq!(state["settings"], json!({"lane": 3, "backend": "tbfake", "source_language": ""}), "the first lane is what an older page reads");
    assert_eq!(r.board.notes.lock().unwrap().last().unwrap().1, "3 lanes");
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"lanes": [{"lane": 3, "backend": 5}]}))).await, (StatusCode::BAD_REQUEST, json!({"error": "Pick a transcription backend from the list."})), "a backend that cannot be read is refused in any lane");

    r.send(Method::POST, &format!("{A}/start"), None).await;
    let before = r.service.sessions.lock().unwrap().len();
    // changing one running lane restarts that one and leaves the others' sessions alone
    let saved = r.store.read("talkback").unwrap();
    let mut changed = saved["lanes"].clone();
    changed[1]["lane"] = json!(6);
    changed[0]["name"] = json!("Renamed");
    let (status, state) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"lanes": changed}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(r.service.sessions.lock().unwrap().len(), before + 1, "only the lane whose bus lane changed was restarted");
    assert_eq!(r.service.on(6).bus_lane, 6);
    assert_eq!(state["talk_lanes"][0]["name"], json!("Renamed"), "a name changes without a restart");
    // a change that cannot run puts back what it changed, and the lanes that did restart go back too
    r.service.on(6).sent(2.0);
    *r.service.no_capture.lock().unwrap() = Some("a device sentence".to_owned());
    let saved = r.store.read("talkback").unwrap();
    let mut worse = saved["lanes"].clone();
    worse[1]["lane"] = json!(7);
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"lanes": worse}))).await.0, StatusCode::CONFLICT);
    *r.service.no_capture.lock().unwrap() = None;
    assert_eq!(r.store.read("talkback"), Some(saved), "nothing was saved");
    assert!(r.all().lane("lane-2").unwrap().running(), "and the lane that could not move still runs");

    // a lane taken out is stopped, and what it was billed stays in the total
    let kept = r.service.on(6);
    let (status, state) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"lanes": [{"id": "talkback", "name": "Renamed", "lane": 3, "backend": "tbfake"}]}))).await;
    assert_eq!((status, state["talk_lanes"].as_array().unwrap().len()), (StatusCode::OK, 1));
    assert!(kept.stopped.load(Ordering::SeqCst), "the lane that was removed is closed");
    assert!(r.service.on(3).stopped.load(Ordering::SeqCst) || r.all().lane("talkback").unwrap().running(), "the one that stayed was not touched");
    assert_eq!(state["totals"]["audio_s"], json!(2.0), "what it was billed is still counted");
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"lanes": []}))).await.0, StatusCode::CONFLICT, "a lane that is listening cannot be given no bus lane");
    r.all().stop_all().await;
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"lanes": []}))).await.1["talk_lanes"].as_array().unwrap().len(), 1, "no lanes at all is one");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_lanes_do_not_open_the_same_bus_lane_unless_the_operator_confirms() {
    let r = rig();
    r.start_module().await;
    let both = |a: bool, b: bool| {
        let mut x = lane_entry("production", "Production", 3);
        let mut y = lane_entry("audio", "Audio", 3);
        x["shared_ok"] = json!(a);
        y["shared_ok"] = json!(b);
        json!({"lanes": [x, y]})
    };
    let (status, body) = r.send(Method::PUT, &format!("{A}/settings"), Some(both(false, false))).await;
    assert_eq!((status, body["key"].clone(), body["shared"].clone()), (StatusCode::CONFLICT, json!("lane_shared"), json!([{"lane": 3, "ids": ["production", "audio"]}])), "asked to listen to one bus lane twice, it says so");
    assert_eq!(r.store.read("talkback"), None, "and saves nothing");
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(both(true, false))).await.0, StatusCode::CONFLICT, "both lanes must agree");
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(both(true, true))).await.0, StatusCode::OK, "confirmed, it is saved");
    let started = r.all().start_all().await;
    assert!(started.iter().all(|(_, s)| s.is_ok()), "and both listen: {started:?}");
    assert_eq!(r.service.asked.lock().unwrap().iter().map(|a| a.0).collect::<Vec<_>>(), [3, 3]);
    r.all().stop_all().await;

    // a file edited by hand can say it without confirming: the second start is refused
    let mut x = lane_entry("production", "Production", 3);
    x["shared_ok"] = json!(false);
    r.settings(lanes_of(&[x, lane_entry("audio", "Audio", 3)]));
    let started = r.all().start_all().await;
    assert!(started[0].1.is_ok());
    assert_eq!(started[1].1.as_ref().unwrap_err().key, "lane_taken");
    assert_eq!(r.all().lane("audio").unwrap().status()["error"], json!(start_message("lane_taken").unwrap()));
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_more_lanes_listen_at_once_than_the_seam_allows_and_the_page_shows_the_cap_and_the_cost() {
    let r = rig();
    r.start_module().await;
    r.settings(lanes_of(&[lane_entry("a", "A", 3), lane_entry("b", "B", 4), lane_entry("c", "C", 5)]));
    r.service.max.store(2, Ordering::SeqCst);
    let started = r.all().start_all().await;
    assert_eq!(started.iter().map(|(_, s)| s.as_ref().err().map(|e| e.key)).collect::<Vec<_>>(), [None, None, Some("too_many")], "the third is refused");
    assert_eq!(r.all().lane("c").unwrap().status()["error"], json!(start_message("too_many").unwrap()));
    let limits = r.all().snapshot()["limits"].clone();
    assert_eq!(limits, json!({"max_lanes": 8, "max_sessions": 2, "running": 2, "cost_per_hour": 3600.0}), "the page is told the cap, how many listen, and what another would cost an hour");
    r.all().lane("a").unwrap().stop().await;
    assert!(r.all().lane("c").unwrap().start().await.is_ok(), "a lane stopped makes room");
    // a restart is not a new session
    assert!(r.all().lane("b").unwrap().restart().await.is_ok());
    r.service.max.store(0, Ordering::SeqCst);
    assert!(r.all().lane("a").unwrap().start().await.is_err(), "a cap of none allows none");
    r.module.stop().await;
}

// ------------------------------------------------------------------ starting and stopping with the schedule (#841)
// The clock is a number the test passes to `follow_tick`; nothing sleeps. The services are a list the test edits, handed over as `core.schedule_windows`.
const T0: i64 = 1_000_000;

fn service_window(start: i64, stop: i64, name: &str) -> Window {
    Window { start, stop, names: vec![name.to_owned()], ids: vec![name.to_owned()], tz: "America/New_York".to_owned() }
}

struct Scheduled {
    rig: Rig,
    services: Arc<Mutex<Vec<Window>>>,
}

/// Talkback on lane 3 that follows the schedule, `lead` minutes before and `stop` minutes after, with `also_stop` as given. The module is bound but its own
/// ticking is not started, so the test is the only clock.
fn scheduled(lead: i64, stop: i64, also_stop: bool) -> Scheduled {
    let rig = rig();
    let services = Arc::new(Mutex::new(Vec::<Window>::new()));
    let seen = Arc::clone(&services);
    rig.host.provide(
        "core",
        SCHEDULE_WINDOWS,
        Arc::new(ScheduleWindowsCap(Box::new(move |from, to| seen.lock().unwrap().iter().filter(|w| w.stop > from && w.start < to).cloned().collect()))),
    );
    rig.settings(json!({"lanes": [{"id": "talkback", "name": "Talkback", "lane": 3, "backend": "tbfake", "follow": true, "lead_min": lead, "stop_min": stop, "also_stop": also_stop}]}));
    rig.all().bind();
    Scheduled { rig, services }
}

impl Scheduled {
    fn set(&self, w: Vec<Window>) {
        *self.services.lock().unwrap() = w;
    }
    async fn at(&self, now: i64) {
        self.rig.all().follow_tick(now).await;
    }
    fn running(&self) -> bool {
        self.rig.engine().running()
    }
    fn sessions(&self) -> usize {
        self.rig.service.sessions.lock().unwrap().len()
    }
    fn audit(&self) -> Vec<(String, String, String)> {
        self.rig.board.records.lock().unwrap().clone()
    }
    fn card(&self) -> Value {
        self.rig.all().snapshot()["talk_lanes"][0]["schedule"].clone()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn it_starts_the_lead_before_a_service_and_stops_the_delay_after_it() {
    let s = scheduled(15, 5, false);
    s.set(vec![service_window(T0, T0 + 3600, "Sunday Service")]);
    s.at(T0 - 15 * 60 - 1).await;
    assert!(!s.running(), "one second before the lead");
    s.at(T0 - 15 * 60).await;
    assert!(s.running(), "the lead before the service starts, it starts");
    assert_eq!(s.audit(), vec![("talkback.auto_start".to_owned(), "Started talkback lane Talkback for Sunday Service".to_owned(), "Talkback".to_owned())], "and the audit log names the service");
    s.at(T0 + 3600 + 5 * 60 - 1).await;
    assert!(s.running(), "it listens until the delay after the service has gone by");
    s.at(T0 + 3600 + 5 * 60).await;
    assert!(!s.running(), "then stops");
    let log = s.audit();
    assert_eq!((log.len(), log[1].0.as_str(), log[1].1.as_str()), (2, "talkback.auto_stop", "Stopped talkback lane Talkback after Sunday Service"));
    s.at(T0 + 4000).await;
    assert_eq!((s.sessions(), s.audit().len()), (1, 2), "and nothing more happens");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lead_and_delay_of_zero_mean_the_service_itself() {
    let s = scheduled(0, 0, false);
    s.set(vec![service_window(T0, T0 + 600, "Rehearsal")]);
    s.at(T0 - 1).await;
    assert!(!s.running());
    s.at(T0).await;
    assert!(s.running());
    s.at(T0 + 599).await;
    assert!(s.running());
    s.at(T0 + 600).await;
    assert!(!s.running(), "a service's end is the first moment it is over");
}

#[tokio::test(flavor = "multi_thread")]
async fn back_to_back_and_overlapping_services_keep_it_running_between_them() {
    let s = scheduled(0, 0, false);
    s.set(vec![service_window(T0, T0 + 600, "First"), service_window(T0 + 600, T0 + 1200, "Second")]);
    for t in [T0, T0 + 599, T0 + 600, T0 + 601, T0 + 1199] {
        s.at(t).await;
        assert!(s.running(), "running at {t}");
    }
    assert_eq!(s.sessions(), 1, "one session throughout: it did not stop and start at the join");
    s.at(T0 + 1200).await;
    assert!(!s.running());
    assert_eq!(s.audit().iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), ["talkback.auto_start", "talkback.auto_stop"], "one start and one stop for both");

    // the delay and the lead together make a gap into one stretch
    let s = scheduled(5, 5, false);
    s.set(vec![service_window(T0, T0 + 600, "First"), service_window(T0 + 800, T0 + 1400, "Second")]);
    for t in [T0 - 300, T0 + 600, T0 + 700, T0 + 799, T0 + 1000] {
        s.at(t).await;
        assert!(s.running(), "running at {t}");
    }
    assert_eq!(s.sessions(), 1);

    // a real gap stops it, and the next service starts it again
    let s = scheduled(1, 0, false);
    s.set(vec![service_window(T0, T0 + 600, "First"), service_window(T0 + 1800, T0 + 2400, "Second")]);
    for (t, want) in [(T0, true), (T0 + 600, false), (T0 + 1000, false), (T0 + 1740, true), (T0 + 2400, false)] {
        s.at(t).await;
        assert_eq!(s.running(), want, "at {t}");
    }
    assert_eq!(s.sessions(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lane_started_by_hand_before_the_service_is_not_stopped_by_it() {
    let s = scheduled(0, 0, false);
    s.set(vec![service_window(T0, T0 + 600, "Service")]);
    s.rig.engine().start().await.unwrap();
    s.at(T0 - 100).await;
    s.at(T0).await;
    s.at(T0 + 300).await;
    s.at(T0 + 600).await;
    s.at(T0 + 700).await;
    assert!(s.running(), "the operator started it outside any service, so the schedule leaves it alone");
    assert!(s.audit().is_empty(), "and wrote nothing");

    // the operator may say the schedule stops it too
    let s = scheduled(0, 0, true);
    s.set(vec![service_window(T0, T0 + 600, "Service")]);
    s.rig.engine().start().await.unwrap();
    s.at(T0 - 100).await;
    s.at(T0 + 300).await;
    assert!(s.running());
    s.at(T0 + 600).await;
    assert!(!s.running(), "with \"also stop it\" the end of the service stops it");
    assert_eq!(s.audit()[0].0, "talkback.auto_stop");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lane_started_by_hand_during_a_service_stops_when_it_ends() {
    let s = scheduled(0, 0, false);
    s.set(vec![service_window(T0, T0 + 600, "Service")]);
    // the schedule cannot start it (no audio bus yet), so the operator fixes that and starts it by hand inside the service
    *s.rig.service.no_capture.lock().unwrap() = Some("The audio bus is not running.".to_owned());
    s.at(T0 + 1).await;
    assert!(!s.running());
    *s.rig.service.no_capture.lock().unwrap() = None;
    s.rig.engine().start().await.unwrap();
    s.at(T0 + 10).await;
    s.at(T0 + 599).await;
    assert!(s.running());
    s.at(T0 + 600).await;
    assert!(!s.running(), "a lane started inside a service is stopped at its end, as the captions' scheduler does");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_manual_stop_wins_until_the_next_service() {
    let s = scheduled(0, 0, false);
    s.set(vec![service_window(T0, T0 + 600, "First"), service_window(T0 + 1200, T0 + 1800, "Second")]);
    s.at(T0).await;
    assert!(s.running());
    s.rig.engine().stop().await;
    s.at(T0 + 5).await;
    s.at(T0 + 300).await;
    assert!(!s.running(), "the operator stopped it inside the service: it is not started again");
    assert_eq!(s.sessions(), 1);
    s.at(T0 + 700).await;
    s.at(T0 + 1200).await;
    assert!(s.running(), "the next service starts it");

    // starting it again by hand ends the hold
    s.rig.engine().stop().await;
    s.at(T0 + 1300).await;
    assert!(!s.running());
    s.rig.engine().start().await.unwrap();
    s.at(T0 + 1400).await;
    s.at(T0 + 1800).await;
    assert!(!s.running(), "a lane started again by hand inside a service is the schedule's again, and stops at the end");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_edited_moved_or_deleted_while_it_runs_never_cuts_the_lane_off_early() {
    // extended: it keeps listening
    let s = scheduled(0, 0, false);
    s.set(vec![service_window(T0, T0 + 600, "Service")]);
    s.at(T0).await;
    s.set(vec![service_window(T0, T0 + 1200, "Service")]);
    s.at(T0 + 700).await;
    assert!(s.running(), "the service was made longer");
    s.at(T0 + 1200).await;
    assert!(!s.running(), "and ends at its new end");

    // deleted: released to the operator
    let s = scheduled(0, 0, false);
    s.set(vec![service_window(T0, T0 + 600, "Service")]);
    s.at(T0).await;
    s.set(vec![]);
    s.at(T0 + 100).await;
    s.at(T0 + 700).await;
    assert!(s.running(), "the service was deleted: the lane is the operator's to stop");
    assert_eq!(s.audit().len(), 1, "no automatic stop was written");
    s.set(vec![service_window(T0 + 3000, T0 + 3600, "Later")]);
    s.at(T0 + 3100).await;
    assert!(s.running(), "and a later service does not take it back");
    s.at(T0 + 3600).await;
    assert!(s.running());

    // moved away: released too
    let s = scheduled(0, 0, false);
    s.set(vec![service_window(T0, T0 + 600, "Service")]);
    s.at(T0).await;
    s.set(vec![service_window(T0 + 5000, T0 + 5600, "Service")]);
    s.at(T0 + 100).await;
    assert!(s.running(), "the service moved to later: the lane is released, not cut off");

    // waiting: a service moved while the lane waits for it
    let s = scheduled(10, 0, false);
    s.set(vec![service_window(T0 + 3600, T0 + 4200, "Service")]);
    s.at(T0).await;
    assert!(!s.running());
    s.set(vec![service_window(T0 + 300, T0 + 900, "Service")]);
    s.at(T0 + 10).await;
    assert!(s.running(), "moved earlier, so it starts at once: the lead before its new start has come");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_start_is_shown_with_its_reason_and_tried_again() {
    let s = scheduled(0, 0, false);
    s.set(vec![service_window(T0, T0 + 600, "Service")]);
    *s.rig.service.no_capture.lock().unwrap() = Some("The audio bus is not running.".to_owned());
    s.at(T0).await;
    s.at(T0 + 5).await;
    assert!(!s.running());
    let card = s.card();
    assert_eq!((card["refused"].clone(), card["active"].clone()), (json!("The audio bus is not running."), json!(true)), "the panel says why");
    assert_eq!(s.rig.engine().status()["error"], json!("The audio bus is not running."), "and the lane's own status does");
    assert!(s.audit().is_empty(), "nothing was started, so nothing is written as a start");

    *s.rig.service.no_capture.lock().unwrap() = None;
    s.at(T0 + 10).await;
    assert!(s.running(), "the next tick tries again and it starts");
    let card = s.card();
    assert_eq!((card["refused"].clone(), card["owned"].clone()), (Value::Null, json!(true)), "and the reason is gone");
    assert_eq!(s.audit().len(), 1);

    // no key, and a refusal that outlasts the service goes away with it
    let s = scheduled(0, 0, false);
    s.set(vec![service_window(T0, T0 + 600, "Service")]);
    *s.rig.service.missing_key.lock().unwrap() = Some("no_backend_key");
    s.at(T0).await;
    assert_eq!(s.card()["refused"], json!(start_message("no_backend_key").unwrap()));
    s.at(T0 + 600).await;
    assert_eq!(s.card()["refused"], Value::Null, "after the service nothing is waiting to start");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lane_that_does_not_follow_is_never_started_or_stopped() {
    let s = scheduled(0, 0, false);
    s.rig.settings(json!({"lanes": [{"id": "talkback", "name": "Talkback", "lane": 3, "backend": "tbfake", "follow": false}]}));
    s.set(vec![service_window(T0, T0 + 600, "Service")]);
    s.at(T0 + 10).await;
    assert!(!s.running(), "a lane the operator did not tie to the schedule stays as it is");
    s.rig.engine().start().await.unwrap();
    s.at(T0 + 600).await;
    assert!(s.running());
    assert_eq!(s.card()["follow"], json!(false));
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_schedule_nothing_starts_and_the_card_says_so() {
    let r = rig();
    r.settings(json!({"lanes": [{"id": "talkback", "name": "Talkback", "lane": 3, "backend": "tbfake", "follow": true}]}));
    r.all().bind();
    r.all().follow_tick(T0).await;
    assert!(!r.engine().running());
    assert_eq!(r.all().snapshot()["talk_lanes"][0]["schedule"]["missing"], json!(true), "the card says there is no schedule to follow");
}

#[tokio::test(flavor = "multi_thread")]
async fn lanes_follow_the_schedule_each_on_its_own_lead() {
    let s = scheduled(0, 0, false);
    s.rig.settings(json!({"lanes": [
        {"id": "talkback", "name": "Production", "lane": 3, "backend": "tbfake", "follow": true, "lead_min": 10, "stop_min": 0},
        {"id": "audio", "name": "Audio", "lane": 4, "backend": "tbfake", "follow": true, "lead_min": 0, "stop_min": 0},
    ]}));
    s.set(vec![service_window(T0, T0 + 600, "Service")]);
    s.at(T0 - 600).await;
    let running = |id: &str| s.rig.all().lane(id).unwrap().running();
    assert_eq!((running("talkback"), running("audio")), (true, false), "the production lane starts ten minutes early, the audio lane does not");
    s.at(T0).await;
    assert_eq!((running("talkback"), running("audio")), (true, true));
}

#[tokio::test(flavor = "multi_thread")]
async fn its_own_timer_ticks_on_the_clock_it_is_given_and_ends_with_the_module() {
    let s = scheduled(0, 0, false);
    s.set(vec![service_window(T0, T0 + 600, "Service")]);
    s.rig.all().follow(Arc::new(|| T0 + 1));
    for _ in 0..200 {
        if s.running() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await; // allow-sleep: waits for the spawned timer's first tick, which has no event to wait on
    }
    assert!(s.running(), "the timer reads the schedule and starts the lane without anyone calling a tick");
    s.rig.all().shutdown().await;
    assert!(!s.running(), "and the module stopping stops the lane");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_panel_is_told_the_next_start_and_the_lead_and_delay_are_cleaned() {
    let s = scheduled(15, 0, false);
    s.set(vec![service_window(T0 + 3600, T0 + 7200, "Sunday Service")]);
    s.at(T0).await;
    let card = s.card();
    assert_eq!((card["active"].clone(), card["next_start"].clone(), card["next_services"].clone()), (json!(false), json!(T0 + 3600 - 900), json!(["Sunday Service"])));
    s.set(vec![service_window(T0 + 10 * 3600, T0 + 11 * 3600, "Evening"), service_window(T0 + 20 * 3600, T0 + 21 * 3600, "Tomorrow")]);
    s.at(T0).await;
    assert_eq!(s.card()["next_services"], json!(["Evening"]), "the next start is looked for twelve hours ahead, and not a day later");
    s.set(vec![service_window(T0 + 20 * 3600, T0 + 21 * 3600, "Tomorrow")]);
    s.at(T0).await;
    assert_eq!(s.card()["next_start"], Value::Null, "a service more than twelve hours away is not shown yet");
    s.set(vec![service_window(T0, T0 + 600, "Now")]);
    s.at(T0 - 900).await;
    assert_eq!((s.card()["active"].clone(), s.card()["next_start"].clone()), (json!(true), Value::Null), "a service whose lead has just begun is on, not next");
    let one = |lead: Value, stop: Value| clean_settings(&json!({"lanes": [{"lead_min": lead, "stop_min": stop}]}))["lanes"][0].clone();
    assert_eq!((one(json!(-1), json!(241))["lead_min"].clone(), one(json!(-1), json!(241))["stop_min"].clone()), (json!(15), json!(0)), "minutes outside 0 to 240 are the defaults");
    assert_eq!((one(json!(0), json!(240))["lead_min"].clone(), one(json!(0), json!(240))["stop_min"].clone()), (json!(0), json!(240)), "0 and 240 are kept");
    assert_eq!(one(json!("5"), json!(2.5))["lead_min"], json!(15), "and only whole numbers are minutes");
}

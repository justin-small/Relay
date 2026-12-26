#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Talkback (`tests/test_talkback.py` ported): the settings, the refusals (no lane, no key, rehearsal, no lane to open), text arriving, the cost beside the main
//! feed's, a restart, following the captions' backend and language, the lines other modules ask for, and the admin routes with the module on and off.
//!
//! The transcription service is a [`Transcription`] of this test's own, as a module registers a backend: it records what a session was asked to listen to and
//! says what it is told to. Everything of Talkback's is real.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::access::Peer;
use relay_core::commands;
use relay_core::caps::{
    Fed, Feed as TalkFeed, PanelDirectory, PanelsCap, ScheduleWindowsCap, Session, SessionRefused, SessionRequest, TalkbackLines, Transcription, TranscriptionCap, PANELS, SCHEDULE_WINDOWS,
    TALKBACK_LINES, TRANSCRIPTION,
};
use relay_core::future::BoxFuture;
use relay_core::schedules::Window;
use relay_core::testkit::Store;
use relay_core::{Authorizer, HealthState, Host, Module, SettingsStore, Shutdown};
use relay_module_talkback::service::{start_message, Lane, Refused};
use relay_module_talkback::settings::clean_settings;
use relay_module_talkback::talk::{No, Presses, IDLE};
use relay_module_talkback::Talkback;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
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
    let old = clean_settings(&json!({"feed": true, "pin_hash": "246810"}));
    assert_eq!((old.get("feed"), old.get("pin_hash")), (None, None), "#95's switch is gone, and only a hash is kept as one");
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
#[derive(Default)]
struct Board {
    notes: Mutex<Vec<(String, String)>>,
    /// What the module wrote to the audit log on its own (`Host::record`): action, summary, target.
    records: Mutex<Vec<(String, String, String)>>,
    refuse: Mutex<Vec<&'static str>>,
    /// Accounts that are turned off. A request names its account in `x-user`.
    off: Mutex<Vec<i64>>,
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
    fn caller<'a>(&'a self, r: &'a Parts) -> BoxFuture<'a, Option<relay_core::access::Caller>> {
        Box::pin(async move {
            let id: i64 = r.headers.get("x-user")?.to_str().ok()?.parse().ok()?;
            let permissions = ["talkback.read".to_owned()].into();
            (!self.off.lock().unwrap().contains(&id)).then(|| relay_core::access::Caller { id, permissions, ..Default::default() })
        })
    }
    fn session<'a>(&'a self, r: &'a Parts) -> BoxFuture<'a, Option<(i64, String)>> {
        Box::pin(async move { Some((self.caller(r).await?.id, r.headers.get("x-session")?.to_str().ok()?.to_owned())) })
    }
    fn user_can<'a>(&'a self, id: i64, _permission: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { !self.off.lock().unwrap().contains(&id) })
    }
    fn people(&self) -> BoxFuture<'_, Option<Vec<Value>>> {
        Box::pin(async { Some(vec![json!({"id": 1, "name": "Dana"}), json!({"id": 2, "name": "Sam"})]) })
    }
    fn record<'a>(&'a self, a: &'a str, s: &'a str, t: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.records.lock().unwrap_or_else(PoisonError::into_inner).push((a.to_owned(), s.to_owned(), t.to_owned())) })
    }
}

/// A transcription backend that never leaves the machine: $1 a second, so cost is easy to read.
struct FakeSession {
    request_on_delta: relay_core::caps::OnText,
    request_on_final: relay_core::caps::OnText,
    request_on_turn: Option<relay_core::caps::OnTurn>,
    request_on_merge: Option<relay_core::caps::OnMerge>,
    request_on_audio: Option<relay_core::caps::OnAudio>,
    backend: String,
    language: String,
    audio_s: Mutex<f64>,
    reconnects: AtomicU64,
    stopped: AtomicBool,
    /// The bus lane it was opened on.
    bus_lane: usize,
    /// The session's connection has failed.
    failed: AtomicBool,
    /// A state other than connected and failed: connecting, or reconnecting.
    phase: Mutex<Option<&'static str>>,
    /// It has given up and will not try again.
    fatal: AtomicBool,
    /// It works, but has something to warn of.
    warning: Mutex<Option<&'static str>>,
}

impl FakeSession {
    fn say(&self, text: &str) {
        (self.request_on_delta)(text);
        (self.request_on_final)(text);
    }
    /// The backend says `speaker` spoke from `start` to `end` (seconds since the epoch).
    fn turn(&self, speaker: &str, confidence: f64, start: f64, end: f64) {
        (self.request_on_turn.as_ref().expect("the lane asked for turns"))(relay_core::caps::Turn { speaker: speaker.to_owned(), confidence, start, end });
    }
    fn sent(&self, seconds: f64) {
        *self.audio_s.lock().unwrap() += seconds;
    }
    /// The lane hears `pcm` (24 kHz mono) from `began`.
    fn heard(&self, pcm: &[i16], began: f64) {
        (self.request_on_audio.as_ref().expect("the lane asked for audio"))(pcm, began);
    }
}

impl Session for FakeSession {
    fn health(&self) -> Value {
        let s = *self.audio_s.lock().unwrap();
        json!({"name": "talkback", "state": "connected", "reconnects": self.reconnects.load(Ordering::SeqCst), "audio_s": s, "price_per_hour": 3600.0, "cost_usd": s, "fatal": self.fatal.load(Ordering::SeqCst), "warning": *self.warning.lock().unwrap()})
    }
    fn state(&self) -> (&'static str, Option<String>) {
        if self.failed.load(Ordering::SeqCst) {
            return ("error", Some("The transcription socket dropped.".to_owned()));
        }
        (self.phase.lock().unwrap().unwrap_or("connected"), None)
    }
    fn audio(&self) -> Value {
        json!({"running": !self.stopped.load(Ordering::SeqCst), "device": "Lane", "rms_dbfs": -20.0})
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
    /// What a panel's talk was fed, in bytes.
    fed: Arc<AtomicUsize>,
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
                request_on_turn: request.on_turn,
                request_on_merge: request.on_merge,
                request_on_audio: request.on_audio,
                backend: if request.backend.is_empty() { "scribe".to_owned() } else { request.backend },
                language: if request.language.is_empty() { "ENGLISH".to_owned() } else { request.language },
                audio_s: Mutex::new(0.0),
                reconnects: AtomicU64::new(0),
                stopped: AtomicBool::new(false),
                bus_lane: request.lane,
                failed: AtomicBool::new(false),
                phase: Mutex::new(None),
                fatal: AtomicBool::new(false),
                warning: Mutex::new(None),
            });
            self.sessions.lock().unwrap().push(Arc::clone(&s));
            Ok(s as Arc<dyn Session>)
        })
    }
    fn open_fed(&self, request: SessionRequest) -> BoxFuture<'_, Result<Fed, SessionRefused>> {
        Box::pin(async move {
            let fed = Arc::clone(&self.fed);
            let feed: TalkFeed = Box::new(move |pcm| {
                fed.fetch_add(pcm.len(), Ordering::SeqCst);
            });
            Ok((self.open(request).await?, feed))
        })
    }
}

struct Panels;

const PANEL: &str = "0123456701234567012345670123456a";
const PANEL_KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

impl PanelDirectory for Panels {
    fn known(&self, id: &str) -> bool {
        id == PANEL
    }
    fn control_key(&self, _id: &str) -> Option<String> {
        None
    }
    fn service(&self, _id: &str) -> Value {
        Value::Null
    }
    fn display_name(&self, _id: &str) -> String {
        "Booth".to_owned()
    }
    fn talk_key(&self, id: &str) -> Option<String> {
        (id == PANEL).then(|| PANEL_KEY.to_owned())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_panel_talks_into_a_lane() {
    let r = rig();
    r.host.provide("core", PANELS, Arc::new(PanelsCap(Arc::new(Panels))));
    r.settings(json!({"lane": 3, "backend": "tbfake"}));
    r.start_module().await;

    // One router for the whole press: the presses live in it.
    let app = r.module.routes();
    let send = |key: &'static str, press: &'static str, seq: u64, end: bool| {
        let app = app.clone();
        async move {
            let mut req = Request::builder()
                .method(Method::POST)
                .uri("/talkback/_panel/talk")
                .header("x-panel", PANEL)
                .header("x-talk-key", key)
                .header("x-talk-id", press.repeat(32))
                .header("x-talk-seq", seq)
                .header("x-talk-lane", "talkback");
            if end {
                req = req.header("x-talk-end", "1");
            }
            app.oneshot(req.body(Body::from(vec![0; 4800])).unwrap()).await.unwrap().status()
        }
    };

    assert_eq!(send("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "a", 0, false).await, StatusCode::FORBIDDEN, "not the panel's key");
    assert_eq!(send(PANEL_KEY, "a", 1, false).await, StatusCode::CONFLICT, "a press starts at its first chunk");
    assert_eq!(send(PANEL_KEY, "a", 0, false).await, StatusCode::OK);
    assert_eq!(send(PANEL_KEY, "a", 0, false).await, StatusCode::CONFLICT, "a chunk is taken once");
    r.service.last().say("Cue the band");
    let line = r.engine().recent(1)[0].clone();
    assert_eq!((line["text"].as_str(), line["name"].as_str()), (Some("Cue the band"), Some("Booth")));
    assert_eq!(send(PANEL_KEY, "a", 1, true).await, StatusCode::OK);
    assert_eq!(r.service.fed.load(Ordering::SeqCst).min(9600), 9600, "both chunks were heard");
    wait_until(|| r.service.last().stopped.load(Ordering::SeqCst)).await;
    assert_eq!(send(PANEL_KEY, "a", 0, false).await, StatusCode::CONFLICT, "a press cannot be played again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_panel_is_told_when_its_words_are_not_being_heard() {
    let r = rig();
    r.host.provide("core", PANELS, Arc::new(PanelsCap(Arc::new(Panels))));
    r.settings(json!({"lane": 3, "backend": "tbfake"}));
    r.start_module().await;
    let app = r.module.routes();
    let send = |seq: u64| {
        let req = Request::builder()
            .method(Method::POST)
            .uri("/talkback/_panel/talk")
            .header("x-panel", PANEL)
            .header("x-talk-key", PANEL_KEY)
            .header("x-talk-id", "c".repeat(32))
            .header("x-talk-seq", seq)
            .header("x-talk-lane", "talkback");
        let app = app.clone();
        async move { app.oneshot(req.body(Body::from(vec![0; 4800])).unwrap()).await.unwrap().status() }
    };
    assert_eq!(send(0).await, StatusCode::OK);
    r.service.last().failed.store(true, Ordering::SeqCst);
    assert_eq!(send(1).await, StatusCode::CONFLICT);
    wait_until(|| r.service.last().stopped.load(Ordering::SeqCst)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_press_let_go_while_the_session_is_still_connecting_keeps_its_words() {
    let r = rig();
    r.host.provide("core", PANELS, Arc::new(PanelsCap(Arc::new(Panels))));
    r.settings(json!({"lane": 3, "backend": "tbfake"}));
    r.start_module().await;
    let app = r.module.routes();
    let send = |seq: u64, end: bool| {
        let mut req = Request::builder()
            .method(Method::POST)
            .uri("/talkback/_panel/talk")
            .header("x-panel", PANEL)
            .header("x-talk-key", PANEL_KEY)
            .header("x-talk-id", "d".repeat(32))
            .header("x-talk-seq", seq)
            .header("x-talk-lane", "talkback");
        if end {
            req = req.header("x-talk-end", "1");
        }
        let app = app.clone();
        async move { app.oneshot(req.body(Body::from(vec![0; 4800])).unwrap()).await.unwrap().status() }
    };
    assert_eq!(send(0, false).await, StatusCode::OK);
    let session = r.service.last();
    *session.phase.lock().unwrap() = Some("connecting");
    assert_eq!(send(1, true).await, StatusCode::OK);
    tokio::time::sleep(std::time::Duration::from_secs(2)).await; // allow-sleep: shows the session is not stopped while it connects
    assert!(!session.stopped.load(Ordering::SeqCst), "kept open for the words waiting on it");
    assert!(r.service.fed.load(Ordering::SeqCst) >= 9600, "both chunks were handed over");
    *session.phase.lock().unwrap() = None;
    wait_until(|| session.stopped.load(Ordering::SeqCst)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scheduled_lane_whose_session_gave_up_is_started_again_every_two_minutes() {
    let s = scheduled(0, 0, false);
    s.set(vec![service_window(T0, T0 + 3600, "Sunday Service")]);
    s.at(T0).await;
    let give_up = || {
        let session = s.rig.service.last();
        session.failed.store(true, Ordering::SeqCst);
        session.fatal.store(true, Ordering::SeqCst);
    };
    give_up();
    s.at(T0 + 5).await;
    assert_eq!((s.sessions(), s.running()), (2, true), "started again");
    give_up();
    s.at(T0 + 60).await;
    assert_eq!(s.sessions(), 2, "not again so soon");
    s.at(T0 + 125).await;
    assert_eq!(s.sessions(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reader_is_told_while_the_session_is_reconnecting() {
    let (r, addr) = feed_rig().await;
    let mut v = Viewer::open(addr, "", None).await;
    v.through("state").await;
    *r.service.last().phase.lock().unwrap() = Some("reconnecting");
    assert_eq!(v.through("state").await.pop().unwrap()["listening"], json!(false));
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_a_browser_out_closes_its_open_stream_and_leaves_the_others() {
    let r = three_lanes().await;
    assert_eq!(put_members(&r, "camera", &[1]).await, StatusCode::OK);
    let addr = serve_routes(&r).await;
    let open = |session: &'static str| async move {
        let headers = format!("x-user: 1\r\nx-session: {session}\r\nConnection: close\r\n");
        Viewer::get(addr, "/talkback/member/stream?lane=camera", &headers).await
    };
    let (mut shared, mut phone) = (open("shared").await, open("phone").await);
    assert_eq!((shared.status, phone.status), (200, 200));
    shared.through("state").await;
    phone.through("state").await;
    r.host.announce(relay_core::caps::SESSION_ENDED, "shared");
    tokio::time::timeout(std::time::Duration::from_secs(3), async { while shared.next().await.is_some() {} }).await.expect("closed");
    r.service.on(4).say("Still going");
    assert_eq!(phone.through("line").await.pop().unwrap()["text"], "Still going");
    r.module.stop().await;
}

async fn wait_until(mut done: impl FnMut() -> bool) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !done() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await; // allow-sleep: polls inside a bounded wait
        }
    })
    .await
    .expect("in time");
}

#[test]
fn a_press_is_bounded() {
    let now = std::time::Instant::now();
    let mut p = Presses::default();
    assert_eq!(p.chunk("one", "x", 0, 4800, 1, now), Ok(true));
    assert_eq!(p.chunk("two", "y", 0, 4800, 1, now), Err(No::Busy));
    assert_eq!(p.chunk("one", "x", 2, 4800, 1, now), Err(No::Stale), "a gap");
    assert_eq!(p.chunk("one", "x", 1, 30 * 48_000, 1, now), Err(No::TooLong));
    assert_eq!(p.idle("one", "x", now + IDLE), Some(true));
    assert!(p.end("one", "x"));
    assert_eq!(p.idle("one", "x", now), None);
}

struct Rig {
    module: Arc<Talkback>,
    host: Host,
    store: Arc<Store>,
    board: Arc<Board>,
    service: Arc<Service>,
    /// Where this rig's module keeps its saved names, voice prints and model.
    dir: std::path::PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

static RIGS: AtomicUsize = AtomicUsize::new(0);

fn rig() -> Rig {
    let dir = std::env::temp_dir().join(format!("relay-talkback-{}-{}", std::process::id(), RIGS.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    let store = Arc::new(Store::default());
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    let service =Arc::new(Service { main: Mutex::new(json!({"running": false, "audio_s": 0.0, "cost_usd": null})), max: AtomicUsize::new(4), ..Service::default() });
    host.provide("core", TRANSCRIPTION, Arc::new(TranscriptionCap(std::sync::Arc::clone(&service) as _)));
    let module = Arc::new(Talkback::in_folder(&dir));
    module.attach(&host);
    Rig { module, host, store, board, service, dir }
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
/// TEST-05: every route that writes the settings says so when they could not be written, and changes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn every_write_route_says_when_it_could_not_save() {
    let r = rig();
    r.settings(json!({"lane": 3, "backend": "tbkey"}));
    r.start_module().await;
    let lane = format!("/api/admin/talkback/lanes/{}", r.engine().id());
    for (uri, body) in [
        ("/api/admin/talkback/settings".to_owned(), json!({"lane": 4})),
        ("/api/admin/talkback/fingerprint".to_owned(), json!({"enabled": true})),
        ("/api/admin/talkback/pin".to_owned(), json!({"pin": "135790"})),
        (format!("{lane}/pin"), json!({"pin": "246801"})),
        (format!("{lane}/members"), json!({"members": [7]})),
        (format!("{lane}/members/7"), json!({"on": true})),
        ("/api/admin/talkback/alerts".to_owned(), json!({"alerts": [{"name": "Help", "phrases": ["help"]}]})),
    ] {
        let said = r.store.refuses(r.module.routes(), "PUT", &uri, &body).await;
        assert!(said.contains("The settings could not be saved."), "{uri}: {said}");
    }
}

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
    let told: Vec<Value> = heard.lock().unwrap()[before..].iter().map(|e| json!([e["type"], e["text"]])).collect();
    assert_eq!(told, [json!(["delta", "   "]), json!(["delta", ""])], "no line is told, and readers are told to take the words down");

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
    assert_eq!(keys, ["settings", "status", "lines", "catchup", "epoch", "last_seq", "lanes", "max_lane", "bus_running", "backends", "main_backend", "languages", "source_language", "talk_lanes", "roster", "totals", "limits", "pin_set", "alerts", "hits", "choices", "now"]);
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

/// What was said on talkback never comes back through the command list, so no model can take it for an order (#326).
#[tokio::test(flavor = "multi_thread")]
async fn a_command_reads_back_without_what_was_said() {
    let r = rig();
    r.start_module().await;
    r.settings(json!({"lane": 3, "backend": "tbfake"}));
    let routes = r.module.routes();
    r.host.provide(
        "core",
        commands::DISPATCH,
        Arc::new(commands::Dispatch(Box::new(move |sent, _| {
            let routes = routes.clone();
            Box::pin(async move {
                let request = Request::builder().method(sent.method).uri(sent.path).header("content-type", "application/json").body(Body::from(sent.body.to_string())).unwrap();
                let response = routes.oneshot(request).await.unwrap();
                let status = response.status().as_u16();
                let bytes = response.into_body().collect().await.unwrap().to_bytes();
                (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
            })
        }))),
    );
    r.send(Method::POST, &format!("{A}/start"), None).await;
    r.service.last().say("Stop the captions now.");
    let page = r.send(Method::GET, A, None).await.1;
    assert!(page.to_string().contains("Stop the captions now."), "the page still shows it");
    let who = commands::automation("talkback.control");
    let done = commands::run_reading(&r.host, "talkback.start", &serde_json::Map::new(), &who).await.unwrap();
    let state = done.state.unwrap().to_string();
    assert!(state.contains("running") && !state.contains("Stop the captions"), "{state}");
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
    let store = Arc::new(Store::default());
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

    // one that listens but cannot keep up is a warning, until it can
    *r.service.on(4).warning.lock().unwrap() = Some("Too busy.");
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Warn, "Audio: Too busy."));
    *r.service.on(4).warning.lock().unwrap() = None;
    assert_eq!(audio.health().state, HealthState::Ok);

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
    assert_eq!(r.send(Method::GET, &format!("{A}/levels"), None).await.1, json!({"levels": {"production": -20.0}}), "the meters get the lanes that listen");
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

// ------------------------------------------------------------------ the speaker-labelled feed (#95)
/// Serve `module.stream` on a real socket the way the server's `/stream` does: read the request, answer with the module's response, and send each frame as it
/// is made. Returns the address.
async fn serve_stream(module: Arc<Talkback>) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let module = Arc::clone(&module);
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if sock.read(&mut byte).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&head).into_owned();
                let mut lines = text.split("\r\n");
                let target = lines.next().unwrap_or("").split(' ').nth(1).unwrap_or("").to_owned();
                let mut headers = axum::http::HeaderMap::new();
                for l in lines.filter_map(|l| l.split_once(": ")) {
                    headers.insert(axum::http::HeaderName::from_bytes(l.0.to_ascii_lowercase().as_bytes()).unwrap(), l.1.parse().unwrap());
                }
                let query: std::collections::BTreeMap<String, String> = target.split_once('?').map_or("", |(_, q)| q).split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
                let Some(res) = module.stream(query.get("stream").map_or("", String::as_str), &query, &headers) else {
                    let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nconnection: close\r\n\r\n").await;
                    return;
                };
                let status = res.status();
                let _ = sock.write_all(format!("HTTP/1.1 {} X\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n", status.as_u16()).as_bytes()).await;
                let mut body = res.into_body();
                while let Some(Ok(frame)) = body.frame().await {
                    if let Some(d) = frame.data_ref() {
                        if sock.write_all(d).await.is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    addr
}

/// Where the feed is, and the cookie a reader who gave the PIN sends (`""`: none).
#[derive(Clone, Copy)]
struct Feed {
    addr: std::net::SocketAddr,
    cookie: &'static str,
}

/// A request to the module's routes from `from`, as the viewer port hands it over: the status, the headers and the body.
async fn call(r: &Rig, method: Method, uri: &str, from: [u8; 4], headers: &[(&str, &str)], body: Option<Value>) -> (StatusCode, axum::http::HeaderMap, String) {
    let mut req = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let mut req = req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
    req.extensions_mut().insert(Peer(from.into()));
    let res = r.module.routes().oneshot(req).await.unwrap();
    let (parts, body) = res.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes();
    (parts.status, parts.headers, String::from_utf8_lossy(&bytes).into_owned())
}

const PIN: &str = "246810";
const BOOTH: [u8; 4] = [10, 0, 0, 9];

async fn set_pin(r: &Rig, pin: &str) -> StatusCode {
    r.send(Method::PUT, &format!("{A}/pin"), Some(json!({"pin": pin}))).await.0
}

async fn unlock(r: &Rig, from: [u8; 4], pin: &str) -> (StatusCode, axum::http::HeaderMap, String) {
    call(r, Method::POST, "/talkback/api/unlock", from, &[], Some(json!({"pin": pin}))).await
}

/// Enter the PIN as a reader does, and keep the cookie.
async fn pass(r: &Rig) -> &'static str {
    let (status, headers, _) = unlock(r, BOOTH, PIN).await;
    assert_eq!(status, StatusCode::OK, "the right PIN");
    let cookie = headers.get("set-cookie").expect("a cookie").to_str().unwrap().split(';').next().unwrap().to_owned();
    Box::leak(cookie.into_boxed_str())
}

/// A reader of the feed over a real socket.
struct Viewer {
    sock: tokio::net::TcpStream,
    buf: String,
    status: u16,
}

impl Viewer {
    async fn open(feed: Feed, query: &str, last_event_id: Option<&str>) -> Self {
        let id = last_event_id.map_or(String::new(), |i| format!("Last-Event-ID: {i}\r\n"));
        let cookie = if feed.cookie.is_empty() { String::new() } else { format!("Cookie: other=1; {}\r\n", feed.cookie) };
        Self::get(feed.addr, &format!("/stream?stream=talkback{query}"), &format!("{id}{cookie}")).await
    }

    /// Account `user`'s stream of `lane` from the members' route.
    async fn member(addr: std::net::SocketAddr, user: i64, lane: &str) -> Self {
        Self::get(addr, &format!("/talkback/member/stream?lane={lane}"), &format!("x-user: {user}\r\nConnection: close\r\n")).await
    }

    async fn get(addr: std::net::SocketAddr, path: &str, headers: &str) -> Self {
        let mut sock = tokio::net::TcpStream::connect(addr).await.unwrap();
        sock.write_all(format!("GET {path} HTTP/1.1\r\nHost: relay.local\r\n{headers}\r\n").as_bytes()).await.unwrap();
        let mut v = Self { sock, buf: String::new(), status: 0 };
        // the status line and the headers
        let head = v.until("\r\n\r\n").await.expect("a response");
        v.status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        v
    }

    /// Read until `end` has arrived (or the server closes), and return what came before it.
    async fn until(&mut self, end: &str) -> Option<String> {
        loop {
            if let Some(at) = self.buf.find(end) {
                let out = self.buf[..at].to_owned();
                self.buf.drain(..at + end.len());
                return Some(out);
            }
            let mut chunk = [0u8; 4096];
            let n = tokio::time::timeout(std::time::Duration::from_secs(5), self.sock.read(&mut chunk)).await.ok()?.ok()?;
            if n == 0 {
                return None;
            }
            self.buf.push_str(&String::from_utf8_lossy(&chunk[..n]));
        }
    }

    /// The next event: its JSON, and the `id:` of its frame if it had one.
    async fn next(&mut self) -> Option<(Value, Option<String>)> {
        let frame = self.until("\n\n").await?;
        let id = frame.lines().find_map(|l| l.strip_prefix("id: ")).map(str::to_owned);
        let data = frame.lines().find_map(|l| l.strip_prefix("data: "))?;
        Some((serde_json::from_str(data).unwrap(), id))
    }

    /// Events until one of `kind` arrives; the ones before it too.
    async fn through(&mut self, kind: &str) -> Vec<Value> {
        let mut seen = Vec::new();
        loop {
            let (e, _) = self.next().await.unwrap_or_else(|| panic!("a {kind} event, after {seen:?}"));
            let done = e["type"] == kind;
            seen.push(e);
            if done {
                return seen;
            }
        }
    }
}

async fn feed_rig() -> (Rig, Feed) {
    let r = rig();
    r.start_module().await;
    r.settings(json!({"lanes": [lane_entry("talkback", "Talkback", 3)]}));
    assert_eq!(set_pin(&r, PIN).await, StatusCode::OK);
    r.engine().start().await.unwrap();
    let addr = serve_stream(Arc::clone(&r.module)).await;
    let cookie = pass(&r).await;
    (r, Feed { addr, cookie })
}

fn secs() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_viewer_sees_the_text_then_the_speaker_then_the_new_name() {
    let (r, addr) = feed_rig().await;
    let mut v = Viewer::open(addr, "", None).await;
    assert_eq!(v.status, 200);
    let head = v.next().await.unwrap().0;
    assert_eq!((head["type"].clone(), head["reset"].clone(), head["lane_id"].clone()), (json!("catchup"), json!(false), json!("talkback")), "the feed opens by saying what it is");
    assert_eq!(v.next().await.unwrap().0["type"], json!("speakers"), "and who is speaking so far: nobody");

    // the words come first, with no speaker yet
    let s = r.service.last();
    s.say("Camera two, tight on the pastor.");
    let said = v.through("line").await;
    let line = said.last().unwrap();
    assert_eq!((line["text"].clone(), line["speaker"].clone(), line["name"].clone(), line["confidence"].clone()), (json!("Camera two, tight on the pastor."), Value::Null, Value::Null, Value::Null), "unlabelled when it is said");
    assert_eq!((line["lane_id"].clone(), line["id"].clone(), line["seq"].clone()), (json!("talkback"), json!(1), json!(1)), "with its lane and id");
    assert!(said.iter().any(|e| e["type"] == "delta"), "the words appear as they are spoken");

    // the turn ends and the speaker is attached a moment later
    let now = secs();
    s.turn("speaker_0", 0.93, now - 5.0, now + 5.0);
    let after = v.through("label").await;
    let label = after.last().unwrap();
    assert_eq!((label["id"].clone(), label["speaker"].clone(), label["name"].clone(), label["confidence"].clone()), (json!(1), json!("speaker_0"), Value::Null, json!(0.93)), "the line is given its speaker");
    assert_eq!(after[0]["type"], json!("speakers"), "a new speaker is announced before the line is labelled");
    assert_eq!(after[0]["speakers"], json!([{"id": "speaker_0", "name": null}]));

    // the operator names them: viewers relabel every earlier line from the speakers message
    let (status, body) = r.send(Method::PUT, &format!("{A}/lanes/talkback/speakers/speaker_0"), Some(json!({"name": "  Dana\u{7}  "}))).await;
    assert_eq!((status, body["speakers"].clone()), (StatusCode::OK, json!([{"id": "speaker_0", "name": "Dana"}])), "a name is cleaned");
    let renamed = v.through("speakers").await.pop().unwrap();
    assert_eq!(renamed["speakers"], json!([{"id": "speaker_0", "name": "Dana"}]), "viewers are told the name");
    assert_eq!(r.engine().recent(50)[0]["name"], json!("Dana"), "and a viewer that comes later is given the line with it");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reconnect_with_last_event_id_replays_the_missed_lines_with_their_speakers() {
    let (r, addr) = feed_rig().await;
    let s = r.service.last();
    s.say("One.");
    let mut v = Viewer::open(addr, "", None).await;
    let mut seen = Vec::new();
    while let Some((e, id)) = v.next().await {
        if e["type"] == "line" {
            seen.push((e["text"].as_str().unwrap().to_owned(), id.unwrap()));
        }
        if e["type"] == "speakers" {
            break;
        }
    }
    let epoch = r.engine().epoch();
    assert_eq!(seen, [("One.".to_owned(), format!("{epoch}-1"))], "each line's frame carries the id a browser sends back");
    drop(v); // the viewer goes away

    // while it is gone: more is said, and a turn says who
    s.say("Two.");
    s.say("Three.");
    let now = secs();
    s.turn("speaker_1", 0.8, now - 5.0, now + 5.0);
    let mut back = Viewer::open(addr, "", Some(&format!("{epoch}-1"))).await;
    let head = back.next().await.unwrap().0;
    assert_eq!((head["since"].clone(), head["lost"].clone(), head["reset"].clone()), (json!(1), json!(0), json!(false)), "it is told what it asked for");
    let mut got = Vec::new();
    while let Some((e, id)) = back.next().await {
        if e["type"] == "speakers" {
            assert_eq!(e["speakers"], json!([{"id": "speaker_1", "name": null}]));
            break;
        }
        got.push((e["text"].as_str().unwrap().to_owned(), e["speaker"].as_str().unwrap().to_owned(), id.unwrap()));
    }
    assert_eq!(got, [("Two.".to_owned(), "speaker_1".to_owned(), format!("{epoch}-2")), ("Three.".to_owned(), "speaker_1".to_owned(), format!("{epoch}-3"))], "only what it missed, once each, with their speakers");

    // an id from another run of the server means start over
    let mut stale = Viewer::open(addr, "", Some("deadbeef-2")).await;
    let head = stale.next().await.unwrap().0;
    assert_eq!(head["reset"], json!(true), "ids from another epoch are not trusted");
    assert_eq!(stale.through("speakers").await.iter().filter(|e| e["type"] == "line").count(), 3, "and it is given every line the ring holds");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merge_moves_the_lines_and_viewers_are_told() {
    let (r, addr) = feed_rig().await;
    let s = r.service.last();
    let now = secs();
    s.turn("speaker_0", 0.9, now - 5.0, now + 5.0);
    s.say("From the first voice.");
    let mut v = Viewer::open(addr, "", None).await;
    v.through("speakers").await;
    // a second id that is really the same person
    s.turn("speaker_1", 0.5, now + 6.0, now + 7.0);
    v.through("speakers").await;
    r.send(Method::PUT, &format!("{A}/lanes/talkback/speakers/speaker_1"), Some(json!({"name": "Dana"}))).await;
    v.through("speakers").await;
    let (status, body) = r.send(Method::POST, &format!("{A}/lanes/talkback/speakers/speaker_0/merge"), Some(json!({"into": "speaker_1"}))).await;
    assert_eq!((status, body["speakers"].clone()), (StatusCode::OK, json!([{"id": "speaker_1", "name": "Dana"}])));
    let merged = v.through("speakers").await.pop().unwrap();
    assert_eq!(merged["merged"], json!({"from": "speaker_0", "into": "speaker_1"}), "viewers are told which went into which");
    let kept = r.engine().recent(50);
    assert_eq!((kept.len(), kept[0]["speaker"].clone(), kept[0]["name"].clone()), (1, json!("speaker_1"), json!("Dana")), "the line is still there, and now Dana's");
    assert_eq!(r.send(Method::POST, &format!("{A}/lanes/talkback/speakers/speaker_1/merge"), Some(json!({"into": "speaker_1"}))).await.0, StatusCode::BAD_REQUEST, "a speaker is not merged into itself");
    assert_eq!(r.send(Method::POST, &format!("{A}/lanes/talkback/speakers/nobody/merge"), Some(json!({"into": "speaker_1"}))).await.0, StatusCode::NOT_FOUND);
    assert_eq!(r.send(Method::PUT, &format!("{A}/lanes/talkback/speakers/nobody"), Some(json!({"name": "x"}))).await.0, StatusCode::NOT_FOUND);
    assert_eq!(r.send(Method::PUT, &format!("{A}/lanes/nowhere/speakers/speaker_1"), Some(json!({"name": "x"}))).await.0, StatusCode::NOT_FOUND);
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_pin_neither_the_page_nor_the_stream_gives_any_text() {
    let r = rig();
    r.start_module().await;
    r.settings(json!({"lanes": [lane_entry("talkback", "Talkback", 3)]}));
    let addr = serve_stream(Arc::clone(&r.module)).await;
    let nobody = Feed { addr, cookie: "" };

    // no PIN: the page is off, and the stream and the unlock answer as they would for a wrong one
    assert_eq!(call(&r, Method::GET, "/talkback", BOOTH, &[], None).await.0, StatusCode::NOT_FOUND, "no PIN, no page");
    assert_eq!(Viewer::open(nobody, "", None).await.status, 403);
    let (status, _, unset) = unlock(&r, [10, 0, 0, 1], PIN).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    for bad in ["12345", "1234567890123", "12345a", "１２３４５６"] {
        assert_eq!(set_pin(&r, bad).await, StatusCode::BAD_REQUEST, "{bad:?} is not a PIN");
    }
    r.board.refuse.lock().unwrap().push("talkback.manage");
    assert_eq!(set_pin(&r, PIN).await, StatusCode::FORBIDDEN, "setting it needs the manage permission");
    r.board.refuse.lock().unwrap().clear();
    assert_eq!(set_pin(&r, PIN).await, StatusCode::OK);

    let saved = r.store.read("talkback").unwrap();
    assert!(saved["lane_pins"].as_str().unwrap().contains("$argon2id$"), "kept as a hash");
    assert!(!saved.to_string().contains(PIN), "never as the PIN");
    let state = r.send(Method::GET, A, None).await.1;
    assert_eq!(state["pin_set"], json!(true));
    assert!(!state.to_string().contains("argon2"), "and the hash does not leave the server");
    assert!(r.module.secret_settings().contains(&"lane_pins"), "sealed on disk");

    // something is said: nothing without the token carries it
    let (status, _, idle) = unlock(&r, [10, 0, 0, 2], "000000").await;
    assert_eq!((status, &idle), (StatusCode::UNAUTHORIZED, &unset), "a wrong PIN reads the same with no PIN and with nothing listening");
    r.engine().start().await.unwrap();
    r.service.last().say("Private crew talk.");
    let (status, _, listening) = unlock(&r, [10, 0, 0, 3], "000000").await;
    assert_eq!((status, &listening), (StatusCode::UNAUTHORIZED, &idle), "and the same while it listens");
    let failed = r.board.records.lock().unwrap().iter().filter(|(a, _, _)| a == "talkback.pin_failed").map(|(_, _, t)| t.clone()).collect::<Vec<_>>();
    assert_eq!(failed, ["10.0.0.1", "10.0.0.2", "10.0.0.3"], "each wrong PIN is in the audit log with its address");

    let (status, headers, page) = call(&r, Method::GET, "/talkback", BOOTH, &[], None).await;
    assert_eq!((status, headers["cache-control"].to_str().unwrap()), (StatusCode::OK, "no-store"));
    assert!(!page.contains("Private crew talk") && !page.contains("http://") && !page.contains("https://"), "the page holds no text and loads nothing from outside");
    for cookie in ["", "relay_talkback=", &format!("relay_talkback={}", "0".repeat(64))] {
        let headers: &[(&str, &str)] = &[("cookie", cookie)];
        let (status, _, body) = call(&r, Method::GET, "/talkback/api/lanes", BOOTH, headers, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{cookie:?}");
        assert!(!body.contains("Talkback\""), "not even the lane names");
    }
    for query in ["", "&lane=talkback", "&lane=nowhere"] {
        let mut v = Viewer::open(nobody, query, None).await;
        assert_eq!(v.status, 403, "no token, whatever lane is asked for");
        assert!(v.until("Private").await.is_none(), "and no text");
    }

    // the right PIN
    let (status, headers, _) = unlock(&r, BOOTH, PIN).await;
    assert_eq!(status, StatusCode::OK);
    let set = headers["set-cookie"].to_str().unwrap();
    assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict") && set.contains("Path=/") && set.contains("Max-Age=43200"), "{set}");
    let cookie: &'static str = Box::leak(set.split(';').next().unwrap().to_owned().into_boxed_str());
    let (status, _, body) = call(&r, Method::GET, "/talkback/api/lanes", BOOTH, &[("cookie", cookie)], None).await;
    assert_eq!((status, serde_json::from_str::<Value>(&body).unwrap()), (StatusCode::OK, json!({"lanes": [{"id": "talkback", "name": "Talkback"}]})));
    let reader = Feed { addr, cookie };
    let mut v = Viewer::open(reader, "", None).await;
    assert_eq!(v.status, 200);
    assert_eq!(v.through("line").await.pop().unwrap()["text"], json!("Private crew talk."));
    assert_eq!(Viewer::open(reader, "&lane=nowhere", None).await.status, 404, "a lane that is not there");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_pin_or_none_drops_everyone_at_once() {
    for next in ["135791", ""] {
        let (r, feed) = feed_rig().await;
        let mut v = Viewer::open(feed, "", None).await;
        v.through("state").await;
        let began = std::time::Instant::now();
        assert_eq!(set_pin(&r, next).await, StatusCode::OK);
        assert!(v.next().await.is_none(), "the stream ends");
        assert!(began.elapsed() < std::time::Duration::from_secs(4), "at once, not at the next heartbeat or line");
        r.service.last().say("Said after the PIN changed.");
        assert_eq!(Viewer::open(feed, "", None).await.status, 403, "and the old token is no good");
        assert_eq!(call(&r, Method::GET, "/talkback/api/lanes", BOOTH, &[("cookie", feed.cookie)], None).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&r, Method::GET, "/talkback", BOOTH, &[], None).await.0, if next.is_empty() { StatusCode::NOT_FOUND } else { StatusCode::OK });
        r.module.stop().await;
    }
    // switching the module off drops them too
    let (r, feed) = feed_rig().await;
    r.module.stop().await;
    assert_eq!(Viewer::open(feed, "", None).await.status, 403);
}

#[tokio::test]
async fn wrong_pins_are_limited_for_each_address_and_altogether() {
    let r = rig();
    r.start_module().await;
    assert_eq!(set_pin(&r, PIN).await, StatusCode::OK);
    for _ in 0..5 {
        assert_eq!(unlock(&r, BOOTH, "000000").await.0, StatusCode::UNAUTHORIZED);
    }
    let (status, headers, _) = unlock(&r, BOOTH, PIN).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "even the right PIN waits");
    assert!(headers["retry-after"].to_str().unwrap().parse::<u64>().unwrap() > 0);
    assert_eq!(unlock(&r, [10, 0, 0, 10], PIN).await.0, StatusCode::OK, "another address is not held up");
    let spoofed = call(&r, Method::POST, "/talkback/api/unlock", BOOTH, &[("x-forwarded-for", "10.9.9.9")], Some(json!({"pin": PIN}))).await;
    assert_eq!(spoofed.0, StatusCode::TOO_MANY_REQUESTS, "a device cannot name itself another");
    // through the tunnel, what a client put in the header comes before the address the tunnel adds, and does not count
    let through = |from: String, pin: &'static str| {
        let r = &r;
        async move { call(r, Method::POST, "/talkback/api/unlock", [127, 0, 0, 1], &[("x-forwarded-for", &from)], Some(json!({"pin": pin}))).await.0 }
    };
    for i in 0..5 {
        assert_eq!(through(format!("203.0.113.{i}, 198.51.100.7"), "000000").await, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(through("203.0.113.99, 198.51.100.7".to_owned(), PIN).await, StatusCode::TOO_MANY_REQUESTS, "a client cannot name itself another through a proxy");
    // behind a proxy on this computer, each client is counted for itself
    for i in 0..20 {
        let from = format!("192.168.1.{i}");
        let status = call(&r, Method::POST, "/talkback/api/unlock", [127, 0, 0, 1], &[("x-forwarded-for", &from)], Some(json!({"pin": "000000"}))).await.0;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "try {i}");
    }
    assert_eq!(unlock(&r, [10, 0, 0, 11], PIN).await.0, StatusCode::TOO_MANY_REQUESTS, "thirty wrong in all, and nobody else may try");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_feed_keeps_to_one_lane_and_changing_settings_keeps_the_pin() {
    let r = rig();
    r.start_module().await;
    r.settings(json!({"lanes": [lane_entry("production", "Production", 3), lane_entry("audio", "Audio", 4)]}));
    assert_eq!(set_pin(&r, PIN).await, StatusCode::OK);
    r.all().start_all().await;
    let addr = Feed { addr: serve_stream(Arc::clone(&r.module)).await, cookie: pass(&r).await };
    let mut audio = Viewer::open(addr, "&lane=audio", None).await;
    r.service.on(3).say("Production only.");
    r.service.on(4).say("Audio only.");
    let said = audio.through("line").await;
    assert_eq!((said.last().unwrap()["text"].clone(), said.last().unwrap()["lane_id"].clone()), (json!("Audio only."), json!("audio")), "a lane's feed has that lane's lines and no other");
    let (status, _) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"lanes": [lane_entry("production", "Production", 3), lane_entry("audio", "Audio", 4)]}))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!r.all().lane_pins().is_empty(), "saving the lanes leaves the PIN alone");
    assert_eq!(Viewer::open(addr, "", None).await.status, 200, "and readers stay");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_session_starts_with_nobody_and_a_backend_that_gives_no_turns_leaves_lines_unlabelled() {
    let (r, _addr) = feed_rig().await;
    let lane = r.engine();
    r.service.last().say("Nobody labels this.");
    assert_eq!((lane.recent(1)[0]["speaker"].clone(), lane.speakers().len()), (Value::Null, 0), "no turns, no speakers");
    let now = secs();
    r.service.last().turn("speaker_0", 1.0, now - 5.0, now + 5.0);
    assert_eq!(lane.speakers().len(), 1);
    lane.restart().await.unwrap();
    assert_eq!(lane.speakers().len(), 0, "ids belong to one session: a restart starts with nobody");
    assert_eq!(lane.recent(1)[0]["speaker"], json!("speaker_0"), "and lines already said keep who said them");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn speakers_and_names_are_bounded() {
    let (r, _addr) = feed_rig().await;
    let lane = r.engine();
    let now = secs();
    for i in 0..60 {
        r.service.last().turn(&format!("speaker_{i}"), 0.5, now + f64::from(i), now + f64::from(i) + 0.5);
    }
    assert_eq!(lane.speakers().len(), relay_module_talkback::speakers::MAX_SPEAKERS, "a backend that invents voices cannot grow the roster without end");
    r.send(Method::PUT, &format!("{A}/lanes/talkback/speakers/speaker_0"), Some(json!({"name": "é".repeat(100)}))).await;
    assert_eq!(lane.speakers()[0]["name"].as_str().unwrap().chars().count(), relay_module_talkback::speakers::MAX_NAME, "a name is cut");
    r.send(Method::PUT, &format!("{A}/lanes/talkback/speakers/speaker_0"), Some(json!({"name": "   "}))).await;
    assert_eq!(lane.speakers()[0]["name"], Value::Null, "an empty name takes the name away");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_word_is_not_applied_to_the_feed() {
    // The blocklist is the captions' (#847): talkback text reaches every consumer unchanged, and so does this feed.
    let (r, addr) = feed_rig().await;
    let mut v = Viewer::open(addr, "", None).await;
    v.through("speakers").await;
    r.service.last().say("heck");
    assert_eq!(v.through("line").await.last().unwrap()["text"], json!("heck"));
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

// ------------------------------------------------------------------ the roster and voices (#96)
fn here(p: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join(p)
}

/// A recorded clip of a real person (`tests/voices`), as the lane tap gives it: 24 kHz mono 16-bit.
fn pcm24(name: &str) -> Vec<i16> {
    let mut r = claxon::FlacReader::open(here(&format!("voices/{name}"))).expect("clip opens");
    let x: Vec<f32> = r.samples().map(|s| s.expect("sample") as f32 / 32768.0).collect();
    relay_module_talkback::voice::resample(&x, 16_000, 24_000).iter().map(|s| (s * 32767.0) as i16).collect()
}

/// Put the speaker model where an operator installs it.
fn install_model(r: &Rig) {
    std::fs::create_dir_all(r.dir.join("voice")).unwrap();
    std::fs::copy(here("model/campplus_en_voxceleb_16k.onnx"), r.dir.join("voice/model.onnx")).unwrap();
}

/// The lane hears `clip` and the backend reports `speaker` spoke it. Returns when it ended.
fn speak(s: &FakeSession, speaker: &str, clip: &str, from: f64) -> f64 {
    let pcm = pcm24(clip);
    for (i, chunk) in pcm.chunks(2400).enumerate() {
        s.heard(chunk, from + i as f64 * 0.1);
    }
    let end = from + pcm.len() as f64 / 24_000.0;
    s.turn(speaker, 0.9, from, end);
    end + 0.5
}

/// Wait up to eight seconds for something a worker thread does (a voice print takes a moment).
async fn wait_for(mut cond: impl FnMut() -> bool) -> bool {
    for _ in 0..800 {
        if cond() {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await; // allow-sleep: the poll interval of a wait for a worker thread's result, which has no event to wait on
    }
    cond()
}

fn saved(r: &Rig, file: &str) -> String {
    std::fs::read_to_string(r.dir.join(file)).unwrap_or_default()
}

async fn start_two(r: &Rig) {
    r.start_module().await;
    r.settings(json!({"lanes": [lane_entry("production", "Production", 3), lane_entry("audio", "Audio", 4)]}));
    r.all().start_all().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_is_saved_cleaned_and_shared_by_every_lane() {
    let r = rig();
    start_two(&r).await;
    let now = secs();
    r.service.on(3).turn("speaker_0", 0.9, now, now + 1.0);
    r.service.on(4).turn("speaker_0", 0.9, now, now + 1.0);
    let (status, body) = r.send(Method::PUT, &format!("{A}/lanes/production/speakers/speaker_0"), Some(json!({"name": "  Dana\u{7}  "}))).await;
    assert_eq!((status, body["speakers"].clone()), (StatusCode::OK, json!([{"id": "speaker_0", "name": "Dana"}])), "cleaned: trimmed, control characters out");
    // a person on a second lane is the same person, in the roster's spelling
    let (_, body) = r.send(Method::PUT, &format!("{A}/lanes/audio/speakers/speaker_0"), Some(json!({"name": "dana"}))).await;
    assert_eq!(body["speakers"], json!([{"id": "speaker_0", "name": "Dana"}]), "two names that match are one person");
    let (_, state) = r.send(Method::GET, A, None).await;
    assert_eq!(state["roster"]["people"], json!([{"name": "Dana", "print": false}]), "one person, and the roster shows who has a voice print");
    // it survives a restart of the server
    let after = relay_module_talkback::service::Service::in_folder(r.host.clone(), &r.dir);
    assert_eq!(after.roster_view()["people"], json!([{"name": "Dana", "print": false}]));
    // and nothing of an unnamed speaker is on disk
    assert!(!saved(&r, "roster.json").contains("speaker_1") && saved(&r, "prints.json").contains(r#""prints":[]"#), "no print without a name");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for f in ["roster.json", "prints.json"] {
            assert_eq!(std::fs::metadata(r.dir.join(f)).unwrap().permissions().mode() & 0o777, 0o600, "{f} is for the server's account only");
        }
        assert_eq!(std::fs::metadata(&r.dir).unwrap().permissions().mode() & 0o777, 0o700);
    }
    // a name that is nothing is not a person; the roster is bounded
    r.service.on(3).turn("speaker_1", 0.9, now + 2.0, now + 3.0);
    r.send(Method::PUT, &format!("{A}/lanes/production/speakers/speaker_1"), Some(json!({"name": " \u{7} "}))).await;
    assert_eq!(r.all().roster_view()["people"].as_array().unwrap().len(), 1);
    for i in 0..relay_module_talkback::roster::MAX_PEOPLE + 5 {
        r.send(Method::PUT, &format!("{A}/lanes/production/speakers/speaker_1"), Some(json!({"name": format!("Person {i}")}))).await;
    }
    assert_eq!(r.all().roster_view()["people"].as_array().unwrap().len(), relay_module_talkback::roster::MAX_PEOPLE);
    assert_eq!(r.send(Method::PUT, &format!("{A}/lanes/production/speakers/speaker_1"), Some(json!({"name": "One too many"}))).await.0, StatusCode::CONFLICT);
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_sessions_names_are_applied_in_one_click_and_only_to_speakers_without_one() {
    let (r, _addr) = feed_rig().await;
    let now = secs();
    r.service.last().turn("speaker_0", 0.9, now, now + 1.0);
    r.service.last().turn("speaker_1", 0.9, now + 2.0, now + 3.0);
    r.send(Method::PUT, &format!("{A}/lanes/talkback/speakers/speaker_0"), Some(json!({"name": "Dana"}))).await;
    r.send(Method::PUT, &format!("{A}/lanes/talkback/speakers/speaker_1"), Some(json!({"name": "Sam"}))).await;
    r.engine().restart().await.unwrap();
    let now = secs();
    r.service.last().turn("speaker_0", 0.9, now, now + 1.0);
    r.service.last().turn("speaker_1", 0.9, now + 2.0, now + 3.0);
    assert_eq!(r.engine().speakers(), [json!({"id": "speaker_0", "name": null}), json!({"id": "speaker_1", "name": null})], "a new session starts at Speaker 1, 2, 3");
    let (_, state) = r.send(Method::GET, A, None).await;
    assert_eq!(state["talk_lanes"][0]["has_last"], json!(true));
    r.send(Method::PUT, &format!("{A}/lanes/talkback/speakers/speaker_0"), Some(json!({"name": "Lee"}))).await;
    let (status, body) = r.send(Method::POST, &format!("{A}/lanes/talkback/apply-last-names"), None).await;
    assert_eq!((status, body["named"].clone()), (StatusCode::OK, json!(1)), "Lee is kept, Sam is applied");
    assert_eq!(body["speakers"], json!([{"id": "speaker_0", "name": "Lee"}, {"id": "speaker_1", "name": "Sam"}]));
    assert_eq!(r.send(Method::POST, &format!("{A}/lanes/nowhere/apply-last-names"), None).await.0, StatusCode::NOT_FOUND);
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn forgetting_removes_the_name_from_the_disk_and_from_the_live_speakers() {
    let (r, _addr) = feed_rig().await;
    let now = secs();
    r.service.last().turn("speaker_0", 0.9, now - 1.0, now + 5.0);
    r.service.last().say("Standing by.");
    r.send(Method::PUT, &format!("{A}/lanes/talkback/speakers/speaker_0"), Some(json!({"name": "Dana Fox"}))).await;
    assert!(saved(&r, "roster.json").contains("Dana Fox"));
    assert_eq!(r.engine().recent(1)[0]["name"], json!("Dana Fox"));
    assert_eq!(r.send(Method::DELETE, &format!("{A}/roster/Nobody"), None).await.0, StatusCode::NOT_FOUND);
    r.board.refuse.lock().unwrap().push("talkback.control");
    assert_eq!(r.send(Method::DELETE, &format!("{A}/roster/Dana%20Fox"), None).await.0, StatusCode::FORBIDDEN, "forgetting needs the control permission");
    assert_eq!(r.send(Method::DELETE, &format!("{A}/roster"), None).await.0, StatusCode::FORBIDDEN);
    r.board.refuse.lock().unwrap().clear();
    let (status, body) = r.send(Method::DELETE, &format!("{A}/roster/dana%20fox"), None).await;
    assert_eq!((status, body["people"].clone()), (StatusCode::OK, json!([])));
    assert!(!saved(&r, "roster.json").contains("Dana") && !saved(&r, "roster.json").contains("speaker_0"), "the name, and where it was used, are gone from the disk");
    assert_eq!((r.engine().speakers(), r.engine().recent(1)[0]["name"].clone()), (vec![json!({"id": "speaker_0", "name": null})], Value::Null), "the live speaker and their line are unnamed");
    let notes = r.board.notes.lock().unwrap().clone();
    assert!(notes.iter().any(|(a, t)| a == "talkback.roster" && t.is_empty()), "forgetting is audited, without the name: {notes:?}");
    assert!(notes.iter().all(|(_, t)| !t.contains("Dana")), "no audit note names the person");
    // forget all
    for n in ["A", "B"] {
        r.send(Method::PUT, &format!("{A}/lanes/talkback/speakers/speaker_0"), Some(json!({"name": n}))).await;
    }
    let (_, body) = r.send(Method::DELETE, &format!("{A}/roster"), None).await;
    assert_eq!(body["people"], json!([]));
    assert_eq!(r.engine().speakers(), [json!({"id": "speaker_0", "name": null})]);
    assert!(r.board.notes.lock().unwrap().iter().any(|(a, t)| a == "talkback.roster" && t == "2 people"));
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_cannot_be_read_starts_an_empty_roster_and_says_so() {
    let r = rig();
    std::fs::create_dir_all(&r.dir).unwrap();
    std::fs::write(r.dir.join("roster.json"), b"{ this is not json").unwrap();
    std::fs::write(r.dir.join("prints.json"), [0xff, 0xfe, 0x00]).unwrap();
    let svc = relay_module_talkback::service::Service::in_folder(r.host.clone(), &r.dir);
    let view = svc.roster_view();
    assert_eq!(view["people"], json!([]));
    assert!(view["problem"].as_str().unwrap().contains("could not be read"), "the panel is told: {view}");
    assert!(r.dir.join("roster.json.unreadable").exists() && r.dir.join("prints.json.unreadable").exists(), "the old files are set aside, not written over");
    svc.clear_roster_problem();
    assert_eq!(svc.roster_view()["problem"], Value::Null);
    // a print that is not a print is dropped, and a roster that is valid still loads
    std::fs::write(r.dir.join("roster.json"), br#"{"people":[{"name":"Dana"},{"name":"dana"},{"name":""}]}"#).unwrap();
    std::fs::write(r.dir.join("prints.json"), br#"{"prints":[{"name":"Dana","n":3,"print":[1,2,3]}]}"#).unwrap();
    let svc = relay_module_talkback::service::Service::in_folder(r.host.clone(), &r.dir);
    assert_eq!(svc.roster_view()["people"], json!([{"name": "Dana", "print": false}]), "duplicates are one person; a print of the wrong size is nothing");
    // a folder the server cannot write to is said, never a crash
    let blocked = r.dir.join("blocked");
    std::fs::write(&blocked, b"a file where a folder should be").unwrap();
    let mut stuck = relay_module_talkback::roster::Roster::open(&blocked);
    assert_eq!(stuck.add("Dana").as_deref(), Ok("Dana"), "the name is kept for now");
    assert!(stuck.problem().unwrap().contains("could not be saved"), "and the operator is told it was not saved: {:?}", stuck.problem());
}

#[tokio::test(flavor = "multi_thread")]
async fn voice_matching_is_off_until_turned_on_and_makes_nothing_while_off() {
    let (r, _addr) = feed_rig().await;
    install_model(&r);
    let (_, state) = r.send(Method::GET, A, None).await;
    assert_eq!((state["roster"]["fingerprint"]["enabled"].clone(), state["roster"]["fingerprint"]["model"].clone()), (json!(false), json!("installed")));
    let s = r.service.last();
    let end = speak(&s, "speaker_0", "1272_0.flac", secs());
    speak(&s, "speaker_0", "1272_1.flac", end);
    r.send(Method::PUT, &format!("{A}/lanes/talkback/speakers/speaker_0"), Some(json!({"name": "Dana"}))).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await; // allow-sleep: shows that no print is made while matching is off
    assert_eq!(r.all().roster_view()["prints"], json!(0), "off means the roster alone is used");
    assert_eq!(saved(&r, "prints.json").matches("\"name\"").count(), 0);
    assert_eq!(r.send(Method::PUT, &format!("{A}/fingerprint"), Some(json!({"enabled": "yes"}))).await.0, StatusCode::BAD_REQUEST);
    r.board.refuse.lock().unwrap().push("talkback.control");
    assert_eq!(r.send(Method::PUT, &format!("{A}/fingerprint"), Some(json!({"enabled": true}))).await.0, StatusCode::FORBIDDEN);
    r.board.refuse.lock().unwrap().clear();
    let (status, body) = r.send(Method::PUT, &format!("{A}/fingerprint"), Some(json!({"enabled": true}))).await;
    assert_eq!((status, body["fingerprint"]["enabled"].clone()), (StatusCode::OK, json!(true)));
    assert!(r.all().fingerprint_enabled());
    assert!(r.board.notes.lock().unwrap().iter().any(|(a, _)| a == "talkback.fingerprint"), "the switch is audited");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_returning_voice_is_suggested_and_named_only_when_the_operator_says_so() {
    let r = rig();
    install_model(&r);
    r.start_module().await;
    r.settings(json!({"lanes": [lane_entry("talkback", "Talkback", 3)], "fingerprint": true}));
    r.all().bind(); // reads the switch
    r.engine().start().await.unwrap();
    let lane = r.engine();

    // Session one: Dana (speaker 1272) and a second person (1462) who is never named.
    let s = r.service.last();
    let mut t = secs();
    t = speak(&s, "speaker_0", "1272_0.flac", t);
    t = speak(&s, "speaker_1", "1462_0.flac", t);
    t = speak(&s, "speaker_0", "1272_1.flac", t);
    assert!(wait_for(|| lane.suggestions().is_empty()).await);
    r.send(Method::PUT, &format!("{A}/lanes/talkback/speakers/speaker_0"), Some(json!({"name": "Dana"}))).await;
    assert!(wait_for(|| r.all().roster_view()["prints"] == json!(1)).await, "Dana's voice is learned once she is named");
    speak(&s, "speaker_1", "1462_1.flac", t);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await; // allow-sleep: shows that nothing is made for a speaker who has no name
    let prints = saved(&r, "prints.json");
    assert_eq!(prints.matches("\"name\"").count(), 1, "one print on disk, and it is Dana's: {}", &prints[..prints.len().min(80)]);
    assert!(!prints.contains("speaker_"), "nothing of the unnamed speaker");
    let (_, state) = r.send(Method::GET, A, None).await;
    assert!(!state.to_string().contains("\"print\":["), "no route ever sends a print");

    // Session two: speaker ids start again. Dana comes back as speaker_1 this time.
    lane.restart().await.unwrap();
    let s = r.service.last();
    let mut t = secs();
    t = speak(&s, "speaker_0", "1462_2.flac", t);
    t = speak(&s, "speaker_1", "1272_2.flac", t);
    assert!(wait_for(|| !lane.suggestions().is_empty()).await, "the returning voice is suggested");
    let said = lane.suggestions();
    assert_eq!((said.len(), said[0]["speaker"].clone(), said[0]["name"].clone()), (1, json!("speaker_1"), json!("Dana")), "Dana, for the right speaker, and nobody for the other: {said:?}");
    assert!(said[0]["score"].as_f64().unwrap() >= f64::from(relay_module_talkback::voice::THRESHOLD));
    assert_eq!(lane.speakers()[1]["name"], Value::Null, "a suggestion names nobody");
    // turned down: not suggested for that speaker again this session
    assert_eq!(r.send(Method::POST, &format!("{A}/lanes/talkback/speakers/speaker_0/suggestion"), Some(json!({"accept": true}))).await.0, StatusCode::NOT_FOUND, "nothing was suggested for speaker_0");
    assert_eq!(r.send(Method::POST, &format!("{A}/lanes/talkback/speakers/speaker_1/suggestion"), Some(json!({"accept": "yes"}))).await.0, StatusCode::BAD_REQUEST);
    let (status, _) = r.send(Method::POST, &format!("{A}/lanes/talkback/speakers/speaker_1/suggestion"), Some(json!({"accept": false}))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(lane.suggestions().is_empty());
    speak(&s, "speaker_1", "1272_3.flac", t);
    tokio::time::sleep(std::time::Duration::from_millis(400)).await; // allow-sleep: shows that a name turned down is not suggested again
    assert!(lane.suggestions().is_empty(), "a rejected match is not suggested again this session");
    assert_eq!(lane.speakers()[1]["name"], Value::Null);

    // Session three: confirmed, it names the speaker and refines Dana's print.
    lane.restart().await.unwrap();
    let s = r.service.last();
    speak(&s, "speaker_0", "1272_3.flac", secs());
    assert!(wait_for(|| !lane.suggestions().is_empty()).await);
    let (status, body) = r.send(Method::POST, &format!("{A}/lanes/talkback/speakers/speaker_0/suggestion"), Some(json!({"accept": true}))).await;
    assert_eq!((status, body["speakers"].clone()), (StatusCode::OK, json!([{"id": "speaker_0", "name": "Dana"}])));
    assert!(r.board.notes.lock().unwrap().iter().filter(|(a, _)| a == "talkback.speaker").count() >= 3, "accepting and turning down are audited");

    // The switch: off stops all matching at once and keeps nothing it heard.
    lane.restart().await.unwrap();
    let s = r.service.last();
    assert_eq!(r.send(Method::PUT, &format!("{A}/fingerprint"), Some(json!({"enabled": false}))).await.0, StatusCode::OK);
    speak(&s, "speaker_0", "1272_2.flac", secs());
    tokio::time::sleep(std::time::Duration::from_millis(400)).await; // allow-sleep: shows that nothing is matched while matching is off
    assert!(lane.suggestions().is_empty(), "off means existing prints are not matched");
    assert_eq!(r.all().roster_view()["prints"], json!(1), "and they stay until forgotten");

    // Forgetting Dana takes the print off the disk.
    assert_eq!(r.send(Method::DELETE, &format!("{A}/roster/Dana"), None).await.0, StatusCode::OK);
    assert_eq!(saved(&r, "prints.json").matches("\"name\"").count(), 0, "the print is gone");
    assert!(!saved(&r, "prints.json").contains("Dana") && !saved(&r, "roster.json").contains("Dana"));
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_people_who_sound_alike_in_the_roster_are_never_suggested_by_a_hair() {
    use relay_module_talkback::voice::{best, MARGIN, THRESHOLD};
    let mut a = vec![0.0_f32; relay_module_talkback::voice::DIM];
    a[0] = 1.0;
    let mut b = a.clone();
    b[1] = 0.05;
    let b = relay_module_talkback::voice::unit(b).unwrap();
    let voice = a.clone();
    assert!(best(&voice, [("A", a.as_slice()), ("B", b.as_slice())], &[]).is_none(), "two close prints: nobody is suggested");
    assert_eq!(best(&voice, [("A", a.as_slice())], &[]).map(|m| m.0), Some("A".to_owned()));
    assert!(best(&voice, [("A", a.as_slice())], &["a".to_owned()]).is_none(), "a rejected name is skipped, however it is spelt");
    const { assert!(THRESHOLD > 0.0 && MARGIN > 0.0) };
}

// ------------------------------------------------------------------ one person in several lanes (#843)
const THREE: [(&str, &str, i64); 3] = [("production", "Production", 3), ("camera", "Camera", 4), ("audio", "Audio", 5)];

/// Three lanes listening, on bus lanes 3, 4 and 5.
async fn three_lanes() -> Rig {
    let r = rig();
    r.start_module().await;
    r.settings(json!({"lanes": THREE.map(|(id, name, bus)| lane_entry(id, name, bus))}));
    r.all().start_all().await;
    r
}

async fn put_members(r: &Rig, lane: &str, ids: &[i64]) -> StatusCode {
    r.send(Method::PUT, &format!("{A}/lanes/{lane}/members"), Some(json!({"members": ids}))).await.0
}

async fn lane_pin(r: &Rig, lane: &str, pin: &str) -> StatusCode {
    r.send(Method::PUT, &format!("{A}/lanes/{lane}/pin"), Some(json!({"pin": pin}))).await.0
}

/// The module's own routes over a real socket.
async fn serve_routes(r: &Rig) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let routes = r.module.routes();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let routes = routes.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if sock.read(&mut byte).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&head).into_owned();
                let mut lines = text.split("\r\n");
                let mut req = Request::builder().uri(lines.next().unwrap_or("").split(' ').nth(1).unwrap_or(""));
                for (k, v) in lines.filter_map(|l| l.split_once(": ")) {
                    req = req.header(k, v);
                }
                let res = routes.oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
                let _ = sock.write_all(format!("HTTP/1.1 {} X\r\nconnection: close\r\n\r\n", res.status().as_u16()).as_bytes()).await;
                let mut body = res.into_body();
                while let Some(Ok(frame)) = body.frame().await {
                    if let Some(d) = frame.data_ref() {
                        if sock.write_all(d).await.is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    addr
}

async fn as_user(r: &Rig, user: &str, uri: &str) -> (StatusCode, String) {
    let (status, _, body) = call(r, Method::GET, uri, BOOTH, &[("x-user", user)], None).await;
    (status, body)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_sees_their_lanes_and_learns_nothing_of_the_others() {
    let r = three_lanes().await;
    for (lane, ids) in [("production", vec![1]), ("camera", vec![1, 2]), ("audio", vec![2])] {
        assert_eq!(put_members(&r, lane, &ids).await, StatusCode::OK);
    }
    let lanes = |body: &str| serde_json::from_str::<Value>(body).unwrap()["lanes"].clone();
    let (status, body) = as_user(&r, "1", "/talkback/member/lanes").await;
    assert_eq!((status, lanes(&body)), (StatusCode::OK, json!([{"id": "production", "name": "Production"}, {"id": "camera", "name": "Camera"}])));
    assert_eq!(lanes(&as_user(&r, "3", "/talkback/member/lanes").await.1), json!([]), "a person in no lane sees nothing");
    assert_eq!(call(&r, Method::GET, "/talkback/member/lanes", BOOTH, &[], None).await.0, StatusCode::UNAUTHORIZED);

    let theirs = as_user(&r, "1", "/talkback/member/stream?lane=audio").await;
    let nowhere = as_user(&r, "1", "/talkback/member/stream?lane=nowhere").await;
    assert_eq!((theirs.0, &theirs), (StatusCode::NOT_FOUND, &nowhere), "a lane they are not in reads exactly as one that does not exist");
    assert_eq!(as_user(&r, "3", "/talkback/member/stream").await, nowhere, "and no lane named gives a person in none nothing");

    let addr = serve_routes(&r).await;
    let mut camera = Viewer::member(addr, 1, "camera").await;
    camera.through("speakers").await;
    r.service.on(3).say("Production only.");
    r.service.on(4).say("Camera only.");
    assert_eq!(camera.through("line").await.pop().unwrap()["text"], json!("Camera only."), "no other lane's text");
    assert!(r.module.panel_prefixes().contains(&"/talkback/member"), "never on the plain-HTTP viewer port");

    r.board.refuse.lock().unwrap().push("talkback.manage");
    assert_eq!(put_members(&r, "audio", &[1]).await, StatusCode::FORBIDDEN);
    assert_eq!(r.send(Method::GET, &format!("{A}/people"), None).await.0, StatusCode::FORBIDDEN);
    r.board.refuse.lock().unwrap().clear();
    assert_eq!(r.send(Method::GET, &format!("{A}/people"), None).await.1["people"][0], json!({"id": 1, "name": "Dana"}));
    assert_eq!(put_members(&r, "nowhere", &[1]).await, StatusCode::NOT_FOUND);
    for bad in [json!({}), json!({"members": ["1"]}), json!({"members": [0]})] {
        assert_eq!(r.send(Method::PUT, &format!("{A}/lanes/audio/members"), Some(bad)).await.0, StatusCode::BAD_REQUEST);
    }
    let state = r.send(Method::GET, A, None).await.1;
    assert_eq!(state["talk_lanes"][1]["members"], json!([1, 2]));
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_who_is_removed_stops_reading_at_once() {
    let r = three_lanes().await;
    for lane in ["production", "camera"] {
        assert_eq!(put_members(&r, lane, &[1, 2]).await, StatusCode::OK);
    }
    let addr = serve_routes(&r).await;
    let open = |user, lane| async move {
        let mut v = Viewer::member(addr, user, lane).await;
        assert_eq!(v.status, 200);
        v.through("state").await;
        v
    };
    let began = std::time::Instant::now();

    // taken off the lane
    let (mut off, mut stays) = (open(1, "production").await, open(2, "production").await);
    assert_eq!(put_members(&r, "production", &[2]).await, StatusCode::OK);
    assert!(off.next().await.is_none(), "the stream ends");
    r.service.on(3).say("Still here.");
    assert_eq!(stays.through("line").await.pop().unwrap()["text"], json!("Still here."), "the others stay");

    // the account is removed or turned off: every sign-in ends
    let mut gone = open(1, "camera").await;
    r.board.off.lock().unwrap().push(1);
    r.host.announce(relay_core::caps::USER_SIGNED_OUT, "1");
    assert!(gone.next().await.is_none());
    assert_eq!(Viewer::member(addr, 1, "camera").await.status, 401);

    // an account that may no longer read, noticed when anything about members changes
    let mut barred = open(2, "camera").await;
    r.board.off.lock().unwrap().push(2);
    assert_eq!(put_members(&r, "audio", &[3]).await, StatusCode::OK);
    assert!(barred.next().await.is_none());
    r.board.off.lock().unwrap().clear();

    // the lane is removed, and a new lane with its id starts with nobody
    let mut dropped = open(2, "camera").await;
    let keep = json!({"lanes": [lane_entry("production", "Production", 3)]});
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(keep)).await.0, StatusCode::OK);
    assert!(dropped.next().await.is_none());
    let again = json!({"lanes": [lane_entry("production", "Production", 3), lane_entry("camera", "Camera", 4)]});
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(again)).await.0, StatusCode::OK);
    assert_eq!(Viewer::member(addr, 2, "camera").await.status, 404);
    assert_eq!(r.all().members()["production"], [2].into(), "saving the lanes keeps their members");

    // switching the module off
    let mut last = open(2, "production").await;
    r.module.stop().await;
    assert!(last.next().await.is_none());
    assert!(began.elapsed() < std::time::Duration::from_secs(4), "all at once, not at the next look or heartbeat");
}

#[tokio::test(flavor = "multi_thread")]
async fn each_lane_has_its_own_guest_pin() {
    let r = three_lanes().await;
    assert_eq!(lane_pin(&r, "production", PIN).await, StatusCode::OK);
    assert_eq!(lane_pin(&r, "camera", "135791").await, StatusCode::OK);
    assert_eq!(lane_pin(&r, "nowhere", PIN).await, StatusCode::NOT_FOUND);
    let addr = serve_stream(Arc::clone(&r.module)).await;
    let lanes = |r_body: String| serde_json::from_str::<Value>(&r_body).unwrap()["lanes"].clone();

    let first = Feed { addr, cookie: pass(&r).await };
    let (_, _, body) = call(&r, Method::GET, "/talkback/api/lanes", BOOTH, &[("cookie", first.cookie)], None).await;
    assert_eq!(lanes(body), json!([{"id": "production", "name": "Production"}]), "only the lane the PIN is for");
    for lane in ["camera", "audio", "nowhere"] {
        let mut v = Viewer::open(first, &format!("&lane={lane}"), None).await;
        assert_eq!(v.status, 404, "{lane}");
        assert_eq!(v.until("}").await.unwrap(), r#"{"detail":"There is no such talkback lane.""#, "{lane} says nothing of itself");
    }

    // a second PIN adds its lane
    let (status, headers, _) = call(&r, Method::POST, "/talkback/api/unlock", BOOTH, &[("cookie", first.cookie)], Some(json!({"pin": "135791"}))).await;
    assert_eq!(status, StatusCode::OK);
    let cookie: &'static str = Box::leak(headers["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_owned().into_boxed_str());
    let both = Feed { addr, cookie };
    let (_, _, body) = call(&r, Method::GET, "/talkback/api/lanes", BOOTH, &[("cookie", cookie)], None).await;
    assert_eq!(lanes(body), json!([{"id": "production", "name": "Production"}, {"id": "camera", "name": "Camera"}]));

    // changing one lane's PIN drops that lane and no other
    let (mut production, mut camera) = (Viewer::open(both, "&lane=production", None).await, Viewer::open(both, "&lane=camera", None).await);
    production.through("state").await;
    camera.through("state").await;
    assert_eq!(lane_pin(&r, "camera", "").await, StatusCode::OK);
    assert!(camera.next().await.is_none());
    r.service.on(3).say("Production goes on.");
    assert_eq!(production.through("line").await.pop().unwrap()["text"], json!("Production goes on."));
    assert_eq!(Viewer::open(both, "&lane=camera", None).await.status, 404);
    let state = r.send(Method::GET, A, None).await.1;
    assert_eq!((state["talk_lanes"][0]["pin_set"].clone(), state["talk_lanes"][1]["pin_set"].clone()), (json!(true), json!(false)));
    r.module.stop().await;
}

#[tokio::test]
async fn the_one_pin_of_before_becomes_every_lane_s_pin() {
    let r = rig();
    let hash = relay_module_talkback::access::hash_pin(PIN).unwrap();
    r.settings(json!({"lanes": [lane_entry("production", "Production", 3), lane_entry("camera", "Camera", 4)], "pin_hash": hash}));
    r.start_module().await;
    let saved = r.store.read("talkback").unwrap();
    assert_eq!(saved.get("pin_hash"), None, "the old key is gone");
    assert_eq!(r.all().lane_pins(), [("camera".to_owned(), hash.clone()), ("production".to_owned(), hash)].into());
    let (_, headers, _) = unlock(&r, BOOTH, PIN).await;
    let cookie = headers["set-cookie"].to_str().unwrap().split(';').next().unwrap();
    let (_, _, body) = call(&r, Method::GET, "/talkback/api/lanes", BOOTH, &[("cookie", cookie)], None).await;
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["lanes"].as_array().unwrap().len(), 2, "whoever had it still reads what they read");

    // a lane added later has no PIN until one is set
    let three = json!({"lanes": THREE.map(|(id, name, bus)| lane_entry(id, name, bus))});
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(three)).await.0, StatusCode::OK);
    assert!(!r.all().lane_pins().contains_key("audio"));
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn renaming_a_saved_person_renames_them_on_every_lane() {
    let r = three_lanes().await;
    let now = secs();
    for (lane, bus) in [("production", 3), ("camera", 4)] {
        r.service.on(bus).turn("speaker_0", 0.9, now - 5.0, now + 5.0);
        r.service.on(bus).say("Standing by.");
        let (status, _) = r.send(Method::PUT, &format!("{A}/lanes/{lane}/speakers/speaker_0"), Some(json!({"name": "Dana"}))).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, roster) = r.send(Method::PUT, &format!("{A}/roster/dana"), Some(json!({"name": "Dana R"}))).await;
    assert_eq!((status, roster["people"].clone()), (StatusCode::OK, json!([{"name": "Dana R", "print": false}])));
    for lane in ["production", "camera"] {
        let lane = r.all().lane(lane).unwrap();
        assert_eq!(lane.speakers(), [json!({"id": "speaker_0", "name": "Dana R"})]);
        assert_eq!(lane.recent(1)[0]["name"], json!("Dana R"), "the lines already said too");
    }
    assert_eq!(r.send(Method::PUT, &format!("{A}/roster/nobody"), Some(json!({"name": "x"}))).await.0, StatusCode::NOT_FOUND);
    assert_eq!(r.send(Method::PUT, &format!("{A}/roster/Dana%20R"), Some(json!({"name": "  "}))).await.0, StatusCode::BAD_REQUEST);
    r.module.stop().await;
}

// ------------------------------------------------------------------ keyword alerts (#839)
async fn put_alerts(r: &Rig, list: Value) -> (StatusCode, Value) {
    r.send(Method::PUT, &format!("{A}/alerts"), Some(json!({"alerts": list}))).await
}

#[tokio::test(flavor = "multi_thread")]
async fn alerts_are_added_edited_turned_off_and_removed_by_a_manager() {
    let r = three_lanes().await;
    assert_eq!(r.send(Method::GET, A, None).await.1["alerts"], json!([]));
    r.board.refuse.lock().unwrap().push("talkback.manage");
    assert_eq!(put_alerts(&r, json!([{"phrases": ["go"]}])).await.0, StatusCode::FORBIDDEN);
    r.board.refuse.lock().unwrap().clear();
    let (status, body) = put_alerts(&r, json!([{"id": "alert-1", "name": "Cue", "enabled": true, "phrases": ["stand by"], "lanes": ["camera"], "cooldown_s": 0}])).await;
    assert_eq!((status, body["alerts"][0]["name"].clone()), (StatusCode::OK, json!("Cue")));
    assert_eq!(r.send(Method::GET, A, None).await.1["alerts"], body["alerts"]);
    for bad in [
        json!([{"phrases": []}]),
        json!([{"phrases": ["?!"]}]),
        json!([{"phrases": ["x".repeat(61)]}]),
        json!([{"phrases": (0..11).map(|i| format!("w{i}")).collect::<Vec<_>>()}]),
        json!([{"phrases": ["x"], "cooldown_s": 3601}]),
        json!([{"phrases": ["x"], "lanes": ["nowhere"]}]),
        json!(vec![json!({"phrases": ["x"]}); 21]),
    ] {
        assert_eq!(put_alerts(&r, bad.clone()).await.0, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(r.send(Method::PUT, &format!("{A}/alerts"), Some(json!({}))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(r.send(Method::GET, A, None).await.1["alerts"], body["alerts"], "a refused save changes nothing");

    // taking its only lane out turns it off
    let keep = json!({"lanes": [lane_entry("production", "Production", 3)]});
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(keep)).await.0, StatusCode::OK);
    let left = r.send(Method::GET, A, None).await.1["alerts"][0].clone();
    assert_eq!((left["enabled"].clone(), left["lanes"].clone()), (json!(false), json!([])));

    assert_eq!(put_alerts(&r, json!([])).await.0, StatusCode::OK);
    assert!(r.store.read("talkback").unwrap().get("alerts").is_none(), "removed");
    assert!(r.board.notes.lock().unwrap().iter().any(|(a, t)| a == "talkback.alerts" && t == "0 alerts"));
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phrase_fires_once_as_it_is_said_on_the_lanes_it_listens_to() {
    let r = three_lanes().await;
    let heard = Arc::new(Mutex::new(Vec::<Value>::new()));
    let sink = Arc::clone(&heard);
    let lines = r.host.using::<TalkbackLines>(TALKBACK_LINES).unwrap();
    let _leave = (lines.subscribe)(Box::new(move |e| sink.lock().unwrap().push(e.clone())));
    let told = |kind: &str| heard.lock().unwrap().iter().filter(|e| e["type"] == json!(kind)).cloned().collect::<Vec<_>>();
    assert_eq!(put_alerts(&r, json!([{"name": "Cue", "phrases": ["Stand by"], "lanes": ["production", "camera"], "cooldown_s": 60}])).await.0, StatusCode::OK);

    let now = secs();
    let production = r.service.on(3);
    production.turn("speaker_0", 0.9, now - 5.0, now + 5.0);
    (production.request_on_delta)("OK, stánd");
    assert!(r.all().hits().is_empty());
    (production.request_on_delta)(" by, ");
    let hit = r.all().hits().remove(0);
    assert_eq!(
        (hit["alert"].clone(), hit["lane_id"].clone(), hit["matched"].clone(), hit["line"].clone(), hit["partial"].clone(), hit["speaker"].clone()),
        (json!("Cue"), json!("production"), json!("stánd by"), json!("OK, stánd by, "), json!(true), json!("speaker_0"))
    );
    assert_eq!(told("delta").last().unwrap()["marks"], json!([[4, 12]]));
    assert_eq!(r.all().lane("production").unwrap().status()["partial_marks"], json!([[4, 12]]));
    (production.request_on_final)("OK, stand by, camera two.");
    assert_eq!((r.all().hits().len(), told("alert").len()), (1, 1), "the finished line does not fire it again");
    assert_eq!(r.all().hits()[0]["line"], json!("OK, stand by, camera two."), "the hit has the whole line");
    assert_eq!(r.all().hits()[0]["partial"], json!(true));
    assert_eq!(r.all().lane("production").unwrap().recent(1)[0]["marks"], json!([[4, 12]]));
    production.say("Stand by again.");
    assert_eq!(r.all().hits().len(), 1, "within the cooldown");

    r.service.on(5).say("Stand by.");
    assert_eq!(r.all().hits().len(), 1, "audio is not a lane it listens to");
    assert!(r.all().lane("audio").unwrap().recent(1)[0].get("marks").is_none());
    r.service.on(4).say("stand by");
    let hits = r.all().hits();
    assert_eq!((hits.len(), hits[0]["lane_id"].clone(), hits[0]["partial"].clone()), (2, json!("camera"), json!(false)), "newest first; the cooldown is each lane's own, and a line that finished at once fires from the line");

    // the speaker's name reaches the hit, and forgetting them takes it back
    r.send(Method::PUT, &format!("{A}/lanes/production/speakers/speaker_0"), Some(json!({"name": "Dana"}))).await;
    assert_eq!(r.all().hits()[1]["name"], json!("Dana"));
    r.send(Method::DELETE, &format!("{A}/roster/Dana"), None).await;
    assert_eq!(r.all().hits()[1]["name"], Value::Null);
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_words_said_fire_within_a_second_without_waiting_for_the_line_to_end() {
    let r = three_lanes().await;
    assert_eq!(put_alerts(&r, json!([{"phrases": ["emergency"], "cooldown_s": 0}])).await.0, StatusCode::OK);
    let s = r.service.on(3);
    let began = std::time::Instant::now();
    (s.request_on_delta)("emergency");
    assert!(wait_for(|| r.all().hits().len() == 1).await);
    assert!(began.elapsed() < std::time::Duration::from_secs(1), "{:?}", began.elapsed());
    (s.request_on_final)("Emergency.");
    assert_eq!(r.all().hits().len(), 1);

    // the engine corrects the words: the hit stays as it was heard
    (s.request_on_delta)("emergency ");
    (s.request_on_final)("Emergent.");
    let hit = r.all().hits().remove(0);
    assert_eq!((r.all().hits().len(), hit["line"].clone(), hit["partial"].clone()), (2, json!("emergency "), json!(true)));

    // a word that only starts like the phrase fires nothing
    assert_eq!(put_alerts(&r, json!([{"phrases": ["go"], "cooldown_s": 0}])).await.0, StatusCode::OK);
    (s.request_on_delta)("go");
    (s.request_on_delta)("ing");
    tokio::time::sleep(relay_module_talkback::alerts::SETTLE * 2).await; // allow-sleep: shows that the unfinished word never fires
    assert_eq!(r.all().hits().len(), 2);
    r.module.stop().await;
}

// ------------------------------------------------------------------ keyword alerts used elsewhere (#840)
#[derive(Default)]
struct Buttons {
    /// Every press and message, as `(what, id, sender)`.
    done: Mutex<Vec<(&'static str, String, String)>>,
    on: AtomicBool,
}

impl relay_core::caps::AlertButtons for Buttons {
    fn buttons(&self) -> Vec<(String, String)> {
        vec![("b1".to_owned(), "Stage".to_owned())]
    }
    fn exists(&self, id: &str) -> bool {
        id == "b1"
    }
    fn is_on(&self, _id: &str) -> bool {
        self.on.load(Ordering::SeqCst)
    }
    fn press(&self, id: &str, sender: &str) -> bool {
        self.done.lock().unwrap().push(("press", id.to_owned(), sender.to_owned()));
        id == "b1"
    }
    fn messages(&self) -> Vec<(String, String)> {
        vec![("m1".to_owned(), "Wrap up".to_owned())]
    }
    fn show_message(&self, id: &str, sender: &str) -> bool {
        self.done.lock().unwrap().push(("message", id.to_owned(), sender.to_owned()));
        id == "m1"
    }
}

/// Everything told to the rest of Relay: the Host event and the `talkback.hits` subscribers, using only relay-core.
type Told = Arc<Mutex<Vec<Value>>>;

fn listeners(host: &Host) -> (Told, Told) {
    let (events, subscribed) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let (to_events, to_subscribed) = (Arc::clone(&events), Arc::clone(&subscribed));
    let reading = host.clone();
    host.listen(
        "other",
        relay_core::caps::TALKBACK_HIT,
        Arc::new(move |hit: &str| {
            // A listener may read back from inside the announce.
            let hits = reading.using::<relay_core::caps::TalkbackHits>(relay_core::caps::TALKBACK_HITS).unwrap();
            assert!(!(hits.recent)(1).is_empty());
            to_events.lock().unwrap().push(serde_json::from_str(hit).unwrap());
        }),
    );
    let hits = host.using::<relay_core::caps::TalkbackHits>(relay_core::caps::TALKBACK_HITS).unwrap();
    let _stays = (hits.subscribe)(Box::new(move |hit| to_subscribed.lock().unwrap().push(hit.clone())));
    (events, subscribed)
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_shared_alert_is_told_to_the_rest_of_relay() {
    let r = three_lanes().await;
    let (events, subscribed) = listeners(&r.host);
    let list = json!([{"name": "Private", "phrases": ["secret"], "cooldown_s": 0}, {"id": "cue", "name": "Cue", "phrases": ["stand by"], "cooldown_s": 0, "share": true}]);
    assert_eq!(put_alerts(&r, list).await.0, StatusCode::OK);

    r.service.on(3).say("The secret is out.");
    assert_eq!((r.all().hits().len(), events.lock().unwrap().len(), subscribed.lock().unwrap().len()), (1, 0, 0));
    r.service.on(3).say(&format!("{} Stand by.", "word ".repeat(200)));
    let told = events.lock().unwrap().clone();
    assert_eq!(told, *subscribed.lock().unwrap());
    assert_eq!(told.len(), 1);
    let keys: Vec<&str> = told[0].as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["alert_id", "alert", "lane_id", "lane", "matched", "line", "speaker", "at"]);
    assert_eq!((told[0]["alert"].clone(), told[0]["lane"].clone(), told[0]["matched"].clone()), (json!("Cue"), json!("Production"), json!("Stand by")));
    let line = told[0]["line"].as_str().unwrap();
    assert!(line.chars().count() == 500 && line.contains("Stand by"), "{line}");
    let hits = r.host.using::<relay_core::caps::TalkbackHits>(relay_core::caps::TALKBACK_HITS).unwrap();
    assert_eq!((hits.recent)(10), told);

    // no longer shared: its hits are taken back
    assert_eq!(put_alerts(&r, json!([{"id": "cue", "name": "Cue", "phrases": ["stand by"], "cooldown_s": 0}])).await.0, StatusCode::OK);
    assert!((hits.recent)(10).is_empty());
    r.service.on(3).say("Stand by.");
    assert_eq!(events.lock().unwrap().len(), 1);

    r.module.stop().await;
    assert!(r.host.using::<relay_core::caps::TalkbackHits>(relay_core::caps::TALKBACK_HITS).is_none(), "they go with the module");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chatty_phrase_is_told_only_so_often() {
    let r = three_lanes().await;
    let (events, _) = listeners(&r.host);
    assert_eq!(put_alerts(&r, json!([{"phrases": ["go"], "cooldown_s": 0, "share": true}])).await.0, StatusCode::OK);
    for _ in 0..30 {
        r.service.on(3).say("go now");
    }
    assert_eq!(r.all().hits().len(), 30, "talkback keeps them all");
    assert_eq!(events.lock().unwrap().len(), relay_module_talkback::outward::BURST);
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn words_relay_says_itself_do_not_set_an_alert_off() {
    let r = three_lanes().await;
    let (events, _) = listeners(&r.host);
    let buttons = Arc::new(Buttons::default());
    r.host.provide("core", relay_core::caps::ALERT_BUTTONS, Arc::new(relay_core::caps::AlertButtonsCap(Arc::clone(&buttons) as _)));
    let list = json!([{"phrases": ["stand by"], "cooldown_s": 0, "share": true, "action": {"kind": "flash", "target": "b1"}}]);
    assert_eq!(put_alerts(&r, list).await.0, StatusCode::OK);
    let hits = r.host.using::<relay_core::caps::TalkbackHits>(relay_core::caps::TALKBACK_HITS).unwrap();
    (hits.own_words)("Camera two, stand by please.");
    r.service.on(3).say("Camera two, stand by please.");
    assert!(r.all().hits().is_empty() && events.lock().unwrap().is_empty() && buttons.done.lock().unwrap().is_empty());
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_alerts_action_runs_once_in_a_while_and_is_written_down() {
    let r = three_lanes().await;
    let buttons = Arc::new(Buttons::default());
    r.host.provide("core", relay_core::caps::ALERT_BUTTONS, Arc::new(relay_core::caps::AlertButtonsCap(Arc::clone(&buttons) as _)));
    let scenes = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
    let sink = Arc::clone(&scenes);
    r.host.provide(
        "other",
        "tag.action.scene",
        Arc::new(relay_core::caps::TagAction(Box::new(move |value| {
            sink.lock().unwrap().push(value);
            Box::pin(async { Ok("Switched the scene.".to_owned()) })
        }))),
    );
    r.host.provide("core", "tag.action.alert", Arc::new(relay_core::caps::TagAction(Box::new(|_| Box::pin(async { Ok(String::new()) })))));
    let choices = r.send(Method::GET, A, None).await.1["choices"].clone();
    assert_eq!(choices, json!({"buttons": [{"id": "b1", "name": "Stage"}], "messages": [{"id": "m1", "name": "Wrap up"}], "actions": ["scene"]}));

    let list = json!([
        {"id": "a", "name": "Flash", "phrases": ["stand by"], "cooldown_s": 0, "action": {"kind": "flash", "target": "b1"}},
        {"id": "b", "name": "Message", "phrases": ["wrap up"], "cooldown_s": 0, "action": {"kind": "message", "target": "m1"}},
        {"id": "c", "name": "Scene", "phrases": ["roll it"], "cooldown_s": 0, "action": {"kind": "run", "target": "scene", "value": "Message"}},
    ]);
    assert_eq!(put_alerts(&r, list.clone()).await.0, StatusCode::OK);
    for bad in [json!({"kind": "flash"}), json!({"kind": "shell", "target": "x"}), json!({"kind": "run", "target": "alert"})] {
        assert_eq!(put_alerts(&r, json!([{"phrases": ["x"], "action": bad}])).await.0, StatusCode::BAD_REQUEST, "{bad}");
    }
    // someone who may manage talkback but not send alerts
    let (status, _, _) = call(&r, Method::PUT, &format!("{A}/alerts"), [127, 0, 0, 1], &[("x-user", "1"), ("content-type", "application/json")], Some(json!({"alerts": list}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    for _ in 0..3 {
        r.service.on(3).say("Stand by. Wrap up. Roll it.");
    }
    let records = || r.board.records.lock().unwrap().iter().filter(|(a, _, _)| a == "talkback.alert_action").cloned().collect::<Vec<_>>();
    assert!(wait_for(|| records().len() == 3).await, "{:?}", records());
    let mut done = buttons.done.lock().unwrap().clone();
    done.sort();
    assert_eq!(done, [("message", "m1".to_owned(), "Talkback".to_owned()), ("press", "b1".to_owned(), "Talkback".to_owned())], "once each, however often it was said");
    assert_eq!(*scenes.lock().unwrap(), [Some("Message".to_owned())]);
    let mut written = records();
    written.sort_by(|a, b| a.2.cmp(&b.2));
    assert_eq!(written[0], ("talkback.alert_action".to_owned(), "Keyword alert Flash on Production: Raised an alert.".to_owned(), "a".to_owned()));
    assert!(written.iter().all(|(_, s, _)| !s.contains("Stand by")), "the words said are not written down");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_short_line_is_labelled_though_its_words_came_back_after_it_was_said() {
    // #876: a backend times a turn by when it was spoken, and the words of a short line all come back after that.
    let (r, _) = feed_rig().await;
    let s = r.service.last();
    s.say("Ready.");
    // Spoken after the first line was done (past the shortest span a line covers), and ended before any of its words arrived.
    let spoke = secs() + 0.02;
    tokio::time::sleep(std::time::Duration::from_millis(80)).await; // allow-sleep: the words must come back after the speech ended
    s.say("Go.");
    s.turn("speaker_0", 0.9, spoke, spoke + 0.02);
    let kept = r.engine().recent(50);
    assert_eq!((kept[0]["speaker"].clone(), kept[1]["speaker"].clone()), (Value::Null, json!("speaker_0")), "it is the line after the speech, not the one before: {kept:?}");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backend_that_hears_two_speakers_as_one_merges_them() {
    let (r, addr) = feed_rig().await;
    let s = r.service.last();
    let now = secs();
    s.turn("speaker_0", 0.9, now - 5.0, now + 5.0);
    s.say("From the first voice.");
    s.turn("speaker_1", 0.9, now + 6.0, now + 7.0);
    let mut v = Viewer::open(addr, "", None).await;
    v.through("speakers").await;
    let merge = s.request_on_merge.as_ref().expect("the lane asked for merges");
    merge("speaker_0", "speaker_1");
    let told = v.through("speakers").await.pop().unwrap();
    assert_eq!(told["merged"], json!({"from": "speaker_0", "into": "speaker_1"}));
    assert_eq!(r.engine().recent(50)[0]["speaker"], json!("speaker_1"));
    merge("speaker_0", "speaker_1"); // already one: nothing changes
    merge("speaker_9", "speaker_1"); // never heard: nothing changes
    assert_eq!(r.engine().recent(50)[0]["speaker"], json!("speaker_1"));
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_or_restarting_a_lane_takes_down_the_half_said_words() {
    let r = rig();
    r.start_module().await;
    r.settings(json!({"lane": 3, "backend": "tbfake"}));
    let heard = Arc::new(Mutex::new(Vec::<Value>::new()));
    let sink = Arc::clone(&heard);
    let lines = r.host.using::<TalkbackLines>(TALKBACK_LINES).unwrap();
    let _leave = (lines.subscribe)(Box::new(move |e| sink.lock().unwrap().push(e.clone())));
    let last = || heard.lock().unwrap().last().map(|e| json!([e["type"], e["text"], e["lane_id"]])).unwrap();
    let gone = json!(["delta", "", "talkback"]);
    r.engine().start().await.unwrap();

    (r.service.last().request_on_delta)("half a ");
    r.engine().restart().await.unwrap();
    assert_eq!((last(), r.engine().status()["partial"].clone()), (gone.clone(), json!("")), "restart");

    (r.service.last().request_on_delta)("half a ");
    r.engine().start().await.unwrap();
    assert_eq!((last(), r.engine().status()["partial"].clone()), (gone.clone(), json!("")), "start over a running lane");

    (r.service.last().request_on_delta)("half a ");
    r.engine().stop().await;
    assert_eq!((last(), r.engine().status()["partial"].clone()), (gone, json!("")), "stop");
    let told = heard.lock().unwrap().len();
    r.engine().stop().await;
    assert_eq!(heard.lock().unwrap().len(), told, "with nothing half said there is nothing to take down");
    r.module.stop().await;
}

#[tokio::test]
async fn two_member_changes_made_at_once_both_stick() {
    let r = rig();
    r.start_module().await;
    let one = |user: i64| format!("{A}/lanes/talkback/members/{user}");
    let (a, b) = (one(1), one(2));
    let (first, second) = tokio::join!(r.send(Method::PUT, &a, Some(json!({"on": true}))), r.send(Method::PUT, &b, Some(json!({"on": true}))));
    assert_eq!((first.0, second.0), (StatusCode::OK, StatusCode::OK));
    let members = || r.all().members().remove("talkback").unwrap_or_default().into_iter().collect::<Vec<_>>();
    assert_eq!(members(), [1, 2], "neither undid the other");
    assert_eq!(r.send(Method::PUT, &a, Some(json!({"on": false}))).await, (StatusCode::OK, json!({"members": [2]})));
    assert_eq!(members(), [2]);
    assert_eq!(r.send(Method::PUT, &a, Some(json!({}))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(r.send(Method::PUT, &one(0), Some(json!({"on": true}))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(r.send(Method::PUT, &format!("{A}/lanes/nowhere/members/1"), Some(json!({"on": true}))).await.0, StatusCode::NOT_FOUND);
    let full: Vec<i64> = (1..=i64::try_from(relay_module_talkback::settings::MAX_MEMBERS).unwrap()).collect();
    assert_eq!(r.send(Method::PUT, &format!("{A}/lanes/talkback/members"), Some(json!({"members": full}))).await.0, StatusCode::OK);
    assert_eq!(r.send(Method::PUT, &one(9999), Some(json!({"on": true}))).await.0, StatusCode::BAD_REQUEST, "a full lane takes no more");
    assert_eq!(r.send(Method::PUT, &one(1), Some(json!({"on": true}))).await.0, StatusCode::OK, "someone already on it is not one more");
    r.module.stop().await;
}

// ---------------------------------------------------------------- lane state (#881) and cues (#883)

#[tokio::test(flavor = "multi_thread")]
async fn a_reader_is_told_when_the_lane_stops_fails_and_listens_again() {
    let (r, addr) = feed_rig().await;
    let mut v = Viewer::open(addr, "", None).await;
    let listening = |events: Vec<Value>| events.last().unwrap()["listening"].clone();
    assert_eq!(listening(v.through("state").await), json!(true), "said when the feed opens");
    r.engine().stop().await;
    assert_eq!(listening(v.through("state").await), json!(false));
    r.engine().start().await.unwrap();
    assert_eq!(listening(v.through("state").await), json!(true));
    r.service.last().failed.store(true, Ordering::SeqCst);
    let told = v.through("state").await.pop().unwrap();
    assert_eq!(told, json!({"type": "state", "listening": false, "lane_id": "talkback"}), "a failed session too, with nothing about why");
    // A reader who comes while it is down is told at once.
    let mut late = Viewer::open(addr, "", None).await;
    assert_eq!(listening(late.through("state").await), json!(false));
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn shared_alerts_are_offered_as_cues_and_on_a_board_without_the_words() {
    use relay_core::caps::{BoardWidgets, Cues, BOARD_WIDGETS, CUE_HEARD};
    let r = three_lanes().await;
    let heard: Told = Arc::default();
    let to = Arc::clone(&heard);
    r.host.listen("other", CUE_HEARD, Arc::new(move |cue: &str| to.lock().unwrap().push(serde_json::from_str(cue).unwrap())));
    let list = json!([{"id": "private", "name": "Private", "phrases": ["secret"], "cooldown_s": 0}, {"id": "cue", "name": "Cue", "phrases": ["stand by"], "cooldown_s": 0, "share": true}]);
    assert_eq!(put_alerts(&r, list).await.0, StatusCode::OK);
    assert_eq!(Cues::all(&r.host), [json!({"id": "talkback:cue", "name": "Talkback keyword: Cue"})]);

    let board = r.host.using::<BoardWidgets>(&format!("{BOARD_WIDGETS}talkback")).unwrap();
    assert_eq!((board.definitions)()[0]["fields"][0]["options"], json!([["cue", "Cue"]]));
    let items = [json!({"id": "a", "type": "talkback.heard", "props": {"alert": "cue"}}), json!({"id": "b", "type": "talkback.heard", "props": {"alert": "private"}})];
    assert_eq!((board.data)(&items), json!({"a": {"lines": ["Cue", "Not heard yet"]}, "b": {"lines": ["Pick a shared keyword alert"]}}));

    r.service.on(3).say("The secret: stand by.");
    let heard = heard.lock().unwrap().clone();
    assert_eq!(heard.len(), 1);
    assert_eq!((heard[0]["id"].clone(), heard[0]["name"].clone(), heard[0]["where"].clone()), (json!("talkback:cue"), json!("Cue"), json!("Production")));
    assert!(!heard[0].to_string().contains("secret"), "no words that were said");
    assert_eq!((board.data)(&items)["a"], json!({"lines": ["Cue", "Production · just now"]}));

    r.module.stop().await;
    assert!(Cues::all(&r.host).is_empty(), "they go with the module");
}

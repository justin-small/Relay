#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! ProdMesh RTA (`tests/test_sound_modules.py` ported): the tolerant message parser, the settings, a real WebSocket analyser publishing into core's
//! metering and reconnecting, and the admin routes with the module on and off. Nothing is replaced: the analyser is a real WebSocket server on loopback.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use relay_core::caps::{MeterSources, MeteringCap, METERING};
use relay_core::future::BoxFuture;
use relay_core::testkit::Store;
use relay_core::{Authorizer, HealthState, Host, Module, SettingsStore, Shutdown};
use relay_module_prodmesh_rta::client::Timing;
use relay_module_prodmesh_rta::message::parse_message;
use relay_module_prodmesh_rta::settings::clean_settings;
use relay_module_prodmesh_rta::ProdMeshRta;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt;

const A: &str = "/api/admin/prodmesh-rta";

fn bands() -> Vec<f64> {
    (0..31).map(|i| 60.0 + f64::from(i)).collect()
}

// ------------------------------------------------------------------ the parser and the settings
#[test]
fn reads_the_analysers_messages() {
    let got = parse_message(&json!({"spl": 82.5, "lufs": -14.2, "signal": "Present", "rta": bands()}).to_string()).unwrap();
    assert_eq!(got.reading["a_slow"], json!(82.5), "level");
    assert_eq!(got.reading["a_fast"], json!(82.5));
    assert_eq!(got.reading["bands"].as_array().unwrap().len(), 31, "31 bands");
    assert_eq!(got.lufs, Some(-14.2), "loudness");
    assert_eq!(got.signal, "Present", "signal");
    assert_eq!(parse_message(&json!({"data": {"analyser": &bands()[..30]}}).to_string()), None, "30 bands is not an analyser");
    assert_eq!(parse_message(r#"{"a": {"b": {"dBA": 70}}}"#).unwrap().reading["a_slow"], json!(70.0), "nested fields are found");
    assert_eq!(parse_message(r#"{"a": {"b": {"c": {"dBA": 70}}}}"#).map(|m| m.reading["a_slow"].clone()), Some(json!(70.0)), "three levels down is still found");
    assert_eq!(parse_message(r#"{"a": {"b": {"c": {"d": {"dBA": 70}}}}}"#), None, "but not past that");
    assert_eq!(parse_message("hello"), None, "not JSON");
    assert_eq!(parse_message("[1,2]"), None, "a list is not a message");
    assert_eq!(parse_message(r#"{"signal": "<b>ok</b>"}"#).unwrap().signal, "bokb", "the signal text is cleaned");
    assert_eq!(parse_message(&json!({"signal": "x".repeat(50)}).to_string()).unwrap().signal.len(), 20, "and cut");
    assert_eq!(parse_message(r#"{"SPL": 70, "Loudness": -20}"#).map(|m| (m.reading["a_slow"].clone(), m.lufs)), Some((json!(70.0), Some(-20.0))), "names match in any case");
    assert_eq!(parse_message(r#"{"spl": "loud", "lufs": true}"#), None, "a level must be a number");
    assert_eq!(parse_message(r#"{"spl": null, "dba": 70}"#), None, "a null under the first name ends the search, as it does in Python");
}

#[test]
fn reads_a_real_prodmesh_message() {
    let real = |weighting: &str| json!({"alarm": {"state": 0}, "bands_db": bands(), "fast_db": 46.5, "leq_db": 53.3, "slow_db": 47.1, "signal": {"state": "ok", "silent_for_s": 0}, "weighting": weighting}).to_string();
    let got = parse_message(&real("A")).unwrap();
    assert_eq!((got.reading["a_slow"].clone(), got.reading["a_fast"].clone(), got.reading["leq_a"].clone()), (json!(47.1), json!(46.5), json!(53.3)));
    assert_eq!(got.reading["bands"].as_array().unwrap().len(), 31);
    assert_eq!(got.signal, "ok");
    assert!(!parse_message(&real("C")).unwrap().reading.contains_key("a_slow"), "a C-weighted level is not shown as dBA");
}

/// What ProdMesh Remote RTA 0.8.0 sent on 2026-12-27, one message a line: acoustic mode, acoustic mode on a silent input, program mode, and program mode on
/// a silent input.
const REAL: &str = include_str!("fixtures/prodmesh-0.8.0.jsonl");

#[test]
fn reads_both_of_prodmeshs_modes() {
    let read: Vec<_> = REAL.lines().map(|l| parse_message(l).unwrap()).collect();
    assert_eq!(read.len(), 4);
    let keys = |i: usize| read[i].reading.keys().map(String::as_str).collect::<Vec<_>>();
    for room in [0, 1] {
        assert_eq!(keys(room), ["a_slow", "a_fast", "leq_a", "bands"], "a room in dB SPL, silent or not");
        assert_eq!(read[room].lufs, None);
    }
    assert!(read[0].reading["a_slow"].as_f64().unwrap() > 40.0);
    assert_eq!((read[1].reading["a_slow"].clone(), read[1].signal.as_str()), (json!(-100.0), "black"), "silence is a reading");
    for program in [2, 3] {
        assert!(keys(program).is_empty(), "levels against full scale are not a room's dBA");
    }
    assert_eq!((read[2].lufs.map(f64::round), read[2].signal.as_str()), (Some(-19.0), "ok"), "its short-term loudness");
    assert_eq!((read[3].lufs, read[3].signal.as_str()), (None, "black"), "silence has no loudness");
}

#[test]
fn a_silence_event_is_understood_and_adds_no_reading() {
    for event in [
        r#"{"event":"silence_start","last_audio_ms":1798384534007,"reason":"digital_black","threshold_db":-60,"time_ms":1798384534861,"type":"event"}"#,
        r#"{"event":"silence_end","silent_for_s":0,"time_ms":1798384543011,"type":"event"}"#,
    ] {
        let got = parse_message(event).expect("not one Relay cannot read");
        assert!(got.reading.is_empty() && got.lufs.is_none() && got.signal.is_empty());
    }
}

#[test]
fn cleans_settings() {
    assert_eq!(clean_settings(&json!({"url": "http://x"}))["url"], json!(""));
    assert_eq!(clean_settings(&json!({"url": "ws://10.0.0.5:8080/rta"}))["url"], json!("ws://10.0.0.5:8080/rta"), "a ws address is kept");
    assert_eq!(clean_settings(&json!({"url": " wss://host/x "}))["url"], json!("wss://host/x"));
    assert_eq!(clean_settings(&json!({"url": "WS://host"}))["url"], json!("WS://host"), "the scheme is not case sensitive");
    assert_eq!(clean_settings(&json!({"url": "ws://u:p@h/x"}))["url"], json!(""), "credentials in the address are refused");
    assert_eq!(clean_settings(&json!({"url": "ws:///x"}))["url"], json!(""), "a host is needed");
    assert_eq!(clean_settings(&json!({"url": "ws://[::1]:8080/x"}))["url"], json!("ws://[::1]:8080/x"));
    assert_eq!(clean_settings(&json!({"url": format!("ws://h/{}", "a".repeat(300))}))["url"], json!(""), "at most 300 characters");
    assert_eq!(clean_settings(&json!({"url": 5})), json!({"url": "", "warn_db": 85.0, "limit_db": 95.0}));
    let s = clean_settings(&json!({"url": "ws://h", "warn_db": 100, "limit_db": 90}));
    assert_eq!((s["warn_db"].clone(), s["limit_db"].clone()), (json!(100.0), json!(100.0)), "the limit never sits below the warning");
    assert_eq!(clean_settings(&json!(null)), json!({"url": "", "warn_db": 85.0, "limit_db": 95.0}));
}

// ------------------------------------------------------------------ what the module is given
#[derive(Default)]
struct Board {
    notes: Mutex<Vec<(String, String)>>,
    refuse_manage: AtomicBool,
}

impl Authorizer for Board {
    fn require<'a>(&'a self, _r: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            if permission == "prodmesh_rta.manage" && self.refuse_manage.load(Ordering::SeqCst) {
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
    fn record<'a>(&'a self, _a: &'a str, _s: &'a str, _t: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

/// Core's metering, as far as a source goes: only a registered source keeps a reading.
#[derive(Default)]
struct Meters {
    sources: Mutex<HashMap<String, (String, Option<Value>)>>,
}

impl MeterSources for Meters {
    fn register(&self, id: &str, label: &str) {
        self.sources.lock().unwrap().entry(id.to_owned()).or_insert_with(|| (label.to_owned(), None));
    }
    fn unregister(&self, id: &str) {
        self.sources.lock().unwrap().remove(id);
    }
    fn publish(&self, id: &str, reading: &Value) {
        if let Some(s) = self.sources.lock().unwrap().get_mut(id) {
            s.1 = Some(reading.clone());
        }
    }
}

impl Meters {
    fn reading(&self, id: &str) -> Option<Value> {
        self.sources.lock().unwrap().get(id).and_then(|s| s.1.clone())
    }
    fn label(&self, id: &str) -> Option<String> {
        self.sources.lock().unwrap().get(id).map(|s| s.0.clone())
    }
}

struct Rig {
    module: Arc<ProdMeshRta>,
    host: Host,
    store: Arc<Store>,
    meters: Arc<Meters>,
    board: Arc<Board>,
}

fn fast() -> Timing {
    Timing { backoff: vec![Duration::from_millis(60)], quiet: Duration::from_secs(4), open: Duration::from_secs(2), poll: Duration::from_millis(20), fresh: Duration::from_secs(5) }
}

fn rig(timing: Timing) -> Rig {
    let store = Arc::new(Store::default());
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    let meters = Arc::new(Meters::default());
    host.provide("core", METERING, Arc::new(MeteringCap(std::sync::Arc::clone(&meters) as _)));
    let module = Arc::new(ProdMeshRta::new().with_timing(timing));
    module.attach(&host);
    Rig { module, host, store, meters, board }
}

impl Rig {
    fn address(&self, port: u16) {
        self.store.replace("prodmesh_rta", &json!({"url": format!("ws://127.0.0.1:{port}/rta"), "warn_db": 80, "limit_db": 90})).unwrap();
    }
    async fn start(&self) {
        self.module.start(self.host.clone(), json!({})).await.expect("start");
    }
    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let req = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("host", "relay.local:8443").body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        let res = self.module.routes().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
    fn state(&self) -> Value {
        self.module.service().unwrap().snapshot()
    }
}

async fn until(secs: f64, mut cond: impl FnMut() -> bool) -> bool {
    let end = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
    while tokio::time::Instant::now() < end {
        if cond() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    cond()
}

// ------------------------------------------------------------------ a fake analyser
/// Sends a measurement and a message nobody can read to each connection (nothing when it is `quiet`), then what it is told to say, until it is closed.
#[derive(Default)]
struct Analyser {
    /// To each open connection: a message to send, or `None` to hang up.
    open: Mutex<Vec<mpsc::UnboundedSender<Option<String>>>>,
    connections: Mutex<u32>,
    quiet: AtomicBool,
}

async fn serve(fake: Arc<Analyser>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let fake = Arc::clone(&fake);
            tokio::spawn(async move {
                let Ok(ws) = tokio_tungstenite::accept_async(tcp).await else { return };
                let (mut sink, mut stream) = ws.split();
                let (tx, mut rx) = mpsc::unbounded_channel::<Option<String>>();
                fake.open.lock().unwrap().push(tx);
                *fake.connections.lock().unwrap() += 1;
                if !fake.quiet.load(Ordering::SeqCst) {
                    // The shape ProdMesh Remote RTA sends.
                    sink.send(Message::text(json!({"slow_db": 77.0, "fast_db": 77.0, "weighting": "A", "bands_db": bands(), "signal": {"state": "ok"}}).to_string())).await.ok();
                    sink.send(Message::text("not json")).await.ok();
                    sink.send(Message::binary(vec![1, 2, 3])).await.ok();
                }
                loop {
                    tokio::select! {
                        told = rx.recv() => {
                            let Some(text) = told.flatten() else { sink.close().await.ok(); return };
                            sink.send(Message::text(text)).await.ok();
                        }
                        got = stream.next() => if got.is_none() { return },
                    }
                }
            });
        }
    });
    port
}

impl Analyser {
    fn hang_up(&self) {
        for s in self.open.lock().unwrap().drain(..) {
            s.send(None).ok();
        }
    }
    fn say(&self, message: &Value) {
        for s in self.open.lock().unwrap().iter() {
            s.send(Some(message.to_string())).ok();
        }
    }
    fn connections(&self) -> u32 {
        *self.connections.lock().unwrap()
    }
}

// ------------------------------------------------------------------ tests
#[tokio::test(flavor = "multi_thread")]
async fn what_an_analyser_said_goes_with_its_connection() {
    let fake = Arc::new(Analyser::default());
    let port = serve(Arc::clone(&fake)).await;
    // No second connection in the life of this test, so what is shown after the drop is what the drop left.
    let r = rig(Timing { backoff: vec![Duration::from_secs(60)], ..fast() });
    r.address(port);
    r.start().await;
    assert!(until(4.0, || r.state()["signal"] == json!("ok") && r.state()["unknown"] == json!(1)).await, "connects and reads");

    fake.hang_up();
    assert!(until(4.0, || r.state()["connected"] == json!(false) && r.state()["messages"] == json!(0)).await, "the drop is noticed");
    let s = r.state();
    assert_eq!((s["signal"].clone(), s["unknown"].clone(), s["lufs"].clone()), (json!(""), json!(0), json!(null)), "no signal from an analyser that has gone");
    assert_eq!(s["samples"], json!(["not json"]), "kept, to say what it sent that was not understood");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_real_websocket_reaches_the_meters_and_reconnects() {
    let fake = Arc::new(Analyser::default());
    let port = serve(Arc::clone(&fake)).await;
    let r = rig(fast());
    assert_eq!(r.meters.label("prodmesh_rta"), None, "nothing is offered while it is off");
    r.address(port);
    r.start().await;
    assert_eq!(r.meters.label("prodmesh_rta").as_deref(), Some("ProdMesh RTA"), "it offers its source when it is switched on");

    assert!(until(4.0, || r.state()["connected"] == json!(true) && r.state()["messages"].as_u64().unwrap_or(0) >= 2).await, "connects and reads");
    let s = r.state();
    assert_eq!((s["signal"].clone(), s["unknown"].clone(), s["samples"].clone()), (json!("ok"), json!(1), json!(["not json"])), "the odd message is counted and kept");
    let reading = r.meters.reading("prodmesh_rta").unwrap();
    assert_eq!(reading["a_slow"], json!(77.0), "level");
    assert_eq!((reading["warn_db"].clone(), reading["limit_db"].clone()), (json!(80.0), json!(90.0)), "its own thresholds");
    assert_eq!(reading["bands"].as_array().unwrap().len(), 31);
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Ok, "Connected, signal ok"));
    assert_eq!(r.module.test().await, json!({"ok": true, "detail": "Readings are arriving."}));

    fake.hang_up();
    assert!(until(4.0, || r.state()["connected"] == json!(false)).await, "a drop is noticed");
    assert!(until(4.0, || r.state()["connected"] == json!(true)).await, "it reconnects");
    assert!(fake.connections() >= 2);

    // its network port moved: it connects again by itself
    let before = fake.connections();
    r.module.network_changed();
    assert!(until(4.0, || fake.connections() > before).await, "a changed route connects again");

    r.module.stop().await;
    assert_eq!(r.state()["connected"], json!(false));
    assert_eq!(r.meters.label("prodmesh_rta"), None, "off withdraws the source");
}

impl Rig {
    /// The page, the status and the test agree on what arrives.
    async fn expect_feed(&self, feed: &str, state: HealthState, detail: &str) {
        assert!(until(4.0, || self.state()["feed"] == json!(feed)).await, "{feed}: {}", self.state());
        let h = self.module.health();
        assert_eq!((h.state, h.detail.as_ref()), (state, detail), "{feed}");
        assert_eq!(self.module.test().await["ok"], json!(feed == "receiving"), "{feed}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn being_connected_is_not_the_same_as_receiving() {
    let fake = Arc::new(Analyser { quiet: AtomicBool::new(true), ..Analyser::default() });
    let port = serve(Arc::clone(&fake)).await;
    let r = rig(Timing { fresh: Duration::from_millis(400), ..fast() });
    r.address(port);
    r.start().await;
    assert!(until(4.0, || r.state()["connected"] == json!(true) && fake.connections() == 1).await);
    r.expect_feed("never", HealthState::Warn, "Connected, but nothing has arrived yet").await;

    fake.say(&json!({"hello": "there"}));
    r.expect_feed("unrecognized", HealthState::Warn, "Connected, but Relay cannot read what arrives").await;
    assert_eq!(r.meters.reading("prodmesh_rta"), None, "nothing was published");

    // A signal state and loudness are understood, and neither is a level a board can show.
    fake.say(&json!({"signal": {"state": "ok"}, "lufs": -14.0}));
    r.expect_feed("signal_only", HealthState::Warn, "Connected, but no sound level or spectrum has arrived").await;
    assert_eq!(r.state()["reading_age"], json!(null));

    // Silence that is measured is a reading.
    fake.say(&json!({"slow_db": 0.0, "fast_db": 0.0, "weighting": "A", "signal": {"state": "silent"}}));
    r.expect_feed("receiving", HealthState::Ok, "Connected, signal silent").await;
    assert_eq!(r.meters.reading("prodmesh_rta").unwrap()["a_slow"], json!(0.0));

    // The signal state carries on past the time a reading counts for. The connection is up, and the readings are lost.
    assert!(
        until(4.0, || {
            fake.say(&json!({"signal": {"state": "ok"}}));
            r.state()["feed"] == json!("lost")
        })
        .await
    );
    r.expect_feed("lost", HealthState::Warn, "Connected, but the readings have stopped").await;
    assert_eq!((r.state()["connected"].clone(), r.state()["lufs"].clone()), (json!(true), json!(null)), "old loudness is not shown as current");

    fake.say(&json!({"slow_db": 60.0, "weighting": "A"}));
    r.expect_feed("receiving", HealthState::Ok, "Connected, signal ok").await;

    // It drops and comes back saying nothing, then its network port changes: lost both times, never "nothing yet".
    fake.hang_up();
    assert!(until(4.0, || fake.connections() == 2 && r.state()["connected"] == json!(true)).await);
    r.expect_feed("lost", HealthState::Warn, "Connected, but the readings have stopped").await;
    r.module.network_changed();
    assert!(until(4.0, || fake.connections() == 3 && r.state()["connected"] == json!(true)).await);
    r.expect_feed("lost", HealthState::Warn, "Connected, but the readings have stopped").await;
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spectrum_without_a_level_is_a_reading_and_loudness_alone_is_not() {
    let fake = Arc::new(Analyser { quiet: AtomicBool::new(true), ..Analyser::default() });
    let port = serve(Arc::clone(&fake)).await;
    let r = rig(fast());
    r.address(port);
    r.start().await;
    assert!(until(4.0, || r.state()["connected"] == json!(true) && fake.connections() == 1).await);
    // Levels in another weighting are not dBA, so with no spectrum there is nothing to show.
    fake.say(&json!({"slow_db": -20.0, "weighting": "Z", "lufs": -18.0}));
    r.expect_feed("signal_only", HealthState::Warn, "Connected, but no sound level or spectrum has arrived").await;
    assert_eq!(r.state()["lufs"], json!(-18.0));
    fake.say(&json!({"slow_db": -20.0, "weighting": "Z", "bands_db": bands()}));
    r.expect_feed("receiving", HealthState::Ok, "Connected").await;
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_analyser_that_is_not_there_is_a_sentence() {
    let r = rig(fast());
    r.address(1);
    r.start().await;
    assert!(until(4.0, || r.state()["error"] == json!("Could not reach the analyser")).await);
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Error, "Could not reach the analyser"));
    assert_eq!(r.module.test().await, json!({"ok": false, "detail": "Could not reach the analyser"}));
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_silent_analyser_is_dropped() {
    let fake = Arc::new(Analyser::default());
    let port = serve(Arc::clone(&fake)).await;
    let r = rig(Timing { quiet: Duration::from_millis(300), ..fast() });
    r.address(port);
    r.start().await;
    assert!(until(4.0, || fake.connections() >= 2).await, "a connection with nothing new for too long is dropped and made again");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_admin_routes() {
    let r = rig(fast());
    r.start().await;
    let (status, state) = r.send(Method::GET, A, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state, json!({"url": "", "warn_db": 85.0, "limit_db": 95.0, "configured": false, "connected": false, "error": "", "signal": "", "lufs": null, "messages": 0, "unknown": 0, "samples": [],
        "feed": "never", "feed_detail": "Connected, but nothing has arrived yet.", "reading_age": null}));
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Warn, "Not set up: enter the analyser's address"), "it says it is not set up");
    assert_eq!(r.module.test().await, json!({"ok": false, "detail": "Enter the analyser's address first."}));

    let refusal = json!({"error": "Enter the analyser's address as ws://host:port/path (or wss://)."});
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"url": "http://x"}))).await, (StatusCode::BAD_REQUEST, refusal.clone()));
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"url": 5}))).await, (StatusCode::BAD_REQUEST, refusal));
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!([1]))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(r.store.read("prodmesh_rta"), None, "a refused address saves nothing");

    r.board.refuse_manage.store(true, Ordering::SeqCst);
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"url": ""}))).await.0, StatusCode::FORBIDDEN, "a viewer cannot change it");
    assert_eq!(r.send(Method::GET, A, None).await.0, StatusCode::OK, "a viewer can look");
    r.board.refuse_manage.store(false, Ordering::SeqCst);

    let fake = Arc::new(Analyser::default());
    let port = serve(Arc::clone(&fake)).await;
    let url = format!("ws://127.0.0.1:{port}/rta");
    let (status, saved) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"url": format!(" {url} ")}))).await;
    assert_eq!((status, saved["url"].clone(), saved["configured"].clone()), (StatusCode::OK, json!(url), json!(true)));
    assert_eq!(r.store.read("prodmesh_rta"), Some(json!({"url": url, "warn_db": 85.0, "limit_db": 95.0})));
    assert!(until(4.0, || r.state()["connected"] == json!(true)).await, "saving connects to the new address");

    let (_, cleared) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"url": ""}))).await;
    assert_eq!((cleared["url"].clone(), cleared["connected"].clone(), cleared["configured"].clone()), (json!(""), json!(false), json!(false)), "an empty address switches it off");
    let notes = r.board.notes.lock().unwrap().clone();
    assert_eq!(notes, vec![("prodmesh_rta.settings".to_owned(), url), ("prodmesh_rta.settings".to_owned(), "(none)".to_owned())]);

    r.module.stop().await;
}

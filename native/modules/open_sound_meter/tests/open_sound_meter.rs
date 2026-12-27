#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Open Sound Meter (`tests/test_sound_modules.py` ported): the tolerant parser, the settings, a real UDP packet reaching core's metering, and the admin
//! routes with the module on and off. Nothing is replaced: the packets are sent from a real UDP socket on loopback.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::caps::{MeterSources, MeteringCap, METERING};
use relay_core::future::BoxFuture;
use relay_core::testkit::Store;
use relay_core::{Authorizer, HealthState, Host, Module, SettingsStore, Shutdown};
use relay_module_open_sound_meter::packet::{parse_packet, read_packet, Packet};
use relay_module_open_sound_meter::settings::clean_settings;
use relay_module_open_sound_meter::OpenSoundMeter;
use serde_json::{json, Value};
use tokio::net::UdpSocket;
use tower::ServiceExt;

const A: &str = "/api/admin/open-sound-meter";

fn read(data: &[u8]) -> Option<Value> {
    parse_packet(data, "A", "slow").map(Value::Object)
}

// ------------------------------------------------------------------ the parser and the settings
#[test]
fn reads_many_packet_shapes() {
    assert_eq!(read(br#"{"LAF": 71.2, "LAS": 69.9, "LCS": 74.0, "LAeq": 70.1}"#), Some(json!({"a_fast": 71.2, "a_slow": 69.9, "c_slow": 74.0, "leq_a": 70.1})), "named JSON");
    assert_eq!(read(b"LAF=71.2 LCF=75.5\n"), Some(json!({"a_fast": 71.2, "c_fast": 75.5})), "key=value text");
    assert_eq!(read(b"dBA: 68.5"), Some(json!({"a_slow": 68.5})), "key: value text");
    assert_eq!(parse_packet(br#"{"spl": 80}"#, "C", "fast").map(Value::Object), Some(json!({"c_fast": 80.0})), "a bare value takes the setting");
    assert_eq!(read(br#"{"meter": {"values": {"LAS": 66}}}"#), Some(json!({"a_slow": 66.0})), "nested JSON");
    assert_eq!(parse_packet(b"leq=70", "C", "slow"), None, "leq is A-only when bare");
    assert_eq!(parse_packet(b"leq=70", "A", "slow").map(Value::Object), Some(json!({"leq_a": 70.0})));
    assert_eq!(read(br#"{"freq": 1000, "gain": 3}"#), None, "unknown keys are not levels");
    assert_eq!(read(b"LAF=9999"), None, "an absurd number is dropped");
    assert_eq!(read(b"\xff\xfe\x00junk"), None, "junk bytes");
    assert_eq!(read(b""), None, "empty");
    assert_eq!(read(br#"{"a": {"LAF": 60}, "b": {"LAF": 70}}"#), Some(json!({"a_fast": 60.0})), "the first of two keys that mean the same wins");
    assert_eq!(read(b"[1, 2, 3]"), None, "a list of numbers has no level");
    assert_eq!(read(b"lafast=61 dbc=62"), Some(json!({"a_fast": 61.0, "c_slow": 62.0})), "long names, and a letter with a bare weighting");
}

/// What Open Sound Meter 1.5.2 sent on 2026-12-27, one packet a line, with the computer's name changed: `hello`, `readyRead`, `changed`, `levels` from a
/// microphone, `levels` as an empty channel begins, and `levels` in lasting silence.
const REAL: &str = include_str!("fixtures/osm-1.5.2.jsonl");

#[test]
fn reads_what_open_sound_meter_really_sends() {
    let read: Vec<Packet> = REAL.lines().map(|l| read_packet(l.as_bytes(), "A", "slow")).collect();
    assert_eq!(read.len(), 6);
    assert_eq!(read[..3], [Packet::NoLevel, Packet::NoLevel, Packet::NoLevel], "its other messages are known, and hold no level");
    let level = |packet: &Packet, slot: &str| match packet {
        Packet::Reading(r) => r[slot].as_f64().unwrap(),
        other => panic!("not a reading: {other:?}"),
    };
    let slots = ["a_fast", "a_slow", "c_fast", "c_slow"];
    let tenths = |packet: &Packet| slots.map(|s| (level(packet, s) * 10.0).round() / 10.0);
    assert_eq!(tenths(&read[3]), [104.5, 104.1, 119.8, 123.5], "the dB SPL Open Sound Meter shows: what it sends, and 140");
    assert_eq!(tenths(&read[4]), [-20.0, 108.8, -18.5, 113.1]);
    assert_eq!(tenths(&read[5]), [-20.0, -20.0, -18.5, -17.5], "silence is a reading, at the lowest level a meter shows");
}

#[test]
fn a_level_of_minus_infinity_is_silence() {
    let levels = |data: Value| read_packet(json!({"api": "Open Sound Meter", "message": "levels", "data": data}).to_string().as_bytes(), "A", "slow");
    assert_eq!(levels(json!({"A": {"Fast": null, "Slow": -60}})), Packet::Reading(json!({"a_fast": -20.0, "a_slow": 80.0}).as_object().unwrap().clone()));
    assert_eq!(levels(json!({"Z": {"Fast": -60}})), Packet::NoLevel, "only A and C are shown");
    assert_eq!(levels(json!({"A": {"Fast": "loud", "Slow": 61}})), Packet::NoLevel, "text, and an absurd number");
    assert_eq!(levels(json!(null)), Packet::NoLevel);
    assert_eq!(read_packet(b"what is this", "A", "slow"), Packet::Unknown);
}

#[test]
fn cleans_settings() {
    assert_eq!(clean_settings(&json!({"group": "10.0.0.1", "port": 0, "weighting": "Z"})), json!({"group": "", "port": 9999, "weighting": "A", "response": "slow", "warn_db": 85.0, "limit_db": 95.0}));
    assert_eq!(clean_settings(&json!({"group": "239.1.1.1", "port": 5000}))["group"], json!("239.1.1.1"), "a multicast address is kept");
    assert_eq!(clean_settings(&json!({"group": " 224.0.0.1 "}))["group"], json!("224.0.0.1"));
    assert_eq!(clean_settings(&json!({"group": "240.0.0.1"}))["group"], json!(""));
    assert_eq!(clean_settings(&json!({"group": "239.300.1.1"}))["group"], json!(""), "not an address at all");
    assert_eq!(clean_settings(&json!({"port": true}))["port"], json!(9999), "a bool is not a port");
    assert_eq!(clean_settings(&json!({"port": 70000}))["port"], json!(9999));
    assert_eq!(clean_settings(&json!({"weighting": "C", "response": "fast"})), json!({"group": "", "port": 9999, "weighting": "C", "response": "fast", "warn_db": 85.0, "limit_db": 95.0}));
    let s = clean_settings(&json!({"warn_db": 100, "limit_db": 90}));
    assert_eq!((s["warn_db"].clone(), s["limit_db"].clone()), (json!(100.0), json!(100.0)), "the limit never sits below the warning");
    assert_eq!(clean_settings(&json!({"warn_db": "90.04"}))["warn_db"], json!(90.0), "a number in text counts, to a tenth");
    assert_eq!(clean_settings(&json!({"warn_db": 5, "limit_db": 500})), json!({"group": "", "port": 9999, "weighting": "A", "response": "slow", "warn_db": 40.0, "limit_db": 140.0}));
    assert_eq!(clean_settings(&json!(null)), json!({"group": "", "port": 9999, "weighting": "A", "response": "slow", "warn_db": 85.0, "limit_db": 95.0}));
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
            if permission == "open_sound_meter.manage" && self.refuse_manage.load(Ordering::SeqCst) {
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
    module: Arc<OpenSoundMeter>,
    host: Host,
    store: Arc<Store>,
    meters: Arc<Meters>,
    board: Arc<Board>,
}

fn rig() -> Rig {
    rig_of(OpenSoundMeter::new())
}

fn rig_of(module: OpenSoundMeter) -> Rig {
    let store = Arc::new(Store::default());
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    let meters = Arc::new(Meters::default());
    host.provide("core", METERING, Arc::new(MeteringCap(std::sync::Arc::clone(&meters) as _)));
    let module = Arc::new(module);
    module.attach(&host);
    Rig { module, host, store, meters, board }
}

impl Rig {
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

/// A port nothing holds right now.
async fn free_port() -> u16 {
    UdpSocket::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port()
}

// ------------------------------------------------------------------ tests
#[tokio::test(flavor = "multi_thread")]
async fn a_real_udp_packet_reaches_the_meters() {
    let r = rig();
    assert_eq!(r.meters.label("open_sound_meter"), None, "nothing is offered while it is off");
    let port = free_port().await;
    r.store.replace("open_sound_meter", &json!({"port": port, "warn_db": 80, "limit_db": 90})).unwrap();
    r.start().await;
    assert_eq!(r.meters.label("open_sound_meter").as_deref(), Some("Open Sound Meter"), "it offers its source when it is switched on");
    assert_eq!(r.state()["listening"], json!(true));
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Warn, "Listening, nothing heard yet"));
    assert_eq!(r.module.test().await, json!({"ok": false, "detail": "Nothing heard yet. Check Open Sound Meter is broadcasting to this address and port."}));

    let tx = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    tx.send_to(br#"{"LAF": 72.5}"#, ("127.0.0.1", port)).await.unwrap();
    tx.send_to(b"what is this", ("127.0.0.1", port)).await.unwrap();
    assert!(until(4.0, || r.state()["packets"] == json!(2)).await, "two packets");
    let s = r.state();
    assert_eq!((s["unknown"].clone(), s["samples"].clone()), (json!(1), json!(["what is this"])), "one not understood, kept for the page");
    assert_eq!(r.meters.reading("open_sound_meter"), Some(json!({"a_fast": 72.5, "warn_db": 80.0, "limit_db": 90.0})), "published, with its own thresholds");
    assert_eq!(s["heard"], json!(true));
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Ok, "Receiving readings"));
    assert_eq!(r.module.test().await, json!({"ok": true, "detail": "Readings are arriving."}));

    // only five unknown packets are kept
    for i in 0..8 {
        tx.send_to(format!("nothing {i}").as_bytes(), ("127.0.0.1", port)).await.unwrap();
    }
    assert!(until(4.0, || r.state()["packets"] == json!(10)).await);
    assert_eq!(r.state()["samples"].as_array().unwrap().len(), 5);

    // its port moved: it listens again, counting from nothing
    r.module.network_changed();
    assert_eq!(r.state()["packets"], json!(0), "listening again starts the count again");
    assert_eq!(r.state()["listening"], json!(true));

    r.module.stop().await;
    assert_eq!(r.state()["listening"], json!(false), "stopped");
    assert_eq!(r.meters.label("open_sound_meter"), None, "off withdraws the source");
}

#[tokio::test(flavor = "multi_thread")]
async fn packets_arriving_are_not_the_same_as_readings() {
    let r = rig_of(OpenSoundMeter::new().with_fresh(Duration::from_millis(400)));
    let port = free_port().await;
    r.store.replace("open_sound_meter", &json!({"port": port})).unwrap();
    r.start().await;
    // Handed over as the socket hands them over. The socket itself is `a_real_udp_packet_reaches_the_meters`: here a test running beside this one could
    // be given the same free port, and take a packet meant for it.
    let hear = |data: &[u8]| r.module.service().unwrap().packet(data);
    let feed = |name: &'static str| r.state()["feed"] == json!(name);
    assert!(feed("never"));

    hear(b"what is this");
    assert!(feed("unrecognized"));
    assert_eq!(r.module.health().detail.as_ref(), "Listening, but no sound level was found in what arrived");
    assert_eq!(r.module.test().await, json!({"ok": false, "detail": "Packets have arrived, but Relay found no sound level in them."}));
    assert_eq!(r.meters.reading("open_sound_meter"), None);

    // Silence that is measured is a reading.
    hear(b"LAF=0.0");
    assert!(feed("receiving"));
    assert_eq!(r.meters.reading("open_sound_meter").unwrap()["a_fast"], json!(0.0));
    assert_eq!((r.module.health().state, r.module.test().await["ok"].clone()), (HealthState::Ok, json!(true)));

    // The feed stops: lost, and not "nothing heard yet".
    assert!(until(4.0, || feed("lost")).await);
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Warn, "Listening, but the readings have stopped"));
    assert_eq!(r.module.test().await, json!({"ok": false, "detail": "The readings have stopped. Nothing is arriving now."}));
    assert_eq!(r.state()["heard"], json!(false));

    // Packets that hold no level do not bring it back, and the test tells the two apart.
    hear(b"still here");
    assert!(feed("lost"));
    assert_eq!(r.module.test().await["detail"], json!("The readings have stopped. Packets still arrive, but Relay finds no sound level in them."));

    hear(b"LAF=61");
    assert!(feed("receiving"), "it recovers");

    // Its network port moves and nothing comes: still lost. Another UDP port is another feed.
    r.module.network_changed();
    assert!(until(4.0, || feed("lost")).await);
    let next = free_port().await;
    r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"port": next}))).await;
    assert!(feed("never"));
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_measurement_is_lost_while_open_sound_meter_still_says_hello() {
    let r = rig_of(OpenSoundMeter::new().with_fresh(Duration::from_millis(400)));
    r.store.replace("open_sound_meter", &json!({"port": free_port().await})).unwrap();
    r.start().await;
    let real: Vec<&str> = REAL.lines().collect();
    let hear = |line: usize| r.module.service().unwrap().packet(real[line].as_bytes());
    let feed = |name: &'static str| r.state()["feed"] == json!(name);
    hear(0);
    assert!(feed("unrecognized"), "Open Sound Meter is there, and measures nothing");
    hear(3);
    assert!(feed("receiving"));
    hear(5);
    assert!(feed("receiving"), "silence is not a missing reading");
    assert!(
        until(4.0, || {
            hear(0);
            feed("lost")
        })
        .await
    );
    assert_eq!(r.module.test().await["detail"], json!("The readings have stopped. Packets still arrive, but Relay finds no sound level in them."));
    hear(3);
    assert!(feed("receiving"), "it recovers");
    assert_eq!((r.state()["unknown"].clone(), r.state()["samples"].clone()), (json!(0), json!([])), "its own messages are not counted as not understood");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_port_that_is_taken_is_a_sentence() {
    let held = UdpSocket::bind("0.0.0.0:0").await.unwrap();
    let port = held.local_addr().unwrap().port();
    let r = rig();
    r.store.replace("open_sound_meter", &json!({"port": port})).unwrap();
    r.start().await;
    // it listens with address reuse, so a plain socket on the port may or may not stop it; either way the answer is a sentence, never the system's text
    let s = r.state();
    match s["error"].as_str().unwrap() {
        "" => assert_eq!(s["listening"], json!(true)),
        e => {
            assert_eq!(s["listening"], json!(false));
            assert_eq!(e, format!("UDP port {port} is already in use or cannot be opened."));
            assert_eq!(r.module.health().state, HealthState::Error);
        }
    }
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_admin_routes() {
    let r = rig();
    let port = free_port().await;
    r.store.replace("open_sound_meter", &json!({"port": port})).unwrap();
    r.start().await;
    let (status, state) = r.send(Method::GET, A, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state["port"], json!(port));
    assert_eq!(state["packets"], json!(0));

    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"group": "10.0.0.1"}))).await, (StatusCode::BAD_REQUEST, json!({"error": "That is not a multicast address. Use one from 224.0.0.0 to 239.255.255.255, or leave it empty to listen for plain UDP."})));
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"group": 5}))).await, (StatusCode::BAD_REQUEST, json!({"error": "Enter a multicast address such as 239.1.1.1, or leave it empty."})));
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!([1]))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(r.store.read("open_sound_meter"), Some(json!({"port": port})), "a refused change saves nothing");

    r.board.refuse_manage.store(true, Ordering::SeqCst);
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"port": 5000}))).await.0, StatusCode::FORBIDDEN, "a viewer cannot change it");
    assert_eq!(r.send(Method::GET, A, None).await.0, StatusCode::OK, "a viewer can look");
    r.board.refuse_manage.store(false, Ordering::SeqCst);

    let next = free_port().await;
    let (status, saved) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"port": next, "weighting": "C", "response": "fast"}))).await;
    assert_eq!((status, saved["port"].clone(), saved["weighting"].clone(), saved["response"].clone(), saved["listening"].clone()), (StatusCode::OK, json!(next), json!("C"), json!("fast"), json!(true)));
    assert_eq!(r.store.read("open_sound_meter"), Some(json!({"group": "", "port": next, "weighting": "C", "response": "fast", "warn_db": 85.0, "limit_db": 95.0})));
    let tx = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    tx.send_to(br#"{"spl": 66}"#, ("127.0.0.1", next)).await.unwrap();
    assert!(until(4.0, || r.meters.reading("open_sound_meter").is_some()).await);
    assert_eq!(r.meters.reading("open_sound_meter").unwrap()["c_fast"], json!(66.0), "a bare value takes the saved weighting and response");
    let notes = r.board.notes.lock().unwrap().clone();
    assert_eq!(notes, vec![("open_sound_meter.settings".to_owned(), format!("UDP:{next}"))]);

    r.module.stop().await;
}

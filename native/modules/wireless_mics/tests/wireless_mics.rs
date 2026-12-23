#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Wireless mics (`tests/test_wireless_mics.py` ported): Shure framing and state, a receiver against a fake Shure receiver on loopback, settings, warnings, positions
//! and the admin routes with the module on and off.
//!
//! NO REAL SHURE RECEIVER WAS USED. The fake answers the way Shure's published command strings say, so this proves the client against that reading of the
//! documents, not against hardware.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::access::{Caller, Peer};
use relay_core::caps::{Described, DirItem, Directory, DirectoryCap, RundownNow, DIRECTORY, DIRECTORY_CHANGED, RUNDOWN_NOW};
use relay_core::future::BoxFuture;
use relay_core::testkit::Store;
use relay_core::{Authorizer, HealthState, Host, Module, Net, Shutdown};
use relay_module_wireless_mics::service::{card_level, warnings_for};
use relay_module_wireless_mics::settings::{clean_settings, validate};
use relay_module_wireless_mics::shure::{apply, audio_percent, parse, rf_percent, Chan, Receiver};
use relay_module_wireless_mics::WirelessMics;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tower::ServiceExt;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

/// Wait for `cond` to hold, polling; the test fails if it does not within a few seconds.
async fn wait_for<F: Future<Output = bool>>(what: &str, mut cond: impl FnMut() -> F) {
    for _ in 0..400 {
        if cond().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for: {what}");
}

// ------------------------------------------------------------------ framing and state
#[test]
fn framing() {
    let (msgs, rest) = parse(b"< REP 1 BATT_CHARGE 085 >< SAMPLE 2 ALL AX 090 030 >< REP 1 AUD");
    assert_eq!(msgs, [words("REP 1 BATT_CHARGE 085"), words("SAMPLE 2 ALL AX 090 030")], "whole messages come out as words");
    assert_eq!(rest, b"< REP 1 AUD", "an unfinished message is kept");
    assert_eq!(parse(b"noise< GET 1 X >").0, [words("GET 1 X")], "junk before a message is skipped");
    assert_eq!(parse(b"abc"), (vec![], vec![]), "no message, nothing kept");
    assert_eq!(parse(b"< >< \x0b\x1c >").0, Vec::<Vec<String>>::new(), "nothing between the brackets is no message (Python's whitespace)");
    assert_eq!(parse(b"< A\x1cB\xffC >").0, [vec!["A".to_owned(), "B\u{fffd}C".to_owned()]], "a byte past 127 is one replacement character");
}

fn changes(chans: &mut [Chan], message: &str) -> bool {
    let before = chans.to_vec();
    apply(chans, &words(message));
    chans != before
}

#[test]
fn state_from_messages() {
    let mut chans = vec![Chan::default(); 2];
    apply(&mut chans, &words("REP 1 TX_TYPE QLXD2"));
    assert!(chans[0].present, "a transmitter type marks it present");
    for m in ["REP 1 BATT_CHARGE 085", "REP 1 BATT_RUN_TIME 00240", "REP 1 AUDIO_MUTE ON", "REP 1 CHAN_NAME {Pastor}"] {
        apply(&mut chans, &words(m));
    }
    assert_eq!((chans[0].battery, chans[0].minutes, chans[0].muted, chans[0].name.as_str()), (Some(85), Some(240), true, "Pastor"), "battery, run time, mute and name");
    assert!(changes(&mut chans, "SAMPLE 1 ALL AX 090 030"), "a meter sample");
    assert_eq!((chans[0].rf_dbm, chans[0].audio, chans[0].antenna.as_str()), (Some(-38), Some(30), "AX"), "RF is n - 128 dBm, audio is 0-50");
    assert!(!changes(&mut chans, "SAMPLE 1 ALL AX 090 030"), "the same sample changes nothing");
    apply(&mut chans, &words("REP 2 BATT_CHARGE 255"));
    assert_eq!(chans[1].battery, None, "255 is an unknown battery");
    apply(&mut chans, &words("REP 2 BATT_RUN_TIME 65535"));
    assert_eq!(chans[1].minutes, None, "65535 is an unknown run time");
    assert!(!changes(&mut chans, "REP 9 AUDIO_MUTE ON"), "a channel the receiver does not have is ignored");
    assert!(!changes(&mut chans, "REP 0 AUDIO_MUTE ON"), "so is channel 0");
    assert!(!changes(&mut chans, "REP x AUDIO_MUTE ON") && !changes(&mut chans, "GET 1 AUDIO_MUTE ON") && !changes(&mut chans, "REP 1"), "and what is not a report");
    apply(&mut chans, &words("SAMPLE 1 ALL ZZ 200 99"));
    assert_eq!((chans[0].antenna.as_str(), chans[0].rf_dbm, chans[0].audio), ("", Some(-13), Some(50)), "an unknown antenna is none and the meters are capped");
    apply(&mut chans, &words("REP 1 TX_TYPE UNKN"));
    assert_eq!((chans[0].present, chans[0].battery, chans[0].rf_dbm), (false, None, None), "no transmitter clears the readings");
    apply(&mut chans, &words("REP 1 CHAN_NAME { A very long channel name that goes on and on }"));
    assert_eq!(chans[0].name.chars().count(), 31, "a name is cut at 31");
    assert_eq!([-120, -100, -65, -30, -10].map(|d| rf_percent(Some(d))), [Some(0), Some(0), Some(50), Some(100), Some(100)], "RF scales to 0-100");
    assert_eq!(rf_percent(None), None);
    assert_eq!([0, 25, 50].map(|a| audio_percent(Some(a))), [Some(0), Some(50), Some(100)], "audio scales to 0-100");
    assert_eq!(audio_percent(None), None);
}

#[test]
fn settings() {
    let s = clean_settings(&json!({
        "receivers": [{"id": "a1", "name": " Stage  left ", "host": "10.0.0.5", "channels": 9}, {"id": "a1", "host": "10.0.0.6"}, {"id": "A!", "host": "x"}, {"id": "b2", "host": "bad host"}],
        "manual": [{"id": "m1", "name": "Choir", "kind": "iem"}, {"id": "m2", "name": ""}, {"id": "m3", "name": "X", "kind": "?"}],
        "assign": {"a1:1": {"position_ref": "nonsense"}}, "low_battery": 500,
    }));
    let rs: Vec<(&str, &str, i64, i64)> = s["receivers"].as_array().unwrap().iter().map(|r| (r["id"].as_str().unwrap(), r["name"].as_str().unwrap(), r["port"].as_i64().unwrap(), r["channels"].as_i64().unwrap())).collect();
    assert_eq!(rs, [("a1", "Stage left", 2202, 4)], "one good receiver, name tidied, channels capped to the default");
    let ms: Vec<(&str, &str)> = s["manual"].as_array().unwrap().iter().map(|m| (m["id"].as_str().unwrap(), m["kind"].as_str().unwrap())).collect();
    assert_eq!(ms, [("m1", "iem"), ("m3", "mic")], "manual gear needs a name and a known kind");
    assert_eq!((&s["assign"], &s["low_battery"]), (&json!({}), &json!(20)), "an assignment that is not a position ref is dropped, a bad threshold falls back");
    assert_eq!(clean_settings(&Value::Null)["receivers"], json!([]), "nothing in, defaults out");
    let s = clean_settings(&json!({"receivers": [{"id": "r1", "host": "  10.0.0.5\u{1c} ", "port": 70000, "channels": 2.0}, {"id": "r2", "host": "mixer.local", "port": 9000, "channels": 2}], "weak_rf_dbm": -50, "low_battery": true}));
    assert_eq!((s["receivers"][0]["host"].clone(), s["receivers"][0]["port"].clone(), s["receivers"][0]["channels"].clone()), (json!("10.0.0.5"), json!(2202), json!(4)), "a host is stripped, a bad port and a float fall back");
    assert_eq!((s["receivers"][1]["name"].clone(), s["receivers"][1]["port"].clone(), s["weak_rf_dbm"].clone(), s["low_battery"].clone()), (json!("mixer.local"), json!(9000), json!(-50), json!(20)), "an unnamed receiver takes its host, a bool is not a number");
    let many: Vec<Value> = (0..20).map(|i| json!({"id": format!("r{i}"), "host": "h"})).collect();
    assert_eq!(clean_settings(&json!({"receivers": many}))["receivers"].as_array().unwrap().len(), 16, "no more than 16 receivers");
    let a = clean_settings(&json!({"assign": {"manual:m1": {"position_ref": "position:pco:7/9", "position_name": "  Vocals  lead "}}}));
    assert_eq!(a["assign"], json!({"manual:m1": {"position_ref": "position:pco:7/9", "position_name": "Vocals lead"}}), "a position ref is kept with its tidied name");
}

#[test]
fn warnings() {
    let ok = Chan { present: true, battery: Some(80), rf_dbm: Some(-50), ..Chan::default() };
    let levels = |c: &Chan| -> Vec<String> { warnings_for(c, 20, -85).iter().map(|w| w["level"].as_str().unwrap().to_owned()).collect() };
    let ids = |c: &Chan| -> Vec<String> { warnings_for(c, 20, -85).iter().map(|w| w["id"].as_str().unwrap().to_owned()).collect() };
    assert!(warnings_for(&ok, 20, -85).is_empty(), "a healthy transmitter has none");
    assert_eq!(levels(&Chan { battery: Some(20), ..ok.clone() }), ["warn"], "low battery warns");
    assert_eq!(levels(&Chan { battery: Some(10), ..ok.clone() }), ["bad"], "a nearly flat battery is bad");
    assert_eq!(ids(&Chan { rf_dbm: Some(-90), muted: true, ..ok.clone() }), ["rf", "mute"], "weak signal and mute");
    assert_eq!(warnings_for(&Chan { battery: Some(5), ..ok }, 20, -85)[0]["text"], "Battery 5%");
    assert_eq!(card_level(&[json!({"level": "warn"}), json!({"level": "bad"})]), "bad", "a card's level is its worst warning");
    assert_eq!((card_level(&[json!({"level": "warn"})]), card_level(&[])), ("warn", "ok"));
}

// ------------------------------------------------------------------ a receiver against a fake Shure receiver on loopback
/// A two-channel receiver: answers GET from `values`, starts SAMPLEs after SET METER_RATE.
struct FakeShure {
    seen: Arc<Mutex<Vec<String>>>,
    to_client: tokio::sync::mpsc::UnboundedSender<Option<String>>,
}

async fn fake_shure() -> (FakeShure, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (to_client, mut from_test) = tokio::sync::mpsc::unbounded_channel::<Option<String>>();
    let values: HashMap<(String, &str), &str> = [(("1".to_owned(), "TX_TYPE"), "QLXD2"), (("1".to_owned(), "BATT_CHARGE"), "012"), (("1".to_owned(), "BATT_RUN_TIME"), "00030"), (("1".to_owned(), "AUDIO_MUTE"), "OFF"), (("1".to_owned(), "CHAN_NAME"), "{Pastor}"), (("2".to_owned(), "TX_TYPE"), "UNKN")].into();
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            tokio::select! {
                got = sock.read(&mut chunk) => {
                    let n = got.unwrap_or(0);
                    if n == 0 { return; }
                    buf.extend_from_slice(&chunk[..n]);
                    let (msgs, rest) = parse(&buf);
                    buf = rest;
                    for w in msgs {
                        log.lock().unwrap().push(w.join(" "));
                        if w[0] == "GET" {
                            if let Some(v) = values.get(&(w[1].clone(), w[2].as_str())) {
                                sock.write_all(format!("< REP {} {} {v} >", w[1], w[2]).as_bytes()).await.unwrap();
                            }
                        } else if w[0] == "SET" && w[2] == "METER_RATE" {
                            sock.write_all(format!("< SAMPLE {} ALL XB 060 040 >", w[1]).as_bytes()).await.unwrap();
                        }
                    }
                }
                said = from_test.recv() => match said {
                    Some(Some(text)) => sock.write_all(text.as_bytes()).await.unwrap(),
                    _ => return,   // the receiver goes away
                },
            }
        }
    });
    (FakeShure { seen, to_client }, port)
}

#[tokio::test]
async fn a_receiver_against_a_fake_shure_receiver_on_loopback() {
    let (fake, port) = fake_shure().await;
    let rx = Receiver::new("a1", 2);
    rx.start(Net::unrouted(), "127.0.0.1".to_owned(), port);
    wait_for("both meters", || async { rx.connected() && rx.chan(1).is_some_and(|c| c.rf_dbm.is_some()) }).await;
    wait_for("channel 1 read", || async { rx.chan(1).is_some_and(|c| c.battery.is_some() && c.name == "Pastor" && c.minutes.is_some()) }).await;
    let asked = fake.seen.lock().unwrap().clone();
    assert!(asked.contains(&"SET 1 METER_RATE 00500".to_owned()) && asked.contains(&"SET 2 METER_RATE 00500".to_owned()) && asked.contains(&"GET 1 BATT_CHARGE".to_owned()), "it turns on meters per channel and asks each value: {asked:?}");
    let c1 = rx.chan(1).unwrap();
    assert_eq!((c1.name.as_str(), c1.battery, c1.minutes, c1.rf_dbm, c1.audio), ("Pastor", Some(12), Some(30), Some(-68), Some(40)), "channel 1 is read");
    assert!(!rx.chan(2).unwrap().present, "channel 2 has no transmitter");
    assert!(rx.chan(3).is_none() && rx.chan(0).is_none(), "and there is no third");
    fake.to_client.send(Some("< REP 1 BATT_CHARGE 009 >< REP 1 AUDIO_MUTE ON >".to_owned())).unwrap();
    wait_for("a pushed report", || async { rx.chan(1).is_some_and(|c| c.battery == Some(9)) }).await;
    assert!(rx.chan(1).unwrap().muted, "a pushed report changes the state with no new question");
    fake.to_client.send(None).unwrap();
    wait_for("offline", || async { !rx.connected() }).await;
    assert_eq!((rx.connected(), rx.chan(1).unwrap().present, rx.error().is_empty()), (false, false, false), "when the receiver goes away it is offline, its readings forgotten, and it says why");
    rx.close().await;
    assert!(!rx.connected(), "closed");
}

#[tokio::test]
async fn a_receiver_that_is_not_there_says_so_and_keeps_trying() {
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port()
    };
    let rx = Receiver::new("a1", 1);
    rx.start(Net::unrouted(), "127.0.0.1".to_owned(), port);
    wait_for("an error", || async { !rx.error().is_empty() }).await;
    assert_eq!((rx.connected(), rx.error().as_str()), (false, "Could not reach the receiver"));
    rx.close().await;
}

#[tokio::test]
async fn a_receiver_that_sends_nonsense_is_dropped() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let _ = sock.write_all(&vec![b'<'; 70_000]).await;
        let mut sink = [0u8; 64];
        while sock.read(&mut sink).await.is_ok_and(|n| n > 0) {}
    });
    let rx = Receiver::new("a1", 1);
    rx.start(Net::unrouted(), "127.0.0.1".to_owned(), port);
    wait_for("the error", || async { rx.error() == "The receiver sent something Relay could not read" }).await;
    rx.close().await;
}

// ------------------------------------------------------------------ positions, cards and the admin routes
/// Who is calling, what they may do, and what the audit log was told.
#[derive(Default)]
struct Board {
    refuse: Mutex<Vec<&'static str>>,
    notes: Mutex<Vec<(String, String, String)>>,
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
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, summary: &'a str, target: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.notes.lock().unwrap().push((action.to_owned(), summary.to_owned(), target.to_owned())) })
    }
    fn caller<'a>(&'a self, _r: &'a Parts) -> BoxFuture<'a, Option<Caller>> {
        Box::pin(async { Some(Caller { id: 1, username: "admin1".into(), name: "Ada".into(), ..Caller::default() }) })
    }
}

/// Planning Center's teams and positions, as core's directory holds them.
#[derive(Default)]
struct Church(Mutex<Vec<DirItem>>);

impl Church {
    fn all(&self) -> Vec<DirItem> {
        self.0.lock().unwrap().clone()
    }
}

impl Directory for Church {
    fn positions(&self) -> Vec<DirItem> {
        self.all().into_iter().filter(|i| i.reference.starts_with("position:")).collect()
    }
    fn describe(&self, reference: &str, saved: &str) -> Described {
        match self.item(reference) {
            Some(i) => Described { name: i.name, missing: i.missing, unmatched: false },
            None => Described { name: saved.to_owned(), missing: false, unmatched: reference.is_empty() && !saved.is_empty() },
        }
    }
    fn knows(&self, reference: &str) -> bool {
        self.item(reference).is_some()
    }
    fn item(&self, reference: &str) -> Option<DirItem> {
        self.all().into_iter().find(|i| i.reference == reference)
    }
}

struct Rig {
    module: Arc<WirelessMics>,
    host: Host,
    board: Arc<Board>,
    church: Arc<Church>,
    store: Arc<Store>,
}

async fn rig() -> Rig {
    let store = Arc::new(Store::default());
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    let church = Arc::new(Church::default());
    *church.0.lock().unwrap() = vec![
        DirItem { reference: "team:pco:7".into(), name: "Band".into(), parent: String::new(), team: String::new(), missing: false },
        DirItem { reference: "position:pco:7/9".into(), name: "Vocals".into(), parent: "team:pco:7".into(), team: "Band".into(), missing: false },
    ];
    struct Shared(Arc<Church>);
    impl Directory for Shared {
        fn positions(&self) -> Vec<DirItem> {
            self.0.positions()
        }
        fn describe(&self, r: &str, s: &str) -> Described {
            self.0.describe(r, s)
        }
        fn knows(&self, r: &str) -> bool {
            self.0.knows(r)
        }
        fn item(&self, r: &str) -> Option<DirItem> {
            self.0.item(r)
        }
    }
    host.provide("core", DIRECTORY, Arc::new(DirectoryCap(Arc::new(Shared(std::sync::Arc::clone(&church))))));
    let module = Arc::new(WirelessMics::new());
    Module::attach(&*module, &host);
    Rig { module, host, board, church, store }
}

impl Rig {
    fn role(&self, role: &str) {
        let mut refuse = self.board.refuse.lock().unwrap();
        refuse.clear();
        if role == "viewer" {
            refuse.push("wireless_mics.manage");
        }
    }

    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("host", "relay.local:8443").body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        req.extensions_mut().insert(Peer([10, 0, 0, 9].into()));
        let res = Module::routes(&*self.module).oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn get(&self) -> (StatusCode, Value) {
        self.send(Method::GET, "/api/admin/wireless-mics", None).await
    }

    async fn put(&self, body: Value) -> (StatusCode, Value) {
        self.send(Method::PUT, "/api/admin/wireless-mics/settings", Some(body)).await
    }

    fn saved(&self) -> Value {
        self.host.settings("wireless_mics").unwrap_or(Value::Null)
    }
}

fn card<'a>(v: &'a Value, key: &str) -> &'a Value {
    v["cards"].as_array().unwrap().iter().find(|c| c["key"] == key).unwrap_or_else(|| panic!("no card {key}"))
}

#[tokio::test]
async fn positions_cards_and_the_admin_routes() {
    let r = rig().await;
    let (s, v) = r.get().await;
    assert_eq!((s, &v["cards"], v["positions"][0]["ref"].clone(), v["positions"][0]["team"].clone()), (StatusCode::OK, &json!([]), json!("position:pco:7/9"), json!("Band")), "empty to begin with, with the positions to pick");
    let body = json!({"receivers": [{"id": "a1", "name": "Stage", "host": "10.0.0.5"}], "manual": [{"id": "m1", "name": "Choir pack", "kind": "iem"}], "assign": {"manual:m1": {"position_ref": "position:pco:7/9"}}});
    let (s, v) = r.put(body.clone()).await;
    assert_eq!((s, v["cards"].as_array().unwrap().len()), (StatusCode::OK, 5), "saved: four receiver channels and one manual pack");
    let m = card(&v, "manual:m1");
    assert_eq!((m["position"].clone(), m["online"].clone(), m["battery"].clone(), m["kind"].clone(), m["source"].clone()), (json!("Vocals"), Value::Null, Value::Null, json!("iem"), json!("manual")), "the manual pack shows its position by the directory's name and no readings");
    assert_eq!((m["position_ref"].clone(), m["missing"].clone(), m["unmatched"].clone(), m["person"].clone(), m["level"].clone()), (json!("position:pco:7/9"), json!(false), json!(false), Value::Null, json!("ok")));
    assert_eq!((card(&v, "a1:1")["online"].clone(), card(&v, "a1:1")["present"].clone(), card(&v, "a1:1")["name"].clone()), (json!(false), json!(false), json!("Stage 1")), "a receiver Relay has not reached shows as offline and not present");
    assert_eq!(r.saved()["assign"]["manual:m1"], json!({"position_ref": "position:pco:7/9", "position_name": "Vocals"}), "the position is saved with the directory's name");
    assert_eq!(r.put(json!({"receivers": body["receivers"], "manual": body["manual"], "assign": {"manual:m1": {"position_ref": "position:pco:1/1"}}})).await.0, StatusCode::BAD_REQUEST, "a made-up position is refused");
    assert_eq!(r.put(json!({"receivers": [{"id": "z", "host": ""}]})).await, (StatusCode::BAD_REQUEST, json!({"detail": "A receiver needs an address: its IP address or name."})), "a receiver with no address is refused");
    assert_eq!(r.put(json!({"manual": [{"id": "z", "name": " "}]})).await, (StatusCode::BAD_REQUEST, json!({"detail": "Give each manual mic or pack a name."})), "a manual mic with no name is refused");
    assert_eq!(r.put(json!({"assign": {"manual:m1": {"position_ref": 5}}})).await, (StatusCode::BAD_REQUEST, json!({"detail": "Choose the position from the list."})), "and a position that is not text");
    assert_eq!(r.send(Method::PUT, "/api/admin/wireless-mics/settings", Some(json!([1]))).await.0, StatusCode::UNPROCESSABLE_ENTITY, "a body that is not an object");
    r.role("viewer");
    assert_eq!((r.get().await.0, r.put(body).await.0), (StatusCode::OK, StatusCode::FORBIDDEN), "a viewer can look but not change");
    r.role("admin");

    *r.church.0.lock().unwrap() = vec![DirItem { reference: "position:pco:7/9".into(), name: "Choir".into(), parent: String::new(), team: String::new(), missing: false }];
    r.module.start(r.host.clone(), json!({})).await.unwrap();
    r.host.announce(DIRECTORY_CHANGED, "pco");
    assert_eq!(r.saved()["assign"]["manual:m1"]["position_name"], "Choir", "a renamed position is renamed in the saved assignment");
    assert_eq!(r.module.health().state, HealthState::Warn, "health with a receiver that is not connected");
    assert_eq!(r.module.health().detail, "1 of 1 receivers not connected");
    assert_eq!(r.module.test().await, json!({"ok": false, "detail": "Not connected: Stage"}), "the test names the receiver that is down");
    let (_, v) = r.get().await;
    assert_eq!(card(&v, "a1:1")["warnings"], json!([{"id": "offline", "level": "bad", "text": "Receiver offline"}]), "once started an unreached receiver is offline and bad");
    assert_eq!(card(&v, "a1:1")["level"], "bad");
    let notes = r.board.notes.lock().unwrap().clone();
    assert_eq!(notes, [("wireless_mics.settings".to_owned(), "Changed the wireless mics".to_owned(), "1 receivers, 1 manual".to_owned())], "each change is in the audit trail, a refusal is not");
    let trace = r.host.using::<relay_core::caps::TraceSource>("trace.wireless_mics").expect("the signal path's hops");
    assert_eq!((trace.hops)().await[0]["state"], "offline", "an unreached receiver passes nothing");
    assert!(r.host.using::<relay_core::caps::GearFeed>("gear.wireless_mics").is_some(), "its outputs as connectors");
    let ready = r.host.using::<relay_core::caps::Readiness>("ready.wireless_mics").expect("on the pre-service check");
    let rows = (ready.check)();
    assert_eq!((rows.len(), rows[0].clone()), (4, json!({"name": "Stage 1", "ok": false, "detail": "Receiver offline"})), "the receiver's channels, not the manual pack");
    r.module.stop().await;
    assert!(r.host.using::<relay_core::caps::TraceSource>("trace.wireless_mics").is_none(), "off: its hops are gone");
    r.host.announce(DIRECTORY_CHANGED, "pco");
    *r.church.0.lock().unwrap() = vec![DirItem { reference: "position:pco:7/9".into(), name: "Elsewhere".into(), parent: String::new(), team: String::new(), missing: false }];
    r.host.announce(DIRECTORY_CHANGED, "pco");
    assert_eq!(r.saved()["assign"]["manual:m1"]["position_name"], "Choir", "stopped, it no longer hears the directory");
    let _ = &r.store;
}

#[tokio::test]
async fn health_and_the_test_with_nothing_then_only_manual_gear() {
    let r = rig().await;
    let h = r.module.health();
    assert_eq!((h.state, h.detail.to_string()), (HealthState::Warn, "Not set up: add a receiver or a manual mic".to_owned()));
    assert_eq!(r.module.test().await, json!({"ok": false, "detail": "Add a receiver first."}));
    r.put(json!({"manual": [{"id": "m1", "name": "Choir"}, {"id": "m2", "name": "Pack", "kind": "iem"}]})).await;
    let h = r.module.health();
    assert_eq!((h.state, h.detail.to_string()), (HealthState::Ok, "2 manual".to_owned()));
}

#[tokio::test]
async fn a_receiver_that_is_connected_shows_its_readings_and_who_is_on_the_position() {
    let r = rig().await;
    let (fake, port) = fake_shure().await;
    r.host.provide("planning_center", RUNDOWN_NOW, Arc::new(RundownNow(Box::new(|_, _| json!({"people": [
        {"name": "Sam", "position": "vocals", "status": "declined", "photo": "x"},
        {"name": "Jo", "position": " Vocals ", "status": "confirmed", "photo": "https://p/jo.png"},
        {"name": "", "position": "Vocals", "status": "confirmed"}]})))));
    r.module.start(r.host.clone(), json!({})).await.unwrap();
    let (s, _) = r.put(json!({"receivers": [{"id": "a1", "name": "Stage", "host": "127.0.0.1", "port": port, "channels": 2}], "assign": {"a1:1": {"position_ref": "position:pco:7/9"}}, "low_battery": 15})).await;
    assert_eq!(s, StatusCode::OK);
    let seen = Mutex::new(Value::Null);
    wait_for("readings on the card", || async {
        let (_, v) = r.get().await;
        let c = card(&v, "a1:1").clone();
        let ready = c["present"] == true && c["rf"] != Value::Null;
        *seen.lock().unwrap() = c;
        ready
    })
    .await;
    let c = seen.lock().unwrap().clone();
    assert_eq!((c["name"].clone(), c["battery"].clone(), c["minutes"].clone(), c["rf_dbm"].clone(), c["rf"].clone(), c["audio"].clone(), c["antenna"].clone(), c["tx"].clone()), (json!("Pastor"), json!(12), json!(30), json!(-68), json!(46), json!(80), json!("XB"), json!("QLXD2")), "the card carries what the receiver said");
    assert_eq!((c["warnings"].clone(), c["level"].clone()), (json!([{"id": "battery", "level": "warn", "text": "Battery 12%"}]), json!("warn")), "a battery under the threshold warns");
    assert_eq!((c["position"].clone(), c["person"].clone()), (json!("Vocals"), json!({"name": "Jo", "photo": "https://p/jo.png"})), "the person on the position is the one confirmed, not the one who declined");
    let (_, v) = r.get().await;
    assert_eq!((card(&v, "a1:2")["present"].clone(), card(&v, "a1:2")["online"].clone(), card(&v, "a1:2")["level"].clone()), (json!(false), json!(true), json!("ok")), "a channel with no transmitter is online and quiet");
    assert_eq!((v["receivers"][0]["connected"].clone(), v["unproven"].clone()), (json!(true), json!(true)));
    let h = r.module.health();
    assert_eq!((h.state, h.detail.to_string()), (HealthState::Ok, "1 receiver connected (unproven on hardware)".to_owned()));
    assert_eq!(r.module.test().await, json!({"ok": true, "detail": "Every receiver is connected."}));
    drop(fake);
    r.module.stop().await;
    let (_, v) = r.get().await;
    assert_eq!(card(&v, "a1:1")["online"], false, "stopped, nothing is connected");
}

#[test]
fn slx_d_reports_and_meters() {
    let mut chans = vec![Chan::default()];
    for m in ["REP 1 TX_MODEL SLXD2", "REP 1 TX_BATT_BARS 004", "REP 1 TX_BATT_MINS 00125", "SAMPLE 1 ALL 102 100 070"] {
        apply(&mut chans, &words(m));
    }
    let c = &chans[0];
    assert_eq!((c.present, c.tx.as_str(), c.battery, c.minutes, c.rf_dbm, c.audio), (true, "SLXD2", Some(80), Some(125), Some(-50), Some(30)));
    apply(&mut chans, &words("REP 1 TX_BATT_MINS 65534"));
    assert_eq!(chans[0].minutes, None, "still being worked out");
    apply(&mut chans, &words("REP 1 TX_MODEL UNKNOWN"));
    assert_eq!((chans[0].present, chans[0].gone, chans[0].last_battery), (false, true, Some(80)));
}

struct Button(Mutex<Vec<&'static str>>);

impl relay_core::caps::AlertButtons for Button {
    fn buttons(&self) -> Vec<(String, String)> {
        vec![("b1".to_owned(), "Stage".to_owned())]
    }
    fn is_on(&self, _id: &str) -> bool {
        self.0.lock().unwrap().last() == Some(&"press")
    }
    fn exists(&self, id: &str) -> bool {
        id == "b1"
    }
    fn press(&self, _id: &str, _by: &str) -> bool {
        self.0.lock().unwrap().push("press");
        true
    }
    fn cancel(&self, _id: &str) -> bool {
        self.0.lock().unwrap().push("cancel");
        true
    }
}

/// A transmitter that goes while a schedule is open is bad until cleared, and presses the button once. Assigning a
/// position meanwhile does not reconnect: the fake takes one connection only.
#[tokio::test]
async fn a_lost_transmitter_is_bad_presses_the_button_once_and_assigning_keeps_the_connection() {
    let r = rig().await;
    let (fake, port) = fake_shure().await;
    let button = Arc::new(Button(Mutex::default()));
    let cap: Arc<dyn relay_core::caps::AlertButtons> = Arc::clone(&button) as _;
    r.host.provide("core", relay_core::caps::ALERT_BUTTONS, Arc::new(relay_core::caps::AlertButtonsCap(cap)));
    r.host.provide("core", relay_core::caps::SCHEDULE_OPEN, Arc::new(relay_core::caps::ScheduleOpenCap(Box::new(|| true))));
    let told: Arc<Mutex<Vec<String>>> = Arc::default();
    let kept = Arc::clone(&told);
    let timeline = relay_core::timeline::Timeline(Box::new(move |e| kept.lock().unwrap().push(e.summary)));
    r.host.provide("core", relay_core::timeline::TIMELINE, Arc::new(timeline));
    r.module.start(r.host.clone(), json!({})).await.unwrap();
    let body = json!({"receivers": [{"id": "a1", "name": "Stage", "host": "127.0.0.1", "port": port, "channels": 2}], "button": "b1", "low_battery": 5});
    assert_eq!(r.put(body).await.0, StatusCode::OK);
    wait_for("the transmitter", || async { card(&r.get().await.1, "a1:1")["present"] == true }).await;
    assert_eq!(card(&r.get().await.1, "a1:2")["level"], "ok", "a channel never heard stays quiet");

    let (code, v) = r.send(Method::PUT, "/api/admin/wireless-mics/assign", Some(json!({"key": "a1:1", "position_ref": "position:pco:7/9"}))).await;
    assert_eq!((code, card(&v, "a1:1")["position"].clone(), card(&v, "a1:1")["online"].clone()), (StatusCode::OK, json!("Vocals"), json!(true)));

    fake.to_client.send(Some("< REP 1 TX_TYPE UNKN >".to_owned())).unwrap();
    wait_for("it to be lost", || async { card(&r.get().await.1, "a1:1")["level"] == "bad" }).await;
    assert_eq!(card(&r.get().await.1, "a1:1")["warnings"][0]["text"], "Transmitter lost");
    assert_eq!(r.module.health().state, HealthState::Warn);
    wait_for("the press", || async { !button.0.lock().unwrap().is_empty() }).await;
    {
        let told = told.lock().unwrap();
        assert_eq!(told.iter().filter(|s| s.contains("transmitter lost")).count(), 1, "once, in the timeline: {told:?}");
    }

    let (_, v) = r.send(Method::POST, "/api/admin/wireless-mics/clear", Some(json!({"key": "a1:1"}))).await;
    assert_eq!(card(&v, "a1:1")["level"], "ok");
    wait_for("the button off", || async { *button.0.lock().unwrap() == ["press", "cancel"] }).await;
    r.module.stop().await;
}

#[test]
fn validate_uses_the_directory_it_is_given() {
    let church = Church(Mutex::new(vec![DirItem { reference: "position:pco:1/2".into(), name: "Keys".into(), parent: String::new(), team: String::new(), missing: false }]));
    let raw = json!({"assign": {"k": {"position_ref": "position:pco:1/2", "position_name": "old"}, "none": {"position_ref": ""}, "nothing": 4}});
    let s = validate(&raw, Some(&church)).unwrap();
    assert_eq!(s["assign"], json!({"k": {"position_ref": "position:pco:1/2", "position_name": "Keys"}}), "the name is the directory's; an empty ref and a non-object are dropped");
    assert!(validate(&raw, None).is_err(), "with no directory a position cannot be checked");
    assert_eq!(validate(&json!({"receivers": "abc"}), None).unwrap_err().0, "A receiver needs an address: its IP address or name.");
    assert_eq!(validate(&json!({"receivers": [], "manual": null, "assign": {}}), None).unwrap(), clean_settings(&Value::Null), "falsy lists are skipped");
}

/// Audit test 24: a setting saved while a renamed position is being written into the assignments is kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_saves_at_once_both_stick() {
    let r = rig().await;
    r.put(json!({"manual": [{"id": "m1", "name": "Choir pack"}], "assign": {"manual:m1": {"position_ref": "position:pco:7/9"}}})).await;
    r.module.start(r.host.clone(), json!({})).await.unwrap();
    *r.church.0.lock().unwrap() = vec![DirItem { reference: "position:pco:7/9".into(), name: "Choir".into(), parent: String::new(), team: String::new(), missing: false }];
    let host = r.host.clone();
    let renaming = async move { tokio::task::spawn_blocking(move || host.announce(DIRECTORY_CHANGED, "pco")).await.is_ok() };
    assert_eq!(r.store.meanwhile("wireless_mics", |v| v["low_battery"] = json!(33), renaming).await, Some(true));
    let saved = r.saved();
    assert_eq!((&saved["low_battery"], &saved["assign"]["manual:m1"]["position_name"]), (&json!(33), &json!("Choir")), "{saved}");
    r.module.stop().await;
}

/// TEST-05: a save the store refused is never answered as saved, and changes nothing.
#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let r = rig().await;
    let before = r.store.all();
    r.store.refuse_next_write();
    let (code, said) = r.put(serde_json::json!({})).await;
    r.store.assert_refused(&before, code, &said);
    assert!(said.to_string().contains("could not be saved"), "{said}");
}

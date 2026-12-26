#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Tally Arbiter (`tests/test_tally_arbiter.py` ported): the Socket.IO frames, turning devices and bus states into cameras, the listener against a fake
//! Tally Arbiter server over a real local WebSocket, publishing into the shared tally, and the admin routes with the module on and off. Nothing is replaced:
//! the server is a real WebSocket server on loopback.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use relay_core::caps::{TallyBoard, TallyCap, TALLY};
use relay_core::future::BoxFuture;
use relay_core::testkit::Store;
use relay_core::{Authorizer, HealthState, Host, Module, SettingsStore, Shutdown};
use relay_module_tally_arbiter::listener::Timing;
use relay_module_tally_arbiter::proto::{cameras_from, decode, encode_event, Frame};
use relay_module_tally_arbiter::settings::clean_settings;
use relay_module_tally_arbiter::TallyArbiter;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt;

const A: &str = "/api/admin/tally-arbiter";

// ------------------------------------------------------------------ frames, cameras, settings
#[test]
fn frames() {
    assert_eq!(encode_event("devices", &[]), r#"42["devices"]"#);
    assert_eq!(encode_event("x", &[json!({"a": 1})]), r#"42["x",{"a":1}]"#);
    assert_eq!(decode(r#"0{"sid":"abc","pingInterval":25000}"#), Frame::Open(Some(json!({"sid": "abc", "pingInterval": 25000}))));
    assert_eq!(decode("2"), Frame::Ping);
    assert_eq!(decode("3"), Frame::Pong);
    assert_eq!(decode(r#"40{"sid":"x"}"#), Frame::Connect);
    assert_eq!(decode("41"), Frame::Close);
    assert_eq!(decode("1"), Frame::Close);
    assert_eq!(decode(r#"42["device_states",[{"busId":"b"}]]"#), Frame::Event("device_states".into(), vec![json!([{"busId": "b"}])]));
    assert_eq!(decode(r#"42/n,["x",1]"#), Frame::Event("x".into(), vec![json!(1)]));
    assert_eq!(decode("42/n"), Frame::Other, "a namespace and nothing after it");
    assert_eq!(decode("42not json"), Frame::Other);
    assert_eq!(decode(r"42[1,2]"), Frame::Other, "an event is named by text");
    assert_eq!(decode(""), Frame::Other);
}

fn buses() -> Vec<Value> {
    vec![json!({"id": "pv", "type": "preview"}), json!({"id": "pg", "type": "program"})]
}

fn on(pairs: &[(&str, &[&str])]) -> BTreeMap<String, BTreeSet<String>> {
    pairs.iter().map(|(d, bs)| ((*d).to_owned(), bs.iter().map(|b| (*b).to_owned()).collect())).collect()
}

#[test]
fn cameras() {
    let devs = vec![json!({"id": "d1", "name": "Wide"}), json!({"id": "d2", "name": "Pastor"}), json!({"id": "d3"}), json!({"name": "no id"}), json!("junk")];
    assert_eq!(
        cameras_from(&devs, &buses(), &on(&[("d1", &["pg"]), ("d2", &["pv"])])),
        vec![
            json!({"n": 1, "name": "Wide", "program": true, "preview": false}),
            json!({"n": 2, "name": "Pastor", "program": false, "preview": true}),
            json!({"n": 3, "name": "", "program": false, "preview": false}),
        ]
    );
    assert_eq!(cameras_from(&devs[..1], &buses(), &on(&[("d1", &["pg", "pv"])]))[0]["program"], json!(true), "both busses at once");
    let skipped = vec![json!({"name": "no id"}), json!({"id": "d9", "name": "Late"})];
    assert_eq!(cameras_from(&skipped, &buses(), &on(&[]))[0]["n"], json!(2), "a device without an id still takes its number");
}

#[test]
fn settings() {
    assert_eq!(clean_settings(&json!({"host": " ta.local ", "port": 4455})), json!({"host": "ta.local", "port": 4455}));
    assert_eq!(clean_settings(&json!({"host": "a/b", "port": 0})), json!({"host": "", "port": 4455}));
    assert_eq!(clean_settings(&json!({"host": "10.0.0.5", "port": true})), json!({"host": "10.0.0.5", "port": 4455}), "a bool is not a port");
    assert_eq!(clean_settings(&json!({"host": "10.0.0.5", "port": 4455.0})), json!({"host": "10.0.0.5", "port": 4455}));
    assert_eq!(clean_settings(&json!({"host": "-a", "port": 70000})), json!({"host": "", "port": 4455}));
    assert_eq!(clean_settings(&json!({"host": "a".repeat(253)}))["host"], json!("a".repeat(253)));
    assert_eq!(clean_settings(&json!({"host": "a".repeat(254)}))["host"], json!(""));
    assert_eq!(clean_settings(&json!(null)), json!({"host": "", "port": 4455}));
    assert_eq!(clean_settings(&json!({"host": "ta\u{1c}"}))["host"], json!("ta"), "Python strips the separators too");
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
            if permission == "tally_arbiter.manage" && self.refuse_manage.load(Ordering::SeqCst) {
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

/// The shared tally, as the camera screens read it.
#[derive(Default)]
struct Screens(Mutex<HashMap<String, Vec<Value>>>);

impl TallyBoard for Screens {
    fn publish(&self, source: &str, cameras: Vec<Value>) {
        self.0.lock().unwrap().insert(source.to_owned(), cameras);
    }
    fn clear(&self, source: &str) {
        self.0.lock().unwrap().remove(source);
    }
}

impl Screens {
    fn from(&self, source: &str) -> Option<Vec<Value>> {
        self.0.lock().unwrap().get(source).cloned()
    }
}

// ------------------------------------------------------------------ a fake Tally Arbiter
/// Engine.IO open, accepts the namespace, answers devices and bus_options and listener joins.
#[derive(Default)]
struct Fake {
    seen: Mutex<Vec<(String, Vec<Value>)>>,
    states: Mutex<HashMap<String, BTreeSet<&'static str>>>,
    sockets: Mutex<Vec<mpsc::UnboundedSender<String>>>,
    /// Fallen off the network: nothing more is answered, and the socket stays open.
    silent: std::sync::atomic::AtomicBool,
    /// The devices it lists now, `(id, name)`; none is the usual two.
    devices: Mutex<Option<Vec<(&'static str, &'static str)>>>,
}

fn state_for(fake: &Fake, device: &str) -> Value {
    let on = fake.states.lock().unwrap().get(device).cloned().unwrap_or_default();
    json!([{"busId": "pv", "deviceId": device, "sources": if on.contains("pv") { json!(["s"]) } else { json!([]) }},
           {"busId": "pg", "deviceId": device, "sources": if on.contains("pg") { json!(["s"]) } else { json!([]) }}])
}

async fn serve(fake: Arc<Fake>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let fake = Arc::clone(&fake);
            tokio::spawn(async move {
                let Ok(ws) = tokio_tungstenite::accept_async(tcp).await else { return };
                let (mut sink, mut stream) = ws.split();
                let (tx, mut rx) = mpsc::unbounded_channel::<String>();
                fake.sockets.lock().unwrap().push(tx);
                sink.send(Message::text(r#"0{"sid":"abc","pingInterval":25000,"pingTimeout":20000}"#)).await.ok();
                loop {
                    tokio::select! {
                        out = rx.recv() => match out {
                            Some(frame) if frame == "close" => { sink.close().await.ok(); return }
                            Some(frame) => { if sink.send(Message::text(frame)).await.is_err() { return } }
                            None => return,
                        },
                        got = stream.next() => {
                            let Some(Ok(Message::Text(t))) = got else { return };
                            match decode(t.as_str()) {
                                Frame::Connect => {
                                    sink.send(Message::text(r#"40{"sid":"xyz"}"#)).await.ok();
                                    sink.send(Message::text("2")).await.ok();
                                }
                                Frame::Pong => fake.seen.lock().unwrap().push(("pong".into(), vec![])),
                                Frame::Event(name, args) => {
                                    fake.seen.lock().unwrap().push((name.clone(), args.clone()));
                                    if fake.silent.load(std::sync::atomic::Ordering::Relaxed) {
                                        continue;
                                    }
                                    let reply = match name.as_str() {
                                        "devices" => Some(encode_event("devices", &[fake.listed()])),
                                        "bus_options" => Some(encode_event("bus_options", &[json!(buses())])),
                                        "listenerclient_connect" => Some(encode_event("device_states", &[state_for(&fake, args[0]["deviceId"].as_str().unwrap_or(""))])),
                                        _ => None,
                                    };
                                    if let Some(r) = reply {
                                        sink.send(Message::text(r)).await.ok();
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            });
        }
    });
    port
}

impl Fake {
    fn listed(&self) -> Value {
        let devices = self.devices.lock().unwrap().clone().unwrap_or_else(|| vec![("d1", "Wide"), ("d2", "Pastor")]);
        devices.iter().map(|(id, name)| json!({"id": id, "name": name})).collect()
    }
    fn list(&self, devices: &[(&'static str, &'static str)]) {
        *self.devices.lock().unwrap() = Some(devices.to_vec());
    }
    fn push(&self, device: &str) {
        let frame = encode_event("device_states", &[state_for(self, device)]);
        for s in self.sockets.lock().unwrap().iter() {
            s.send(frame.clone()).ok();
        }
    }
    fn hang_up(&self) {
        for s in self.sockets.lock().unwrap().drain(..) {
            s.send("close".into()).ok();
        }
    }
    fn joined(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.seen.lock().unwrap().iter().filter(|(n, _)| n == "listenerclient_connect").map(|(_, a)| a[0]["deviceId"].as_str().unwrap().to_owned()).collect();
        ids.sort();
        ids
    }
}

// ------------------------------------------------------------------ the rig
struct Rig {
    module: Arc<TallyArbiter>,
    host: Host,
    store: Arc<Store>,
    screens: Arc<Screens>,
    board: Arc<Board>,
}

fn fast() -> Timing {
    Timing { refresh: Duration::from_millis(200), quiet: Duration::from_secs(4), answer: Duration::from_secs(1), backoff: vec![Duration::from_millis(60)], open: Duration::from_secs(2), poll: Duration::from_millis(20) }
}

fn rig(timing: Timing) -> Rig {
    let store = Arc::new(Store::default());
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    let screens = Arc::new(Screens::default());
    host.provide("core", TALLY, Arc::new(TallyCap(std::sync::Arc::clone(&screens) as _)));
    let module = Arc::new(TallyArbiter::new().with_timing(timing));
    module.attach(&host);
    Rig { module, host, store, screens, board }
}

impl Rig {
    fn address(&self, port: u16) {
        self.store.replace("tally_arbiter", &json!({"host": "127.0.0.1", "port": port})).unwrap();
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

fn flags(cams: &[Value]) -> Vec<(bool, bool)> {
    cams.iter().map(|c| (c["program"] == json!(true), c["preview"] == json!(true))).collect()
}

// ------------------------------------------------------------------ tests
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_stops_answering_leaves_no_tally_lit() {
    let fake = Arc::new(Fake::default());
    fake.states.lock().unwrap().insert("d1".into(), BTreeSet::from(["pg"]));
    let port = serve(Arc::clone(&fake)).await;
    let r = rig(fast());
    r.address(port);
    r.start().await;
    assert!(until(4.0, || r.screens.from("tally_arbiter").is_some_and(|c| c.len() == 2)).await);
    fake.silent.store(true, std::sync::atomic::Ordering::Relaxed);
    // Sooner than the four seconds of quiet that would otherwise end it.
    assert!(until(3.0, || r.screens.from("tally_arbiter").is_none()).await, "the last tally is cleared");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn follows_a_server_and_publishes_into_the_tally() {
    let fake = Arc::new(Fake::default());
    fake.states.lock().unwrap().insert("d1".into(), BTreeSet::from(["pg"]));
    let port = serve(Arc::clone(&fake)).await;
    let r = rig(fast());
    r.address(port);
    r.start().await;

    assert!(until(4.0, || r.state()["connected"] == json!(true)).await, "the listener connects");
    assert!(until(4.0, || fake.seen.lock().unwrap().iter().any(|(n, _)| n == "pong")).await, "it answers a ping");
    assert!(until(4.0, || r.screens.from("tally_arbiter").is_some_and(|c| c.len() == 2 && c[0]["program"] == json!(true))).await, "the cameras reach the tally");
    let cams = r.screens.from("tally_arbiter").unwrap();
    assert_eq!(cams.iter().map(|c| c["name"].clone()).collect::<Vec<_>>(), vec![json!("Wide"), json!("Pastor")]);
    assert_eq!(flags(&cams), vec![(true, false), (false, false)]);
    assert_eq!(fake.joined(), vec!["d1", "d2"], "it joined each device as a listener");
    let joins: Vec<Value> = fake.seen.lock().unwrap().iter().filter(|(n, _)| n == "listenerclient_connect").map(|(_, a)| a[0].clone()).collect();
    assert!(joins.iter().all(|j| j["canBeFlashed"] == json!(false) && j["canBeReassigned"] == json!(false) && j["listenerType"] == json!("relay")), "one that cannot be flashed or reassigned");
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Ok, "Connected, 2 cameras"), "the health sentence counts the cameras");
    assert!(r.module.has_test());
    assert_eq!(r.module.test().await, json!({"ok": true, "detail": "Connected."}));

    // its network port moved: it connects again by itself
    let connections = |f: &Fake| f.seen.lock().unwrap().iter().filter(|(n, _)| n == "listenerclient_connect").count();
    let before = connections(&fake);
    r.module.network_changed();
    assert!(until(4.0, || connections(&fake) >= before + 2).await, "a changed route reconnects and joins again");
    assert!(until(4.0, || r.state()["connected"] == json!(true)).await);

    // a change from the server
    {
        let mut s = fake.states.lock().unwrap();
        s.insert("d1".into(), BTreeSet::new());
        s.insert("d2".into(), BTreeSet::from(["pg"]));
    }
    fake.push("d1");
    fake.push("d2");
    assert!(until(4.0, || r.screens.from("tally_arbiter").is_some_and(|c| flags(&c) == vec![(false, false), (true, false)])).await, "a tally change arrives");

    // the connection drops: it says so, forgets the cameras, and comes back
    fake.hang_up();
    assert!(until(4.0, || r.screens.from("tally_arbiter").is_none()).await, "a dropped server leaves nothing on the screens");
    assert_eq!(r.state()["cameras"], json!([]));
    assert!(until(4.0, || r.screens.from("tally_arbiter").is_some_and(|c| c.len() == 2)).await, "it reconnects");

    // the server asks again for the devices on its own
    let asked = |fake: &Fake| fake.seen.lock().unwrap().iter().filter(|(n, _)| n == "devices").count();
    let before = asked(&fake);
    assert!(until(4.0, || asked(&fake) > before + 1).await, "it refreshes the devices and bus options");

    r.module.stop().await;
    assert!(r.screens.from("tally_arbiter").is_none(), "off leaves nothing on the screens");
    assert_eq!(r.state()["connected"], json!(false));
}

/// What each number shows on the camera screens: `(number, name, program, preview)`.
type Shown = Vec<(u64, String, bool, bool)>;

impl Rig {
    fn shown(&self) -> Shown {
        self.screens.from("tally_arbiter").unwrap_or_default().iter().map(|c| (c["n"].as_u64().unwrap(), c["name"].as_str().unwrap().to_owned(), c["program"] == true, c["preview"] == true)).collect()
    }
    async fn shows(&self, step: &str, want: &[(u64, &str, bool, bool)]) {
        let want: Shown = want.iter().map(|(n, name, pg, pv)| (*n, (*name).to_owned(), *pg, *pv)).collect();
        assert!(until(4.0, || self.shown() == want).await, "{step}: {:?}", self.shown());
    }
    async fn pin(&self, n: u64, device: &str) -> (StatusCode, Value) {
        self.send(Method::PUT, &format!("{A}/pins"), Some(json!({"n": n, "device": device}))).await
    }
}

/// B is on program and A on preview throughout.
async fn a_and_b() -> (Arc<Fake>, Rig) {
    let fake = Arc::new(Fake::default());
    fake.states.lock().unwrap().extend([("a".to_owned(), BTreeSet::from(["pv"])), ("b".to_owned(), BTreeSet::from(["pg"]))]);
    fake.list(&[("b", "B")]);
    let port = serve(Arc::clone(&fake)).await;
    let r = rig(fast());
    r.address(port);
    r.start().await;
    r.shows("only B", &[(1, "B", true, false)]).await;
    (fake, r)
}

/// #1226: a number is a place in Tally Arbiter's list, so the link for camera 1 moves from B to A and back.
#[tokio::test(flavor = "multi_thread")]
async fn an_unpinned_number_follows_the_list() {
    let (fake, r) = a_and_b().await;
    fake.list(&[("a", "A"), ("b", "B")]);
    r.shows("A put in ahead of B", &[(1, "A", false, true), (2, "B", true, false)]).await;
    fake.list(&[("b", "B"), ("a", "A")]);
    r.shows("the order reversed", &[(1, "B", true, false), (2, "A", false, true)]).await;
    fake.hang_up();
    assert!(until(4.0, || r.screens.from("tally_arbiter").is_none()).await);
    r.shows("reconnected", &[(1, "B", true, false), (2, "A", false, true)]).await;
    fake.list(&[("a", "A")]);
    r.shows("B removed", &[(1, "A", false, true)]).await;
    assert_eq!(r.store.read("tally_arbiter").unwrap().get("pins"), None, "nothing is stored for numbers nobody pinned");
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_number_shows_its_device_or_nothing() {
    let (fake, r) = a_and_b().await;
    let (status, state) = r.pin(1, "b").await;
    assert_eq!((status, &state["pins"]), (StatusCode::OK, &json!([{"n": 1, "device": "b", "name": "B", "available": true}])));

    fake.list(&[("a", "A"), ("b", "B")]);
    // Number 2 is not pinned, so it is still the second place.
    r.shows("A put in ahead of B", &[(1, "B", true, false), (2, "B", true, false)]).await;
    fake.list(&[("b", "B"), ("a", "A")]);
    r.shows("the order reversed", &[(1, "B", true, false), (2, "A", false, true)]).await;
    fake.hang_up();
    assert!(until(4.0, || r.screens.from("tally_arbiter").is_none()).await);
    r.shows("reconnected", &[(1, "B", true, false), (2, "A", false, true)]).await;

    // Gone, with another device of the same name in its place: number 1 is nobody's.
    fake.list(&[("other", "B"), ("a", "A")]);
    r.shows("B removed", &[(2, "A", false, true)]).await;
    assert_eq!(r.state()["pins"], json!([{"n": 1, "device": "b", "name": "B", "available": false}]));
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Warn, "Connected, but the device pinned to camera 1 is not listed"));

    // An admin gives the number to another device, and later lets it follow the list again.
    assert_eq!(r.pin(1, "b").await, (StatusCode::BAD_REQUEST, json!({"error": "Tally Arbiter does not list that device now."})));
    assert_eq!(r.pin(1, "a").await.0, StatusCode::OK);
    r.shows("remapped", &[(1, "A", false, true), (2, "A", false, true)]).await;
    assert_eq!(r.pin(1, "").await.1["pins"], json!([]));
    r.shows("unpinned", &[(1, "B", false, false), (2, "A", false, true)]).await;
    assert_eq!(r.module.health().state, HealthState::Ok);
    let pins: Vec<String> = r.board.notes.lock().unwrap().iter().filter(|n| n.0 == "tally_arbiter.pin").map(|n| n.1.clone()).collect();
    assert_eq!(pins, ["Camera 1: B", "Camera 1: A", "Camera 1"]);
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pins_are_an_admins_and_outlive_the_connection_and_a_changed_address() {
    let (fake, r) = a_and_b().await;
    r.board.refuse_manage.store(true, Ordering::SeqCst);
    assert_eq!(r.pin(1, "b").await.0, StatusCode::FORBIDDEN);
    r.board.refuse_manage.store(false, Ordering::SeqCst);
    for bad in [json!({"n": 0, "device": "b"}), json!({"n": 65, "device": "b"}), json!({"device": "b"}), json!({"n": 1})] {
        assert_eq!(r.send(Method::PUT, &format!("{A}/pins"), Some(bad.clone())).await.0, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(r.pin(7, "b").await.0, StatusCode::OK);
    r.shows("a number past the end of the list", &[(1, "B", true, false), (7, "B", true, false)]).await;

    let (_, off) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"host": "127.0.0.1", "port": 1}))).await;
    assert_eq!(off["pins"], json!([{"n": 7, "device": "b", "name": "B", "available": null}]), "kept, and not called missing while nothing is known");
    drop(fake);
    r.module.stop().await;
}

#[test]
fn stored_pins_are_cleaned() {
    let raw = json!({"host": "10.0.0.5", "port": 4455, "pins": [{"n": 3, "device": "c", "name": 5}, {"n": 1, "device": "a", "name": "A"}, {"n": 1, "device": "b"}, {"n": 99, "device": "x"}, {"n": 2, "device": ""}, "junk"]});
    let clean = clean_settings(&raw);
    assert_eq!(clean["pins"], json!([{"n": 1, "device": "a", "name": "A"}, {"n": 3, "device": "c", "name": ""}]));
    assert_eq!(clean_settings(&clean), clean);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_is_not_there_is_a_sentence() {
    let r = rig(fast());
    r.address(1);
    r.start().await;
    assert!(until(4.0, || r.state()["error"] == json!("Could not reach Tally Arbiter")).await);
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Error, "Could not reach Tally Arbiter"));
    assert_eq!(r.module.test().await, json!({"ok": false, "detail": "Could not reach Tally Arbiter"}));
    r.module.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_admin_routes() {
    let r = rig(fast());
    r.start().await;
    let (status, state) = r.send(Method::GET, A, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state, json!({"host": "", "port": 4455, "configured": false, "connected": false, "error": "", "cameras": [], "pins": [], "devices": []}));
    let h = r.module.health();
    assert_eq!((h.state, h.detail.as_ref()), (HealthState::Warn, "Not set up: enter Tally Arbiter's address"));
    assert_eq!(r.module.test().await, json!({"ok": false, "detail": "Enter Tally Arbiter's address first."}));

    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"host": "a b/c"}))).await, (StatusCode::BAD_REQUEST, json!({"error": "That is not an address: use the computer's IP address or name."})));
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"host": 5}))).await, (StatusCode::BAD_REQUEST, json!({"error": "Enter Tally Arbiter's address."})));
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!([1]))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(r.store.read("tally_arbiter"), None, "a refused address saves nothing");

    r.board.refuse_manage.store(true, Ordering::SeqCst);
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"host": "10.0.0.5"}))).await.0, StatusCode::FORBIDDEN, "a viewer cannot change the address");
    assert_eq!(r.send(Method::GET, A, None).await.0, StatusCode::OK, "a viewer can look");
    r.board.refuse_manage.store(false, Ordering::SeqCst);

    let fake = Arc::new(Fake::default());
    let port = serve(Arc::clone(&fake)).await;
    let (status, saved) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"host": " 127.0.0.1 ", "port": port}))).await;
    assert_eq!((status, saved["host"].clone(), saved["port"].clone(), saved["configured"].clone()), (StatusCode::OK, json!("127.0.0.1"), json!(port), json!(true)));
    assert_eq!(r.store.read("tally_arbiter"), Some(json!({"host": "127.0.0.1", "port": port})));
    assert!(until(4.0, || r.state()["connected"] == json!(true)).await, "saving connects to the new address");
    assert!(until(4.0, || r.state()["cameras"].as_array().is_some_and(|c| c.len() == 2)).await);

    let (_, cleared) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"host": "", "port": "x"}))).await;
    assert_eq!((cleared["host"].clone(), cleared["port"].clone(), cleared["connected"].clone()), (json!(""), json!(4455), json!(false)), "an empty address switches it off");
    assert!(r.screens.from("tally_arbiter").is_none());
    let notes = r.board.notes.lock().unwrap().clone();
    assert_eq!(notes, vec![("tally_arbiter.settings".to_owned(), "127.0.0.1".to_owned()), ("tally_arbiter.settings".to_owned(), "(none)".to_owned())]);

    // switched off: nothing runs, nothing is left on the screens
    r.screens.publish("tally_arbiter", vec![json!({"n": 1})]);
    r.module.stop().await;
    assert!(r.screens.from("tally_arbiter").is_none());
}

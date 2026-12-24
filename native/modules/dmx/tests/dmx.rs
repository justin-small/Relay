#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Art-Net and sACN (#934): real packets on loopback reach a watched universe, a captured look is sent back out and released, a silent universe
//! presses the alert during a service, and the routes answer with the module's permissions. Nothing is replaced.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::caps::{AlertButtons, AlertButtonsCap, ScheduleOpenCap, ALERT_BUTTONS, SCHEDULE_OPEN};
use relay_core::future::BoxFuture;
use relay_core::testkit::Store;
use relay_core::{Authorizer, HealthState, Host, Module, Shutdown};
use relay_module_dmx::monitor::{Watch, LOSS_HOLD, SOURCE_TIMEOUT};
use relay_module_dmx::packet::{art_poll, artnet, parse_poll_reply, parse_sacn, sacn, Frame, Sender, ARTNET_PORT, SACN_PORT, SLOTS};
use relay_module_dmx::Dmx;
use serde_json::{json, Value};
use tokio::net::UdpSocket;
use tower::ServiceExt;

const A: &str = "/api/admin/dmx";

fn at(first: u8) -> Box<[u8; SLOTS]> {
    let mut l = Box::new([0u8; SLOTS]);
    l[0] = first;
    l
}

fn frame(first: u8, priority: u8, cid: u8) -> Frame {
    Frame { universe: 1, levels: at(first), priority, name: String::new(), cid: [cid; 16], terminated: false }
}

#[test]
fn sources_merge_by_priority_and_are_lost_after_the_timeout() {
    let (mut w, t) = (Watch::default(), Instant::now());
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    assert_eq!(w.state(t), "waiting");
    w.packet(ip, frame(10, 100, 1), t);
    assert_eq!((w.state(t), w.merged(t).unwrap()[0]), ("ok", 10));
    w.packet(ip, frame(20, 100, 2), t);
    assert_eq!((w.state(t), w.merged(t).unwrap()[0]), ("conflict", 20), "equals merge highest-takes-precedence");
    w.packet(ip, frame(5, 150, 3), t);
    assert_eq!((w.state(t), w.merged(t).unwrap()[0]), ("ok", 5), "the higher priority wins, even at a lower level");
    let later = t + SOURCE_TIMEOUT;
    assert_eq!((w.state(later), w.merged(later).is_none(), w.gone(later)), ("lost", true, false));
    assert!(w.gone(t + LOSS_HOLD));
    let mut end = frame(0, 100, 1);
    end.terminated = true;
    w.packet(ip, frame(10, 100, 1), later);
    w.packet(ip, end, later);
    assert_eq!(w.state(later), "lost", "a source that says it stopped is gone at once");
}

#[derive(Default)]
struct Gate {
    viewer: AtomicBool,
}

impl Authorizer for Gate {
    fn require<'a>(&'a self, _r: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            if permission != "dmx.view" && self.viewer.load(Ordering::SeqCst) {
                let mut r = Response::new(Body::empty());
                *r.status_mut() = StatusCode::FORBIDDEN;
                return Err(r);
            }
            Ok(())
        })
    }
    fn note<'a>(&'a self, _r: &'a Parts, _a: &'a str, _s: &'a str, _t: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
    fn record<'a>(&'a self, _a: &'a str, _s: &'a str, _t: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

#[derive(Default)]
struct Buttons(Mutex<Vec<String>>);

impl AlertButtons for Buttons {
    fn buttons(&self) -> Vec<(String, String)> {
        vec![("dmx-alert".to_owned(), "Lighting".to_owned())]
    }
    fn exists(&self, _id: &str) -> bool {
        true
    }
    fn is_on(&self, _id: &str) -> bool {
        false
    }
    fn press(&self, id: &str, _sender: &str) -> bool {
        self.0.lock().unwrap().push(format!("press {id}"));
        true
    }
    fn cancel(&self, id: &str) -> bool {
        self.0.lock().unwrap().push(format!("cancel {id}"));
        true
    }
}

struct Rig {
    module: Dmx,
    gate: Arc<Gate>,
    buttons: Arc<Buttons>,
    store: Arc<Store>,
}

impl Rig {
    async fn start() -> Self {
        let gate = Arc::new(Gate::default());
        let buttons = Arc::new(Buttons::default());
        let store = Arc::new(Store::default());
        let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
        host.set_authorizer(Arc::<Gate>::clone(&gate));
        host.provide("core", ALERT_BUTTONS, Arc::new(AlertButtonsCap(Arc::<Buttons>::clone(&buttons))));
        host.provide("core", SCHEDULE_OPEN, Arc::new(ScheduleOpenCap(Box::new(|| true))));
        let module = Dmx::new();
        module.attach(&host);
        module.start(host, json!({})).await.unwrap();
        Self { module, gate, buttons, store }
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let req = Request::builder().method(method).uri(path).body(Body::from(body.to_string())).unwrap();
        let res = self.module.routes().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
}

/// Send `packet` until the page's first universe satisfies `done`.
async fn until(rig: &Rig, from: &UdpSocket, port: u16, packet: &[u8], done: impl Fn(&Value) -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            from.send_to(packet, ("127.0.0.1", port)).await.unwrap();
            let (_, s) = rig.call(Method::GET, A, Value::Null).await;
            if done(&s["universes"][0]) {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the universe was heard");
}

/// The next sACN packet `rx` hears that `want` accepts.
async fn next(rx: &UdpSocket, want: impl Fn(&Frame) -> bool) -> Frame {
    let mut buf = [0u8; 700];
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (n, _) = rx.recv_from(&mut buf).await.unwrap();
            if let Some(f) = parse_sacn(&buf[..n]).filter(|f| want(f)) {
                return f;
            }
        }
    })
    .await
    .expect("a packet arrived")
}

/// Both protocols use their fixed ports, so each has one test: capture, recall to loopback, release, alert, stop.
#[tokio::test(flavor = "multi_thread")]
async fn a_look_is_captured_sent_back_and_released() {
    let rig = Rig::start().await;
    let universe = json!({"proto": "sacn", "universe": 7, "name": "Stage", "alert": true});
    let (code, s) = rig.call(Method::PUT, &format!("{A}/settings"), json!({"universes": [universe], "send_to": "127.0.0.1", "alert_button": "dmx-alert"})).await;
    assert_eq!((code, s["universes"][0]["state"].clone()), (StatusCode::OK, json!("waiting")), "{s}");
    assert_eq!(rig.call(Method::POST, &format!("{A}/snapshots"), json!({"name": "Full"})).await.0, StatusCode::BAD_REQUEST, "nothing to capture yet");

    let console = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let from = Sender { cid: &[9; 16], name: "Console", priority: 100 };
    let packet = sacn(&from, 7, 1, &at(200), false);
    until(&rig, &console, SACN_PORT, &packet, |u| u["state"] == "ok" && u["active"] == 1).await;
    let (code, made) = rig.call(Method::POST, &format!("{A}/snapshots"), json!({"name": "Full"})).await;
    assert_eq!(code, StatusCode::OK, "{made}");
    let id = made["id"].as_str().unwrap().to_owned();
    assert_eq!(rig.call(Method::PUT, &format!("{A}/settings"), json!({"house": id})).await.0, StatusCode::OK);
    // TEST-05: a look that cannot be written is neither captured nor deleted.
    for (method, uri, body) in [(Method::POST, format!("{A}/snapshots"), json!({"name": "Half"})), (Method::DELETE, format!("{A}/snapshots/{id}"), Value::Null)] {
        let before = rig.store.all();
        rig.store.refuse_next_write();
        let (code, said) = rig.call(method, &uri, body).await;
        rig.store.assert_refused(&before, code, &said);
        assert!(said.to_string().contains("The settings could not be saved."), "{uri}: {said}");
    }

    assert_eq!(rig.call(Method::POST, &format!("{A}/recall"), json!({"what": "house"})).await.0, StatusCode::BAD_REQUEST, "unconfirmed");
    rig.gate.viewer.store(true, Ordering::SeqCst);
    assert_eq!(rig.call(Method::POST, &format!("{A}/recall"), json!({"what": "house", "confirm": true})).await.0, StatusCode::FORBIDDEN);
    rig.gate.viewer.store(false, Ordering::SeqCst);

    // A receiver on loopback hears what Relay sends. Restart so that it, not Relay's listener, holds the port's unicast traffic.
    let service = Arc::clone(&rig.module.ctx().unwrap().service);
    service.stop().await;
    let node = UdpSocket::bind(("127.0.0.1", SACN_PORT)).await.unwrap();
    service.start();
    let (code, s) = rig.call(Method::POST, &format!("{A}/recall"), json!({"what": "house", "confirm": true})).await;
    assert_eq!((code, s["sending"]["name"].clone()), (StatusCode::OK, json!("House lights")), "{s}");
    let f = next(&node, |_| true).await;
    assert_eq!((f.universe, f.levels[0], f.priority, f.name.as_str(), f.terminated), (7, 200, 150, "Relay", false));
    // Linux will not let the listener share the port with `node`, so its health says that instead of "sending".
    #[cfg(not(target_os = "linux"))]
    assert_eq!(rig.module.health().state, HealthState::Warn);
    // A change of look never ends a stream both looks send: the console must not get the lights back in between.
    assert_eq!(rig.call(Method::POST, &format!("{A}/recall"), json!({"what": "blackout", "confirm": true})).await.0, StatusCode::OK);
    let first = next(&node, |f| f.levels[0] == 0 || f.terminated).await;
    assert!(!first.terminated, "no end packet between the two looks");
    assert_eq!(rig.call(Method::POST, &format!("{A}/release"), Value::Null).await.1["sending"], Value::Null);
    assert!(next(&node, |f| f.terminated).await.terminated, "the stream is ended, not just dropped");

    service.check(Instant::now() + LOSS_HOLD);
    assert!(rig.buttons.0.lock().unwrap().is_empty(), "nothing heard since the restart, so nothing has stopped");
    drop(node);
    // Again, for a listener that could not open while `node` held the port.
    service.stop().await;
    service.start();
    until(&rig, &console, SACN_PORT, &packet, |u| u["state"] == "ok").await;
    service.check(Instant::now() + LOSS_HOLD);
    service.check(Instant::now() + LOSS_HOLD);
    assert_eq!(*rig.buttons.0.lock().unwrap(), ["press dmx-alert"], "pressed once");
    service.check(Instant::now());
    assert_eq!(rig.buttons.0.lock().unwrap().last().unwrap(), "cancel dmx-alert");

    rig.module.stop().await;
    assert!(UdpSocket::bind(("0.0.0.0", SACN_PORT)).await.is_ok(), "stopping releases the port");
    assert_eq!(rig.module.health().detail, "Not set up: add a universe to watch");
}

/// An `ArtPollReply` as an ENTTEC-style node sends it: two output ports, at Art-Net universes `first` and `first + 1`.
fn reply(first: u8) -> Vec<u8> {
    let mut p = vec![0u8; 239];
    p[..8].copy_from_slice(b"Art-Net\0");
    p[8..10].copy_from_slice(&[0x00, 0x21]);
    p[10..14].copy_from_slice(&[10, 10, 251, 102]);
    p[14..16].copy_from_slice(&ARTNET_PORT.to_le_bytes());
    p[16..18].copy_from_slice(&[1, 5]);
    p[26..34].copy_from_slice(b"Mainsanc");
    p[44..49].copy_from_slice(b"ODE 3");
    p[172..174].copy_from_slice(&[0, 2]);
    p[174..176].copy_from_slice(&[0x80, 0x80]);
    p[190..192].copy_from_slice(&[first, first + 1]);
    p[201..207].copy_from_slice(&[0xd0, 0x9f, 0xd9, 0x90, 0x60, 0xd8]);
    p
}

#[test]
fn a_poll_reply_says_what_the_node_is_and_what_it_outputs() {
    let node = parse_poll_reply(&reply(0)).unwrap();
    assert_eq!((node.name.as_str(), node.long_name.as_str(), node.ip, node.firmware), ("Mainsanc", "ODE 3", Ipv4Addr::new(10, 10, 251, 102), 0x0105));
    assert_eq!((node.outputs, node.inputs, node.mac), (vec![0, 1], vec![], [0xd0, 0x9f, 0xd9, 0x90, 0x60, 0xd8]));
    let mut addressed = reply(0x12);
    addressed[18..20].copy_from_slice(&[2, 0x03]);
    assert_eq!(parse_poll_reply(&addressed).unwrap().outputs, vec![0x0232, 0x0233], "net, sub-net and port make the universe");
    assert!(parse_poll_reply(&reply(0)[..200]).is_none(), "a short reply is refused");
    assert!(parse_poll_reply(&artnet(1, 1, &at(1))).is_none(), "data is not a reply");
    assert_eq!(art_poll(), b"Art-Net\0\x00\x20\x00\x0e\x00\x00");
}

#[tokio::test(flavor = "multi_thread")]
async fn art_net_is_heard() {
    let rig = Rig::start().await;
    rig.call(Method::PUT, &format!("{A}/settings"), json!({"universes": [{"proto": "artnet", "universe": 3}]})).await;
    let console = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    until(&rig, &console, ARTNET_PORT, &artnet(3, 1, &at(90)), |u| u["levels"].as_str().is_some_and(|l| l.starts_with("5a"))).await;
    assert_eq!(rig.call(Method::PUT, &format!("{A}/settings"), json!({"universes": [{"proto": "artnet", "universe": 40000}]})).await.0, StatusCode::BAD_REQUEST);

    // The same port, so the same test: a node answers the poll, and the universe it outputs shows which node sends it.
    for bad in [json!(["nope"]), json!("10.0.0.1"), json!((0..17).map(|n| format!("10.0.0.{n}")).collect::<Vec<_>>())] {
        assert_eq!(rig.call(Method::PUT, &format!("{A}/settings"), json!({"poll_targets": bad})).await.0, StatusCode::BAD_REQUEST, "{bad}");
    }
    let (code, s) = rig.call(Method::PUT, &format!("{A}/settings"), json!({"poll_targets": ["127.0.0.1", " 127.0.0.1"]})).await;
    assert_eq!((code, s["poll_targets"].clone()), (StatusCode::OK, json!(["127.0.0.1"])), "{s}");
    let node = reply(3);
    let answering = tokio::spawn(async move {
        loop {
            console.send_to(&node, ("127.0.0.1", ARTNET_PORT)).await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await; // allow-sleep: a node answers every so often, for as long as the poll waits
        }
    });
    rig.gate.viewer.store(true, Ordering::SeqCst);
    assert_eq!(rig.call(Method::POST, &format!("{A}/discover"), Value::Null).await.0, StatusCode::FORBIDDEN, "polling the network is for managers");
    rig.gate.viewer.store(false, Ordering::SeqCst);
    let (code, s) = rig.call(Method::POST, &format!("{A}/discover"), Value::Null).await;
    answering.abort();
    assert_eq!(code, StatusCode::OK, "{s}");
    // The poll is also broadcast, so on a lighting network real nodes answer too: look for this one.
    let found = s["nodes"].as_array().unwrap().iter().find(|n| n["ip"] == "10.10.251.102").unwrap_or_else(|| panic!("the node was not listed: {s}"));
    assert_eq!((&found["name"], &found["outputs"], &found["mac"], &found["firmware"], &s["polling"]), (&json!("Mainsanc"), &json!([3, 4]), &json!("d0:9f:d9:90:60:d8"), &json!("1.5"), &json!(false)));
    assert!(s["universes"][0]["outputs"].as_array().unwrap().contains(&json!("Mainsanc")), "the watched universe names the node that outputs it: {s}");
    rig.module.stop().await;
    let (_, s) = rig.call(Method::GET, A, Value::Null).await;
    assert_eq!(s["nodes"], json!([]), "stopping forgets the nodes");
}

/// TEST-05: a save the store refused is never answered as saved, and changes nothing.
#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let r = Rig::start().await;
    let before = r.store.all();
    r.store.refuse_next_write();
    let (code, said) = r.call(Method::PUT, "/api/admin/dmx/settings", serde_json::json!({})).await;
    r.store.assert_refused(&before, code, &said);
    assert!(said.to_string().contains("could not be saved"), "{said}");
}

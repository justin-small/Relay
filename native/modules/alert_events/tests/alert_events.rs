#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Alert events out (`tests/test_alert_events.py` ported): the OSC packet, the webhook body, the settings, the listener the module adds to the alerts, the
//! Companion state read, and the module on and off. The webhook goes to a real HTTP server on loopback and OSC to a real UDP socket; nothing is replaced.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::caps::{AlertEvents, AlertEventsCap, ALERT_EVENTS};
use relay_core::future::BoxFuture;
use relay_core::testkit::Store;
use relay_core::{Authorizer, Host, Module, SettingsStore, Shutdown};
use relay_module_alert_events::events::{self, osc_for, osc_message, Arg};
use relay_module_alert_events::AlertEvents as Events;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tower::ServiceExt;

const A: &str = "/api/admin/alert-events";

type Listen = Box<dyn Fn(&Value) + Send + Sync>;
/// A request a webhook received: its head and its body.
type Request1 = (String, Vec<u8>);

// ------------------------------------------------------------------ what the module is given
#[derive(Default)]
struct Alerts {
    listeners: Mutex<Vec<(String, Listen)>>,
    rows: Mutex<Vec<Value>>,
}

impl Alerts {
    fn say(&self, event: &Value) {
        for (_, f) in self.listeners.lock().unwrap().iter() {
            f(event);
        }
    }
    fn heard(&self) -> usize {
        self.listeners.lock().unwrap().len()
    }
}

impl AlertEvents for Alerts {
    fn listen(&self, name: &str, f: Listen) {
        let mut l = self.listeners.lock().unwrap();
        l.retain(|(n, _)| n != name);
        l.push((name.to_owned(), f));
    }
    fn unlisten(&self, name: &str) {
        self.listeners.lock().unwrap().retain(|(n, _)| n != name);
    }
    fn buttons(&self) -> Vec<Value> {
        self.rows.lock().unwrap().clone()
    }
}

#[derive(Default)]
struct Board {
    notes: Mutex<Vec<String>>,
    refuse_manage: AtomicBool,
}

impl Authorizer for Board {
    fn require<'a>(&'a self, _r: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            if permission == "alert_events.manage" && self.refuse_manage.load(Ordering::SeqCst) {
                let mut r = Response::new(Body::empty());
                *r.status_mut() = StatusCode::FORBIDDEN;
                return Err(r);
            }
            Ok(())
        })
    }
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, _s: &'a str, _t: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.notes.lock().unwrap_or_else(PoisonError::into_inner).push(action.to_owned()) })
    }
    fn record<'a>(&'a self, _a: &'a str, _s: &'a str, _t: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

struct Rig {
    module: Arc<Events>,
    host: Host,
    store: Arc<Store>,
    alerts: Arc<Alerts>,
    board: Arc<Board>,
}

fn rig() -> Rig {
    let store = Arc::new(Store::default());
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    let alerts = Arc::new(Alerts::default());
    host.provide("core", ALERT_EVENTS, Arc::new(AlertEventsCap(std::sync::Arc::clone(&alerts) as _)));
    let module = Arc::new(Events::new().with_timeout(Duration::from_millis(800)));
    module.attach(&host);
    Rig { module, host, store, alerts, board }
}

impl Rig {
    async fn start(&self) {
        self.module.start(self.host.clone(), json!({})).await.expect("start");
    }
    async fn stop(&self) {
        self.module.stop().await;
    }
    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let req = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("host", "relay.local:8443").body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        let res = self.module.routes().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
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

/// A webhook receiver on loopback: answers `status`, keeps every request's body and headers.
struct Hook {
    port: u16,
    got: Arc<Mutex<Vec<Request1>>>,
}

async fn hook(status: u16) -> Hook {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let got: Arc<Mutex<Vec<Request1>>> = Arc::default();
    let keep = Arc::clone(&got);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let keep = Arc::clone(&keep);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let Ok(n) = s.read(&mut chunk).await else { return };
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..end]).into_owned();
                        let want: usize = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse().ok())).unwrap_or(0);
                        if buf.len() >= end + 4 + want {
                            keep.lock().unwrap().push((head, buf[end + 4..end + 4 + want].to_vec()));
                            let _ = s.write_all(format!("HTTP/1.1 {status} X\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").as_bytes()).await;
                            return;
                        }
                    }
                }
            });
        }
    });
    Hook { port, got }
}

async fn osc_socket() -> (UdpSocket, u16) {
    let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let port = s.local_addr().unwrap().port();
    (s, port)
}

async fn recv(s: &UdpSocket) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; 2048];
    let (n, _): (usize, SocketAddr) = tokio::time::timeout(Duration::from_secs(3), s.recv_from(&mut buf)).await.ok()?.ok()?;
    buf.truncate(n);
    Some(buf)
}

// ------------------------------------------------------------------ pure
#[test]
fn an_osc_message_pads_to_four_bytes_and_tags_its_arguments() {
    let msg = osc_message("/a", &[Arg::from("hi"), Arg::Int(3), Arg::Float(1.5)]);
    let mut want = b"/a\0\0,sif\0\0\0\0hi\0\0".to_vec();
    want.extend_from_slice(&3i32.to_be_bytes());
    want.extend_from_slice(&1.5f32.to_be_bytes());
    assert_eq!(msg, want);
    let addresses: Vec<Vec<u8>> = events::EVENTS.iter().map(|e| osc_for(&json!({"event": e})).split(|b| *b == 0).next().unwrap().to_vec()).collect();
    assert_eq!(addresses, [b"/relay/alert/sent".to_vec(), b"/relay/alert/acknowledged".to_vec(), b"/relay/alert/ended".to_vec(), b"/relay/message/sent".to_vec()], "each event has its own address");
    assert_eq!(
        osc_for(&json!({"event": "alert.acknowledged", "button": "FOH", "seen_on": "Booth", "reply": "On my way"})),
        osc_message("/relay/alert/acknowledged", &[Arg::from("FOH"), Arg::from("Booth"), Arg::from("On my way")]),
        "an acknowledge carries button, where and reply"
    );
    assert_eq!(osc_for(&json!({"event": "test", "from": "Relay"})), osc_message("/relay/test", &[Arg::from("Relay")]), "anything else is the test message");
}

#[test]
fn settings_default_off_and_a_hand_edit_is_cleaned() {
    assert_eq!(events::defaults(), json!({"webhook": {"enabled": false, "url": ""}, "osc": {"enabled": false, "host": "", "port": 8000}}));
    assert_eq!(
        events::clean_stored(&json!({"webhook": {"enabled": true, "url": "ftp://x"}, "osc": {"enabled": true, "host": " ", "port": 99999}})),
        json!({"webhook": {"enabled": false, "url": "ftp://x"}, "osc": {"enabled": false, "host": "", "port": 8000}})
    );
    assert_eq!(events::clean_stored(&json!("rubbish")), events::defaults());
    for (url, ok) in [("http://a", true), ("https://a:8/x?y#z", true), ("HTTP://A", true), ("http://", false), ("http:///x", false), ("ftp://a", false), ("a.example", false), ("http://u@/x", false), ("http://[::1]:80/", true), ("http://[]/", false)] {
        assert_eq!(events::url_ok(url), ok, "{url}");
    }
    assert!(!events::url_ok(&format!("http://{}", "a".repeat(500))), "an address over 500 characters is refused");
}

#[test]
fn what_admin_sends_is_refused_with_a_sentence() {
    for (bad, words) in [
        (json!({"webhook": {"enabled": true, "url": ""}}), "webhook address"),
        (json!({"webhook": {"url": "javascript:x"}}), "http://"),
        (json!({"osc": {"enabled": true, "host": ""}}), "OSC address"),
        (json!({"osc": {"host": "a b"}}), "OSC address"),
        (json!({"osc": {"host": "h", "port": 0}}), "port"),
        (json!({"osc": {"host": "h", "port": true}}), "port"),
        (json!({"osc": {"host": "h", "port": null}}), "port"),
    ] {
        let why = events::validate(&bad).unwrap_err();
        assert!(why.contains(words), "{bad}: {why}");
    }
    assert_eq!(events::validate(&json!([])).unwrap_err(), "The settings must be an object.");
    assert_eq!(
        events::validate(&json!({"webhook": {"enabled": true, "url": " https://hooks.example/x "}, "osc": {"enabled": true, "host": "10.0.0.9", "port": 9000}})).unwrap(),
        json!({"webhook": {"enabled": true, "url": "https://hooks.example/x"}, "osc": {"enabled": true, "host": "10.0.0.9", "port": 9000}})
    );
    assert_eq!(events::validate(&json!({})).unwrap()["osc"]["port"], 8000, "no port is the default");
}

#[test]
fn the_webhook_body_is_the_event_and_when() {
    let body: Value = serde_json::from_slice(&events::body(&json!({"event": "alert.sent", "from": "Drums"}))).unwrap();
    assert_eq!((&body["event"], &body["from"]), (&json!("alert.sent"), &json!("Drums")));
    let at = body["at"].as_str().unwrap();
    assert!(at.len() == 20 && at.ends_with('Z') && at.as_bytes()[10] == b'T', "{at}");
    let at: jiff::Timestamp = "2026-11-29T10:20:30Z".parse().unwrap();
    assert_eq!(String::from_utf8(events::body_at(&json!({"event": "x"}), &at)).unwrap(), r#"{"event":"x","at":"2026-11-29T10:20:30Z"}"#);
}

#[test]
fn a_button_name_becomes_the_name_companion_already_saved() {
    for (name, want) in [("FOH", "foh"), ("Front of House!", "front_of_house"), ("  --  ", "button"), ("", "button"), ("Booth 2", "booth_2"), ("é", "button")] {
        assert_eq!(events::slug(name), want, "{name:?}");
    }
}

// ------------------------------------------------------------------ the module
#[tokio::test]
async fn the_routes_save_refuse_and_test() {
    let r = rig();
    let (s, v) = r.send(Method::GET, A, None).await;
    assert_eq!((s, v["webhook"]["enabled"].clone(), v["events"].clone(), v["last_error"].clone()), (StatusCode::OK, json!(false), json!(events::EVENTS), json!("")));
    for (bad, words) in [(json!({"webhook": {"enabled": true, "url": ""}}), "webhook address"), (json!({"osc": {"host": "h", "port": 0}}), "port")] {
        let (s, v) = r.send(Method::POST, A, Some(bad)).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert!(v["detail"].as_str().unwrap().contains(words), "{v}");
    }
    let (s, v) = r.send(Method::POST, A, Some(json!([]))).await;
    assert_eq!((s, v["detail"].clone()), (StatusCode::UNPROCESSABLE_ENTITY, json!("That request is not valid.")));
    let (s, v) = r.send(Method::POST, A, Some(json!({"webhook": {"enabled": true, "url": "https://hooks.example/x"}, "osc": {"enabled": true, "host": "10.0.0.9", "port": 9000}}))).await;
    assert_eq!((s, v["webhook"]["enabled"].clone(), v["osc"]["port"].clone()), (StatusCode::OK, json!(true), json!(9000)), "saved");
    assert_eq!(r.store.read("alert_events").unwrap()["osc"]["host"], "10.0.0.9", "in config.json under the key it always had");
    assert_eq!(r.board.notes.lock().unwrap().as_slice(), ["alert_events.change"], "the change is in the audit trail");
    r.board.refuse_manage.store(true, Ordering::SeqCst);
    assert_eq!(r.send(Method::POST, A, Some(json!({}))).await.0, StatusCode::FORBIDDEN, "changing needs alert_events.manage");
    assert_eq!(r.send(Method::POST, &format!("{A}/test"), None).await.0, StatusCode::FORBIDDEN, "so does a test");
    assert_eq!(r.send(Method::GET, A, None).await.0, StatusCode::OK, "seeing does not");
}

#[tokio::test]
async fn an_event_goes_to_the_webhook_and_osc_in_order() {
    let r = rig();
    let h = hook(200).await;
    let (udp, port) = osc_socket().await;
    r.store.replace("alert_events", &json!({"webhook": {"enabled": true, "url": format!("http://127.0.0.1:{}/hook", h.port)}, "osc": {"enabled": true, "host": "127.0.0.1", "port": port}})).unwrap();
    r.start().await;
    assert_eq!(r.alerts.heard(), 1, "it is in the alerts' list while the module is on");
    r.alerts.say(&json!({"event": "alert.sent", "id": "a1", "button": "FOH", "level": "info", "from": "Drums", "targets": ["Booth TV"]}));
    r.alerts.say(&json!({"event": "alert.acknowledged", "id": "a1", "button": "FOH", "seen_on": "Booth TV", "reply": "On my way", "from": "Drums", "state": "seen"}));
    assert!(until(3.0, || h.got.lock().unwrap().len() >= 2).await, "both reached the webhook");
    let got = h.got.lock().unwrap().clone();
    assert!(got[0].0.starts_with("POST /hook "), "{}", got[0].0);
    let lower = got[0].0.to_ascii_lowercase();
    assert!(lower.contains("content-type: application/json") && lower.contains("user-agent: relay"), "{lower}");
    let bodies: Vec<Value> = got.iter().map(|g| serde_json::from_slice(&g.1).unwrap()).collect();
    assert_eq!(bodies.iter().map(|b| b["event"].as_str().unwrap()).collect::<Vec<_>>(), ["alert.sent", "alert.acknowledged"], "in order");
    assert_eq!((bodies[1]["button"].clone(), bodies[1]["seen_on"].clone(), bodies[1]["from"].clone()), (json!("FOH"), json!("Booth TV"), json!("Drums")), "and what it says");
    assert!(bodies[0]["at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(recv(&udp).await.unwrap(), osc_message("/relay/alert/sent", &[Arg::from("FOH"), Arg::from("Drums"), Arg::from("info")]));
    assert_eq!(recv(&udp).await.unwrap(), osc_message("/relay/alert/acknowledged", &[Arg::from("FOH"), Arg::from("Booth TV"), Arg::from("On my way")]), "OSC went too");
    assert!(until(2.0, || r.module.service().unwrap().sent() == 2).await);
    assert_eq!(r.module.service().unwrap().last_error(), "");
    r.stop().await;
}

#[tokio::test]
async fn a_failure_is_a_fixed_sentence_and_the_next_event_clears_it() {
    let r = rig();
    let refuses = hook(500).await;
    r.store.replace("alert_events", &json!({"webhook": {"enabled": true, "url": format!("http://127.0.0.1:{}/", refuses.port)}, "osc": {"enabled": false, "host": "", "port": 8000}})).unwrap();
    r.start().await;
    r.alerts.say(&json!({"event": "alert.sent", "button": "FOH"}));
    assert!(until(3.0, || r.module.service().unwrap().last_error() == "The webhook answered with an error.").await, "{}", r.module.service().unwrap().last_error());
    assert_eq!(r.module.health().state, relay_core::HealthState::Warn);
    let (_, v) = r.send(Method::GET, A, None).await;
    assert_eq!(v["last_error"], "The webhook answered with an error.", "the page shows it");

    // Nothing listens at a port that was just free.
    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    r.store.replace("alert_events", &json!({"webhook": {"enabled": true, "url": format!("http://127.0.0.1:{dead}/"), "x": 1}, "osc": {"enabled": false, "host": "", "port": 8000}})).unwrap();
    r.alerts.say(&json!({"event": "alert.ended", "button": "FOH"}));
    assert!(until(3.0, || r.module.service().unwrap().last_error() == "The webhook could not be reached.").await);

    let ok = hook(200).await;
    r.store.replace("alert_events", &json!({"webhook": {"enabled": true, "url": format!("http://127.0.0.1:{}/", ok.port)}, "osc": {"enabled": false, "host": "", "port": 8000}})).unwrap();
    r.alerts.say(&json!({"event": "alert.sent", "button": "FOH"}));
    assert!(until(3.0, || r.module.service().unwrap().last_error().is_empty()).await, "a send that works clears it");
    r.stop().await;
}

#[tokio::test]
async fn a_queue_that_is_full_drops_an_event_and_says_so() {
    let r = rig();
    // A webhook that never answers keeps the worker busy while the queue fills.
    let stuck = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = stuck.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok(c) = stuck.accept().await {
            held.push(c);
        }
    });
    r.store.replace("alert_events", &json!({"webhook": {"enabled": true, "url": format!("http://127.0.0.1:{port}/")}, "osc": {"enabled": false, "host": "", "port": 8000}})).unwrap();
    r.start().await;
    for _ in 0..(relay_module_alert_events::service::QUEUE_MAX + 5) {
        r.alerts.say(&json!({"event": "alert.sent", "button": "FOH"}));
    }
    assert_eq!(r.module.service().unwrap().last_error(), "Events are arriving faster than they can be sent; one was dropped.");
    r.stop().await;
}

#[tokio::test]
async fn the_test_route_sends_a_test_event_and_says_what_happened() {
    let r = rig();
    let h = hook(200).await;
    let (udp, port) = osc_socket().await;
    let url = format!("http://127.0.0.1:{}/t", h.port);
    r.store.replace("alert_events", &json!({"webhook": {"enabled": true, "url": url}, "osc": {"enabled": true, "host": "127.0.0.1", "port": port}})).unwrap();
    let (s, v) = r.send(Method::POST, &format!("{A}/test"), None).await;
    assert_eq!((s, v), (StatusCode::OK, json!({"ok": true, "detail": "A test event was sent. OSC gives no receipt: check that the receiver got it."})));
    let body: Value = serde_json::from_slice(&h.got.lock().unwrap()[0].1).unwrap();
    assert_eq!((body["event"].clone(), body["button"].clone()), (json!("test"), json!("Test")));
    assert_eq!(recv(&udp).await.unwrap(), osc_message("/relay/test", &[Arg::from("Relay")]));
    assert_eq!(r.board.notes.lock().unwrap().as_slice(), ["alert_events.test"]);

    r.store.replace("alert_events", &json!({"webhook": {"enabled": true, "url": "http://127.0.0.1:1/"}, "osc": {"enabled": true, "host": "no such host.invalid", "port": 9}})).unwrap();
    let (_, v) = r.send(Method::POST, &format!("{A}/test"), None).await;
    assert_eq!(v, json!({"ok": false, "detail": "The webhook could not be reached."}), "the first failure is told");
}

#[tokio::test]
async fn companion_reads_variables_and_feedbacks() {
    let r = rig();
    let id = |n: &str| format!("{n:0>32}");
    *r.alerts.rows.lock().unwrap() = vec![
        json!({"id": id("1"), "name": "FOH", "state": "seen", "from": "Drums", "seen_on": "Booth TV", "reply": "On my way"}),
        json!({"id": id("2"), "name": "Front of House", "state": "on", "from": "Bass", "seen_on": "", "reply": ""}),
        json!({"id": id("3"), "name": "foh", "state": "missed", "from": "", "seen_on": "", "reply": ""}),
        json!({"id": id("4"), "name": "Idle", "state": "idle"}),
    ];
    r.start().await;
    r.alerts.say(&json!({"event": "alert.acknowledged", "button": "FOH", "from": "Drums", "reply": "On my way"}));
    let (s, v) = r.send(Method::GET, &format!("{A}/state"), None).await;
    assert_eq!(s, StatusCode::OK);
    let var = |k: &str| v["variables"][k].as_str().map(str::to_owned);
    assert_eq!((var("alerts_on"), var("foh_state"), var("foh_seen_on"), var("foh_reply")), (Some("1".into()), Some("seen".into()), Some("Booth TV".into()), Some("On my way".into())));
    assert_eq!(var("foh__state"), Some("missed".into()), "a second button of the same name gets an underscore added");
    assert_eq!((var("front_of_house_state"), var("idle_state"), var("idle_from")), (Some("on".into()), Some("idle".into()), Some(String::new())));
    assert_eq!((var("last_event"), var("last_from"), var("last_reply"), var("last_button")), (Some("alert.acknowledged".into()), Some("Drums".into()), Some("On my way".into()), Some("FOH".into())), "the last event is there for a variable");
    assert_eq!(v["feedbacks"], json!({"alert_on": [id("2")], "alert_seen": [id("1")], "alert_missed": [id("3")], "alert_replied": [id("1")]}));
    assert_eq!(v["buttons"][1], json!({"id": id("2"), "name": "Front of House", "state": "on"}));
    r.alerts.say(&json!({"event": "message.sent", "text": "Service starts in 5", "from": "Pastor"}));
    let (_, v) = r.send(Method::GET, &format!("{A}/state"), None).await;
    assert_eq!((v["variables"]["last_button"].clone(), v["variables"]["last_event"].clone()), (json!("Service starts in 5"), json!("message.sent")), "a stage message names its text");
    r.stop().await;
}

#[tokio::test]
async fn switched_off_it_listens_to_nothing_and_answers_404() {
    let r = rig();
    let dir = std::env::temp_dir().join(format!("relay-alert-events-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), "{}").unwrap();
    let mut registry = relay_core::Registry::new(Arc::new(relay_core::Config::load(&dir.join("config.json")).unwrap()), r.host.clone());
    registry.register(Arc::new(Events::new())).unwrap();
    let registry = Arc::new(registry);
    let status = |uri: &'static str| {
        let app = registry.routes();
        async move {
            let req = Request::builder().uri(uri).header("host", "relay.local:8443").body(Body::empty()).unwrap();
            app.oneshot(req).await.unwrap().status()
        }
    };
    assert_eq!((r.alerts.heard(), status("/api/admin/alert-events/state").await), (0, StatusCode::NOT_FOUND), "off to begin with: no listener, no route");
    registry.set_enabled("alert_events", true).await.unwrap();
    assert_eq!(r.alerts.heard(), 1, "on: the listener is in the alerts' list");
    assert_eq!(status("/api/admin/alert-events/state").await, StatusCode::OK);
    registry.set_enabled("alert_events", false).await.unwrap();
    assert_eq!(r.alerts.heard(), 0, "off: the listener is gone");
    assert_eq!(status("/api/admin/alert-events/state").await, StatusCode::NOT_FOUND, "off: the routes answer 404");
    registry.stop_all().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_test_with_nothing_switched_on_or_a_redirect_is_not_a_success() {
    let r = rig();
    let (_, v) = r.send(Method::POST, &format!("{A}/test"), None).await;
    assert_eq!(v["ok"], false, "both off: {v}");

    let moved = hook(301).await;
    r.store.replace("alert_events", &json!({"webhook": {"enabled": true, "url": format!("http://127.0.0.1:{}/", moved.port)}})).unwrap();
    let (_, v) = r.send(Method::POST, &format!("{A}/test"), None).await;
    assert_eq!(v, json!({"ok": false, "detail": "The webhook's address has moved; enter the new one."}));
}

#[tokio::test]
async fn a_hung_webhook_holds_up_no_osc_and_a_good_test_clears_the_error() {
    let r = rig();
    let stuck = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = stuck.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok(c) = stuck.accept().await {
            held.push(c);
        }
    });
    let (udp, osc) = osc_socket().await;
    let settings = |url: u16| json!({"webhook": {"enabled": true, "url": format!("http://127.0.0.1:{url}/")}, "osc": {"enabled": true, "host": "127.0.0.1", "port": osc}});
    r.store.replace("alert_events", &settings(port)).unwrap();
    r.start().await;
    r.alerts.say(&json!({"event": "alert.sent", "button": "one"}));
    r.alerts.say(&json!({"event": "alert.sent", "button": "two"}));
    assert!(recv(&udp).await.is_some() && recv(&udp).await.is_some(), "both messages go");
    assert_eq!(r.module.service().unwrap().sent(), 0, "while the first webhook still waits");
    assert!(until(3.0, || !r.module.service().unwrap().last_error().is_empty()).await);

    let ok = hook(200).await;
    r.store.replace("alert_events", &settings(ok.port)).unwrap();
    // The second event still waits for the dead address it was sent to; let it fail first.
    assert!(until(3.0, || r.module.service().unwrap().sent() == 2).await);
    assert!(!r.module.service().unwrap().last_error().is_empty());
    let (_, v) = r.send(Method::POST, &format!("{A}/test"), None).await;
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(r.module.service().unwrap().last_error(), "", "a good test clears it");
    r.stop().await;
}

/// TEST-05: a save the store refused is never answered as saved, and changes nothing.
#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let r = rig();
    let before = r.store.all();
    r.store.refuse_next_write();
    let (code, said) = r.send(axum::http::Method::POST, "/api/admin/alert-events", Some(serde_json::json!({}))).await;
    r.store.assert_refused(&before, code, &said);
    assert!(said.to_string().contains("could not be saved"), "{said}");
}

// ------------------------------------------------------------------ what is left to read afterwards (#1232)
type Kept = Arc<Mutex<Vec<(&'static str, String)>>>;

/// The incident timeline, as the server offers it: the level and the sentence of each entry.
fn timeline(host: &Host) -> Kept {
    let kept = Kept::default();
    let into = Arc::clone(&kept);
    let keep = relay_core::timeline::Timeline(Box::new(move |e| into.lock().unwrap().push((e.level.word(), e.summary))));
    host.provide("core", relay_core::timeline::TIMELINE, Arc::new(keep));
    kept
}

#[tokio::test]
async fn a_failed_webhook_can_still_be_read_after_a_later_success() {
    let r = rig();
    let kept = timeline(&r.host);
    let refuses = hook(500).await;
    let save = |port: u16| r.store.replace("alert_events", &json!({"webhook": {"enabled": true, "url": format!("http://127.0.0.1:{port}/hooks/T0PSECRET?token=abc")}})).unwrap();
    save(refuses.port);
    r.start().await;
    let service = r.module.service().unwrap();
    for n in 1..=3 {
        r.alerts.say(&json!({"event": "alert.sent", "button": "Private words"}));
        assert!(until(3.0, || service.sent() == n).await);
    }
    let ok = hook(200).await;
    save(ok.port);
    r.alerts.say(&json!({"event": "alert.sent", "button": "Private words"}));
    assert!(until(3.0, || service.sent() == 4).await);
    r.alerts.say(&json!({"event": "alert.ended", "button": "Private words"}));
    assert!(until(3.0, || service.sent() == 5).await);
    assert_eq!(service.last_error(), "", "the page has forgotten it");

    assert_eq!(
        *kept.lock().unwrap(),
        [
            ("warning", format!("An alert event did not reach the webhook at 127.0.0.1:{}. The webhook answered with an error.", refuses.port)),
            ("info", format!("Alert events reach the webhook at 127.0.0.1:{} again. Not delivered before that: 3.", ok.port)),
        ],
        "one entry when it starts, one when it ends, and no address path, token or message text"
    );
    assert_eq!(refuses.got.lock().unwrap().len(), 3, "nothing was sent a second time");
    r.stop().await;
}

#[tokio::test]
async fn a_webhook_address_with_a_password_in_it_is_told_by_its_host_only() {
    let r = rig();
    let kept = timeline(&r.host);
    let port = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    r.store.replace("alert_events", &json!({"webhook": {"enabled": true, "url": format!("http://pat:hunter2@127.0.0.1:{port}/hooks/T0PSECRET?token=abc")}})).unwrap();
    r.start().await;
    r.alerts.say(&json!({"event": "alert.sent", "button": "FOH"}));
    assert!(until(3.0, || !kept.lock().unwrap().is_empty()).await);
    let said = kept.lock().unwrap()[0].1.clone();
    assert_eq!(said, format!("An alert event did not reach the webhook at 127.0.0.1:{port}. The webhook could not be reached."));
    r.stop().await;
}

#[tokio::test]
async fn a_full_queue_is_one_entry_however_many_events_are_dropped() {
    let r = rig();
    let kept = timeline(&r.host);
    // A webhook that never answers keeps the worker busy while the queue fills.
    let stuck = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = stuck.local_addr().unwrap().port();
    r.store.replace("alert_events", &json!({"webhook": {"enabled": true, "url": format!("http://127.0.0.1:{port}/")}})).unwrap();
    r.start().await;
    for _ in 0..(relay_module_alert_events::service::QUEUE_MAX * 3) {
        r.alerts.say(&json!({"event": "alert.sent", "button": "FOH"}));
    }
    let service = r.module.service().unwrap();
    assert!(until(5.0, || service.sent() >= 2).await, "and two that waited timed out");
    let said: Vec<String> = kept.lock().unwrap().iter().map(|k| k.1.clone()).collect();
    assert_eq!(
        said,
        [
            format!("An alert event did not reach the webhook at 127.0.0.1:{port}. Events are arriving faster than they can be sent; one was dropped."),
            format!("An alert event did not reach the webhook at 127.0.0.1:{port}. The webhook could not be reached."),
        ],
        "each cause once, and nothing about OSC, which is off"
    );
    r.stop().await;
    drop(stuck);
}

/// OSC over UDP has no receipt. "Sent" is only that the message left Relay: with nobody listening it looks the same.
#[tokio::test]
async fn an_osc_message_nobody_receives_looks_the_same_as_one_that_arrives() {
    let r = rig();
    let kept = timeline(&r.host);
    let (udp, port) = osc_socket().await;
    r.store.replace("alert_events", &json!({"osc": {"enabled": true, "host": "127.0.0.1", "port": port}})).unwrap();
    let (_, heard) = r.send(Method::POST, &format!("{A}/test"), None).await;
    assert!(recv(&udp).await.is_some(), "the recipient has it");
    drop(udp);
    let (_, unheard) = r.send(Method::POST, &format!("{A}/test"), None).await;
    assert_eq!((&heard["ok"], &heard), (&json!(true), &unheard), "nobody has it, and Relay is told nothing");
    assert!(heard["detail"].as_str().unwrap().contains("OSC gives no receipt"), "so the test says so: {heard}");
    assert!(kept.lock().unwrap().is_empty());
}

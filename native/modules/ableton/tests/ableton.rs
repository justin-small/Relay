#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! What the Ableton module asks the helper, what it shows from the answers, and what it refuses to pass on.

use std::sync::{Arc, Mutex};

use axum::http::request::Parts;
use axum::response::Response;
use relay_core::caps::{HelperError, HelperSeen, Helpers, HelpersCap, HELPERS};
use relay_core::future::BoxFuture;
use relay_core::{Authorizer, HealthState, Host, Shutdown};
use relay_module_ableton::service::{Service, NO_HELPER};
use serde_json::{json, Value};

/// A helper beside a Live that is playing a Set with three markers, at the beat the test sets.
struct Live {
    beat: Mutex<f64>,
    running: bool,
    calls: Mutex<Vec<(String, Value)>>,
}

impl Live {
    fn new(running: bool) -> Arc<Self> {
        Arc::new(Self { beat: Mutex::new(0.0), running, calls: Mutex::default() })
    }
}

impl Helpers for Live {
    fn find(&self, cap: &str, _op: &str) -> Option<String> {
        (cap == "ableton").then(|| "Live PC".to_owned())
    }
    fn paired(&self) -> usize {
        1
    }
    fn list(&self, _cap: &str, _op: &str) -> Vec<HelperSeen> {
        Vec::new()
    }
    fn call_on<'a>(&'a self, _id: &'a str, cap: &'a str, op: &'a str, args: Value) -> BoxFuture<'a, Result<Value, HelperError>> {
        self.call(cap, op, args)
    }
    fn call<'a>(&'a self, _cap: &'a str, op: &'a str, args: Value) -> BoxFuture<'a, Result<Value, HelperError>> {
        self.calls.lock().unwrap().push((op.to_owned(), args.clone()));
        let beat = *self.beat.lock().unwrap();
        let running = self.running;
        let inner = args["op"].as_str().unwrap_or("").to_owned();
        Box::pin(async move {
            Ok(match (op, inner.as_str()) {
                ("status", _) => json!({"running": running, "bridge": running, "live": "12.4.16", "set": "Sunday", "sets_folder": true}),
                ("bridge", "snapshot") => json!({
                    "song": {"tempo": 120.0, "is_playing": true, "time": beat, "sig": [4, 4],
                             "cues": [["Chorus", 32.0], ["Bridge", 16.0], ["Interlude", 48.0]]},
                    "tracks": [{"name": "Keys", "volume": 0.85, "mute": false, "solo": false, "meter": [0.1, 0.2]}],
                    "scenes": [{"name": "Intro", "tempo": null}],
                }),
                _ => json!(true),
            })
        })
    }
}

fn host_with(live: Option<&Arc<Live>>) -> Host {
    let host = Host::new(Shutdown::new());
    if let Some(live) = live {
        host.provide("core", HELPERS, Arc::new(HelpersCap(Arc::clone(live) as _)));
    }
    host
}

#[tokio::test]
async fn it_names_the_part_of_the_song_from_the_playhead() {
    let live = Live::new(true);
    let service = Service::new(host_with(Some(&live)));
    for (beat, section, next) in [(0.0, Value::Null, Some("Bridge")), (16.0, json!("Bridge"), Some("Chorus")), (40.5, json!("Chorus"), Some("Interlude")), (900.0, json!("Interlude"), None)] {
        *live.beat.lock().unwrap() = beat;
        service.poll().await;
        let view = service.view();
        assert_eq!(view["section"], section, "at beat {beat}");
        assert_eq!(view["next"]["name"].as_str(), next, "after beat {beat}");
    }
    let view = service.view();
    assert_eq!((&view["running"], &view["bridge"], &view["live"], &view["set"]), (&json!(true), &json!(true), &json!("12.4.16"), &json!("Sunday")));
    assert_eq!(view["tracks"][0]["name"], json!("Keys"));
}

#[tokio::test]
async fn nothing_is_shown_when_no_helper_offers_live_or_live_is_closed() {
    let none = Service::new(host_with(None));
    none.poll().await;
    assert_eq!(none.view()["helper"], json!(false));
    assert_eq!(none.control("play", json!({})).await, Err(NO_HELPER.to_owned()));

    let closed = Live::new(false);
    let service = Service::new(host_with(Some(&closed)));
    service.poll().await;
    let view = service.view();
    assert_eq!((&view["helper"], &view["running"], &view["bridge"]), (&json!(true), &json!(false), &json!(false)));
    assert!(view["song"].is_null());
    assert!(!closed.calls.lock().unwrap().iter().any(|(_, a)| a["op"] == "snapshot"), "no question goes to a Live that is not open");
}

/// What Relay wrote to its log of its own accord.
#[derive(Default)]
struct Log(Mutex<Vec<String>>);

impl Authorizer for Log {
    fn require<'a>(&'a self, _r: &'a Parts, _p: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async { Ok(()) })
    }
    fn record<'a>(&'a self, _a: &'a str, summary: &'a str, _t: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.0.lock().unwrap().push(summary.to_owned()) })
    }
}

#[tokio::test]
async fn the_log_gets_one_entry_for_each_change_of_marker_and_none_before_the_first() {
    let live = Live::new(true);
    let host = host_with(Some(&live));
    let log = Arc::new(Log::default());
    host.set_authorizer(Arc::clone(&log) as _);
    let service = Service::new(host);
    for beat in [0.0, 1.0, 2.0, 16.0, 17.0] {
        *live.beat.lock().unwrap() = beat;
        service.poll().await;
    }
    assert_eq!(*log.0.lock().unwrap(), ["Ableton is at Bridge"]);
}

/// A helper that is there and cannot answer.
struct Broken;

impl Helpers for Broken {
    fn find(&self, _cap: &str, _op: &str) -> Option<String> {
        Some("Live PC".to_owned())
    }
    fn paired(&self) -> usize {
        1
    }
    fn list(&self, _cap: &str, _op: &str) -> Vec<HelperSeen> {
        Vec::new()
    }
    fn call_on<'a>(&'a self, _id: &'a str, cap: &'a str, op: &'a str, args: Value) -> BoxFuture<'a, Result<Value, HelperError>> {
        self.call(cap, op, args)
    }
    fn call<'a>(&'a self, _cap: &'a str, _op: &'a str, _args: Value) -> BoxFuture<'a, Result<Value, HelperError>> {
        Box::pin(async { Err(HelperError("The helper did not answer.".to_owned())) })
    }
}

#[tokio::test]
async fn a_helper_that_cannot_say_is_not_reported_as_live_closed() {
    let host = Host::new(Shutdown::new());
    host.provide("core", HELPERS, Arc::new(HelpersCap(Arc::new(Broken) as _)));
    let service = Service::new(host);
    service.poll().await;
    assert_eq!(service.health().state, HealthState::Warn);
}

#[tokio::test]
async fn only_known_controls_go_to_the_helper_and_they_go_as_the_bridge_operation() {
    let live = Live::new(true);
    let service = Service::new(host_with(Some(&live)));
    service.control("jump_to_cue", json!({"name": "Chorus"})).await.unwrap();
    assert_eq!(live.calls.lock().unwrap().last().unwrap(), &("bridge".to_owned(), json!({"op": "jump_to_cue", "args": {"name": "Chorus"}})));
    let before = live.calls.lock().unwrap().len();
    for op in ["exec", "snapshot", "show_message", "", "quit"] {
        assert!(service.control(op, json!({})).await.is_err(), "{op:?}");
    }
    assert!(service.app("format", "").await.is_err());
    assert_eq!(live.calls.lock().unwrap().len(), before, "none of those reached the helper");
    service.app("open", "Sunday Project/Sunday.als").await.unwrap();
    assert_eq!(live.calls.lock().unwrap().last().unwrap(), &("open".to_owned(), json!({"name": "Sunday Project/Sunday.als"})));
}

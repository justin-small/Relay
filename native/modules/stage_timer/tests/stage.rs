//! The clock's rules, and the module driven over its routes and its stream.

#![allow(clippy::unwrap_used, clippy::default_trait_access, reason = "a test panics to fail")]

use std::sync::Arc;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::access::Authorizer;
use relay_core::caps::{ItemLeft, ItemLeftOf, PlanItemLeftCap, PLAN_ITEM_LEFT};
use relay_core::future::BoxFuture;
use relay_core::{Host, Module, Shutdown};
use relay_module_stage_timer::timer::{clean_text, Kind, Stage, MESSAGE_MAX, SET_MAX_S};
use relay_module_stage_timer::StageTimer;
use serde_json::{json, Value};
use tower::ServiceExt;

fn view(s: &Stage, now: f64) -> Value {
    s.view(now, 120, 30)
}

#[test]
fn a_countdown_runs_pauses_resets_and_goes_over() {
    let mut s = Stage::default();
    s.set(Kind::Down, 300, " Sermon\n");
    assert_eq!((view(&s, 0.0)["held"].clone(), view(&s, 0.0)["label"].clone()), (json!(300), json!("Sermon")));
    s.start(1000.0);
    assert_eq!(view(&s, 1000.0)["at"], json!(1300.0));
    s.start(1100.0);
    assert_eq!(view(&s, 1100.0)["at"], json!(1300.0), "starting a running clock changes nothing");
    s.add(60);
    s.pause(1100.0);
    assert_eq!((view(&s, 0.0)["held"].clone(), view(&s, 0.0)["running"].clone()), (json!(260), json!(false)));
    s.start(2000.0);
    s.pause(2300.0);
    assert_eq!(view(&s, 0.0)["held"], json!(-40), "overtime is kept");
    s.reset();
    assert_eq!(view(&s, 0.0)["held"], json!(300));
}

#[test]
fn a_count_up_counts_and_a_count_to_ends_at_the_time() {
    let mut s = Stage::default();
    s.set(Kind::Up, 99, "");
    s.start(50.0);
    s.pause(80.0);
    assert_eq!(view(&s, 0.0)["held"], json!(30));
    s.add(-100);
    assert_eq!(view(&s, 0.0)["held"], json!(0), "a count never goes below zero");
    s.count_to(1600.0, "Doors", 1000.0);
    assert_eq!((view(&s, 0.0)["at"].clone(), view(&s, 0.0)["total"].clone()), (json!(1600.0), json!(600)));
    s.count_to(900.0, "Gone", 1000.0);
    assert_eq!(view(&s, 0.0)["held"], json!(0), "a time already past is zero");
}

#[test]
fn a_message_is_cleaned_and_goes_when_its_time_is_up() {
    let mut s = Stage::default();
    s.say("  Wrap\tup\u{7} ", 15, 100.0);
    assert_eq!(view(&s, 0.0)["message"], json!({"text": "Wrap up", "until": 115.0}));
    assert!(!s.expire(114.0));
    assert!(s.expire(115.0));
    assert_eq!(view(&s, 0.0)["message"], Value::Null);
    s.say("Stay", 0, 100.0);
    assert!(!s.expire(1e9), "it stays until cleared");
    s.say("   ", 0, 100.0);
    assert_eq!(view(&s, 0.0)["message"], Value::Null);
}

quickcheck::quickcheck! {
    fn cleaned_text_is_short_and_printable(s: String) -> bool {
        let c = clean_text(&s, MESSAGE_MAX);
        c.chars().count() <= MESSAGE_MAX && !c.chars().any(char::is_control)
    }

    fn no_sequence_of_presses_overflows(presses: Vec<(u8, i64)>) -> bool {
        let mut s = Stage::default();
        for (n, (what, amount)) in presses.into_iter().enumerate() {
            let now = 1.0e9 + n as f64;
            match what % 7 {
                0 => s.set(if amount % 2 == 0 { Kind::Up } else { Kind::Down }, amount, "x"),
                1 => s.start(now),
                2 => s.pause(now),
                3 => s.reset(),
                4 => s.add(amount),
                5 => s.say("m", amount, now),
                _ => s.count_to(amount as f64, "y", now),
            }
        }
        let held = s.view(0.0, 120, 30)["held"].as_i64().unwrap();
        held.abs() <= relay_module_stage_timer::timer::MAX_S
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn following_planning_center_shows_the_live_item_until_the_clock_is_run_by_hand() {
    let module = StageTimer::new();
    let host = Host::new(Shutdown::new());
    host.set_authorizer(Arc::new(Everyone));
    module.attach(&host);
    let left: ItemLeftOf = Box::new(|_| Some(ItemLeft { id: "1".to_owned(), title: "Message".to_owned(), left_s: 125.0 }));
    host.provide("planning_center", PLAN_ITEM_LEFT, Arc::new(PlanItemLeftCap(left)));
    let (_, v) = send(&module, "POST", "/api/admin/stage-timer/do/set", r#"{"seconds":90,"label":"Song"}"#).await;
    assert_eq!((v["label"].clone(), v["can_follow"].clone()), (json!("Song"), json!(true)));
    let (_, v) = send(&module, "POST", "/api/admin/stage-timer/do/follow", r#"{"on":true}"#).await;
    assert_eq!((v["label"].clone(), v["held"].clone(), v["running"].clone()), (json!("Message"), json!(125), json!(true)));
    let (_, v) = send(&module, "POST", "/api/admin/stage-timer/do/add", r#"{"seconds":60}"#).await;
    assert_eq!((v["label"].clone(), v["follow"].clone(), v["held"].clone()), (json!("Song"), json!(false), json!(150)));
}

async fn send(m: &StageTimer, method: &str, uri: &str, body: &str) -> (StatusCode, Value) {
    let req = Request::builder().method(method).uri(uri).body(Body::from(body.to_owned())).unwrap();
    let r = m.routes().oneshot(req).await.unwrap();
    let status = r.status();
    let bytes = r.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_routes_run_the_clock_and_the_stream_follows_it() {
    let module = StageTimer::new();
    let host = Host::new(Shutdown::new());
    host.set_authorizer(Arc::new(Everyone));
    module.attach(&host);
    let stream = module.stream("stage", &Default::default(), &HeaderMap::default()).expect("its stream");
    let mut body = stream.into_body();
    assert_eq!(next(&mut body).await["held"], json!(0));
    let (status, v) = send(&module, "POST", "/api/admin/stage-timer/do/set", r#"{"seconds":90,"label":"Song"}"#).await;
    assert_eq!((status, v["held"].clone()), (StatusCode::OK, json!(90)));
    assert_eq!(next(&mut body).await["label"], json!("Song"));
    send(&module, "POST", "/api/admin/stage-timer/do/message", r#"{"text":"Soon"}"#).await;
    assert_eq!(next(&mut body).await["message"]["text"], json!("Soon"));
    assert_eq!(send(&module, "POST", "/api/admin/stage-timer/do/set", "{}").await.0, StatusCode::BAD_REQUEST);
    assert_eq!(send(&module, "POST", "/api/admin/stage-timer/do/nothing", "").await.0, StatusCode::NOT_FOUND);
    assert_eq!(send(&module, "POST", "/api/admin/stage-timer/do/add", "[1]").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(send(&module, "POST", "/api/admin/stage-timer/do/add", &"x".repeat(5000)).await.0, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(module.stream("other", &Default::default(), &HeaderMap::default()).is_none());
}

fn relay() -> StageTimer {
    let module = StageTimer::new();
    let host = Host::new(Shutdown::new());
    host.set_authorizer(Arc::new(Everyone));
    module.attach(&host);
    module
}

fn follow(m: &StageTimer) -> Body {
    m.stream("stage", &Default::default(), &HeaderMap::default()).expect("its stream").into_body()
}

/// #1234: a screen that comes back is told of the same clock; after a restart it is told of another, which is clear.
#[tokio::test(flavor = "multi_thread")]
async fn a_screen_that_reconnects_gets_the_same_clock_and_after_a_restart_a_cleared_one() {
    let before = relay();
    send(&before, "POST", "/api/admin/stage-timer/do/set", r#"{"seconds":600,"label":"Sermon"}"#).await;
    send(&before, "POST", "/api/admin/stage-timer/do/start", "").await;
    send(&before, "POST", "/api/admin/stage-timer/do/message", r#"{"text":"Wrap up"}"#).await;
    let first = next(&mut follow(&before)).await;
    let again = next(&mut follow(&before)).await;
    for key in ["at", "running", "total", "label", "message", "run"] {
        assert_eq!(again[key], first[key], "{key} after a reconnect");
    }
    assert!(again["running"] == true && again["run"].is_u64());

    tokio::time::sleep(std::time::Duration::from_millis(5)).await; // allow-sleep: the next start is at a later millisecond
    let after = next(&mut follow(&relay())).await;
    assert_ne!(after["run"], first["run"]);
    assert_eq!((&after["running"], &after["held"], &after["total"], &after["label"], &after["message"]), (&json!(false), &json!(0), &json!(0), &json!(""), &Value::Null));
}

/// The signage apps take anything on this stream for the clock, so only a follower that asks is sent more than a comment.
#[tokio::test(start_paused = true)]
async fn only_a_follower_that_asks_is_sent_a_heartbeat_it_can_read() {
    let module = relay();
    let asks = std::collections::BTreeMap::from([("ping".to_owned(), "1".to_owned())]);
    let mut asked = module.stream("stage", &asks, &HeaderMap::default()).expect("its stream").into_body();
    let mut quiet = follow(&module);
    for (body, want) in [(&mut asked, "data: {\"type\":\"ping\"}\n\n"), (&mut quiet, ": keepalive\n\n")] {
        next(body).await;
        let frame = body.frame().await.expect("open").expect("frame").into_data().expect("data");
        assert_eq!(&frame[..], want.as_bytes());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_countdown_outside_the_range_is_refused_and_leaves_the_running_clock_alone() {
    const SET: &str = "/api/admin/stage-timer/do/set";
    let module = StageTimer::new();
    let host = Host::new(Shutdown::new());
    host.set_authorizer(Arc::new(Everyone));
    module.attach(&host);
    let (status, v) = send(&module, "POST", SET, &json!({"seconds": SET_MAX_S}).to_string()).await;
    assert_eq!((status, v["held"].clone()), (StatusCode::OK, json!(36_000)), "600 minutes is the longest");
    send(&module, "POST", SET, r#"{"seconds":300,"label":"Sermon"}"#).await;
    let (_, before) = send(&module, "POST", "/api/admin/stage-timer/do/start", "").await;
    let now = relay_module_stage_timer::now();
    let (range, day) = ("Set a countdown from 0 to 600 minutes, in whole seconds.", "Pick a time within the next day to count to.");
    for (body, said) in [
        (json!({"seconds": SET_MAX_S + 1}), range),
        (json!({"seconds": 601 * 60}), range),
        (json!({"seconds": -1}), range),
        (json!({"seconds": 90.5}), range),
        (json!({"seconds": ""}), range),
        (json!({"seconds": null}), "Say how long to count down, or what time to count to."),
        (json!({"until": now + 26.0 * 3600.0}), day),
        (json!({"until": "", "seconds": 60}), day),
    ] {
        let (status, v) = send(&module, "POST", SET, &body.to_string()).await;
        assert_eq!((status, v["detail"].as_str()), (StatusCode::BAD_REQUEST, Some(said)), "{body}");
        let (_, after) = send(&module, "GET", "/api/admin/stage-timer", "").await;
        for key in ["at", "running", "label", "total"] {
            assert_eq!(after[key], before[key], "{body} changed {key}");
        }
    }
    // A time of day can be further off than the longest countdown: tomorrow morning, set the night before.
    assert_eq!(send(&module, "POST", SET, &json!({"until": now + 23.0 * 3600.0}).to_string()).await.0, StatusCode::OK);
}

#[test]
fn the_admin_page_has_the_servers_limit() {
    let page = include_str!("../../../../app/modules/stage_timer/templates/stage_timer.html");
    assert!(page.contains(&format!(r#"id="stMinutes" type="number" min="0" max="{}""#, SET_MAX_S / 60)));
}

/// The next state the stream sends, keepalives aside.
async fn next(body: &mut Body) -> Value {
    loop {
        let frame = body.frame().await.expect("open").expect("frame").into_data().expect("data");
        let text = String::from_utf8(frame.to_vec()).unwrap();
        if let Some(json) = text.strip_prefix("data: ") {
            return serde_json::from_str(json.trim()).unwrap();
        }
    }
}

/// Core's gate, letting everyone in: these tests are about what the routes do.
struct Everyone;

impl Authorizer for Everyone {
    fn require<'a>(&'a self, _r: &'a Parts, _permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async { Ok(()) })
    }
}

#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The watchdog's checks forced into their warn and error states, and the live page's routes: the snapshot, the stream and the operator's
//! overrides, as `tests/test_intercom_watchdog.py` and `tests/test_intercom_live.py` have them for the app.

mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use common::{with_live_fake, Rig, ADMIN, MEMBER};
use http_body_util::BodyExt;
use relay_core::caps::PlanCap;
use relay_core::Module;
use relay_module_intercom::supervisor::State;
use relay_module_intercom::watchdog::{self as wd, Level};
use serde_json::{json, Value};
use tower::ServiceExt;

fn t() -> Value {
    relay_module_intercom::settings::clean_thresholds(&Value::Null)
}

#[test]
fn every_threshold_has_a_label() {
    let keys: Vec<&str> = relay_module_intercom::settings::THRESHOLDS.iter().map(|r| r.0).collect();
    assert_eq!(wd::LABELS.map(|l| l.0).to_vec(), keys);
}

#[test]
fn livekit_card_follows_the_supervisor() {
    let ok = wd::eval_livekit(State::Running, "", 0, Some((2, 5)));
    assert_eq!((ok.state, ok.detail.as_str()), (Level::Ok, "Running: 2 rooms, 5 on"));
    assert_eq!(wd::eval_livekit(State::Running, "", 1, None).detail, "1 health check failed");
    assert_eq!(wd::eval_livekit(State::Restarting, "stopped", 3, None).state, Level::Warn);
    let gave_up = wd::eval_livekit(State::Error, "Relay gave up.", 0, None);
    assert_eq!((gave_up.state, gave_up.detail.as_str()), (Level::Error, "Relay gave up."));
    assert_eq!(wd::eval_livekit(State::Missing, "", 0, None).state, Level::Error);
    assert_eq!(wd::eval_livekit(State::Off, "", 0, None).state, Level::Idle);
}

#[test]
fn app_and_database_cards() {
    let t = t();
    let app = |lag, over, rss| wd::eval_app(&t, lag, over, rss, None).state;
    assert_eq!(app(Some(3.0), 0.0, Some(200.0)), Level::Ok);
    assert_eq!(app(Some(80.0), 0.0, Some(200.0)), Level::Warn);
    assert_eq!(app(Some(3.0), 0.0, Some(2048.0)), Level::Warn);
    assert_eq!(app(Some(400.0), 10.0, None), Level::Warn);
    assert_eq!(app(Some(400.0), 15.0, None), Level::Error);
    assert_eq!(app(None, 0.0, None), Level::Idle);
    let db = |write, wal, age| wd::eval_db(&t, write, wal, age, false);
    assert_eq!(wd::eval_db(&t, Some(3.0), Some(1.0), None, false).state, Level::Warn, "after the first day a missing backup is said");
    let first_day = wd::eval_db(&t, Some(3.0), Some(1.0), None, true);
    assert_eq!(first_day.state, Level::Ok, "no backup is due on the first day: {}", first_day.detail);
    assert_eq!(db(Some(3.0), Some(1.0), Some(2.0)).state, Level::Ok);
    assert_eq!(db(Some(80.0), Some(1.0), Some(2.0)).state, Level::Warn);
    assert_eq!(db(Some(3.0), Some(100.0), Some(2.0)).state, Level::Warn);
    assert_eq!(db(Some(3.0), Some(1.0), Some(30.0)).detail, "The last backup is 30 h old");
    assert_eq!(db(Some(3.0), Some(1.0), None).detail, "No backup yet");
    let gone = db(None, None, None);
    assert_eq!(gone.state, Level::Error);
    assert!(gone.detail.contains("Local audio carries on"));
}

#[test]
fn bridge_card() {
    let t = t();
    let card = |state, down, reachable| wd::eval_bridge(&t, state, "", down, reachable);
    assert_eq!(card("connected", 0.0, Some(true)).state, Level::Ok);
    assert_eq!(card("connected", 0.0, Some(false)).state, Level::Warn);
    assert!(card("reconnecting", 30.0, None).detail.contains("Local audio is not affected"));
    assert_eq!(card("reconnecting", 120.0, None).state, Level::Error);
    assert_eq!(card("missing", 0.0, None).state, Level::Error);
    assert_eq!(card("off", 0.0, None).state, Level::Idle);
}

#[test]
fn audio_latency_and_grant_cards() {
    let t = t();
    let levels: Vec<Option<Level>> = [(Some(1.0), Some(10.0)), (Some(3.0), Some(10.0)), (Some(1.0), Some(40.0)), (Some(6.0), Some(10.0)), (Some(1.0), Some(70.0)), (None, None)]
        .map(|(l, j)| wd::phone_level(&t, l, j))
        .to_vec();
    assert_eq!(levels, [Some(Level::Ok), Some(Level::Warn), Some(Level::Warn), Some(Level::Error), Some(Level::Error), None]);
    let phone = |n: &str, l, j| (n.to_owned(), Some(l), Some(j));
    let warn = wd::eval_audio(&t, &[phone("A", 0.5, 10.0), phone("Bob", 3.0, 10.0)]);
    assert_eq!(warn.state, Level::Warn);
    assert!(warn.detail.starts_with("Bob:"), "{}", warn.detail);
    let bad = wd::eval_audio(&t, &[phone("A", 3.0, 10.0), phone("Cy", 1.0, 70.0)]);
    assert_eq!(bad.state, Level::Error);
    assert!(bad.detail.starts_with("Cy:") && bad.detail.ends_with("(2 phones)"), "{}", bad.detail);
    assert_eq!(wd::eval_audio(&t, &[]).state, Level::Idle);
    assert_eq!(wd::eval_latency(&t, &[20.0, 30.0, 40.0]).state, Level::Ok);
    assert_eq!(wd::eval_latency(&t, &[20.0, 30.0, 400.0]).state, Level::Warn);
    assert_eq!(wd::eval_latency(&t, &[]).state, Level::Idle);
    assert_eq!(wd::eval_grant(&t, &[5.0, 8.0, 12.0]).state, Level::Ok);
    assert_eq!(wd::eval_grant(&t, &[5.0, 8.0, 300.0]).state, Level::Warn);
}

#[test]
fn measurements() {
    assert_eq!(wd::percentile(&[10.0, 20.0, 30.0, 40.0], 50.0), Some(20.0));
    assert_eq!(wd::percentile(&(1..=100).map(f64::from).collect::<Vec<_>>(), 95.0), Some(95.0));
    assert_eq!(wd::percentile(&[], 95.0), None);
    let mut lag = wd::LagMeter::default();
    for i in 1..=10 {
        lag.add(1000.0 + f64::from(i), 300.0, 250.0);
    }
    assert!((lag.over_error_s(1010.0) - 9.3).abs() < 0.01, "{}", lag.over_error_s(1010.0));
    lag.add(1011.0, 5.0, 250.0);
    assert!(lag.over_error_s(1011.0).abs() < f64::EPSILON);
    assert_eq!(lag.lag_ms(1011.0), Some(300.0));

    let mut loss = wd::LossTracker::default();
    let stats = |l: i64, r: i64, j: i64| json!({"packets_lost": l, "packets_received": r, "jitter_ms": j});
    loss.add(1, &stats(0, 1000, 10), 0.0);
    loss.add(1, &stats(20, 1480, 20), 5.0);
    loss.add(1, &stats(40, 1960, 30), 10.0);
    assert_eq!(loss.view(1, 10.0), (Some(4.0), Some(20.0)));
    loss.add(1, &stats(0, 50, 5), 15.0);
    assert_eq!(loss.view(1, 15.0), (None, Some(5.0)), "the phone rejoined: counts start again");
    assert_eq!(loss.view(2, 15.0), (None, None));

    assert_eq!(wd::backup_time("relay-20261203-101112.db.enc").as_deref(), Some("2026-12-03 10:11:12"));
    for name in ["relay-20261203-101112.txt", "relay-2026x203-101112.db", "relay-.db", "other.db", "relay-20261203_101112.db"] {
        assert_eq!(wd::backup_time(name), None, "{name}");
    }
}

const A: &str = "/api/admin/intercom";

async fn events(rig: &Rig, kind: &str) -> Vec<(Option<i64>, Option<i64>, Option<i64>)> {
    sqlx::query_as("select user_id, channel_id, actor_id from intercom_events where kind = ?").bind(kind).fetch_all(&rig.pool).await.unwrap()
}

/// The first watchdog pass runs as the module starts; poll until its cards are there.
async fn health(rig: &Rig) -> Value {
    for _ in 0..100 {
        let (code, body) = rig.admin(Method::GET, &format!("{A}/health"), None).await;
        assert_eq!(code, StatusCode::OK);
        if body["cards"].as_array().is_some_and(|c| !c.is_empty()) {
            return body;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    panic!("the watchdog made no pass");
}

#[tokio::test]
async fn the_module_runs_the_watchdog() {
    let (rig, _fake) = with_live_fake().await;
    let body = health(&rig).await;
    let ids: Vec<&str> = body["cards"].as_array().unwrap().iter().filter_map(|c| c["id"].as_str()).collect();
    assert_eq!(ids, ["livekit", "app", "database", "audio", "latency", "grant"], "no bridge card without the remote intercom");
    assert_eq!(body["thresholds"], body["defaults"]);
    assert_eq!(body["labels"]["loss_warn_pct"], "Packet loss, warn above (%)");
    let scratch: i64 = sqlx::query_scalar("select count(*) from intercom_watchdog").fetch_one(&rig.pool).await.unwrap();
    assert_eq!(scratch, 1);
    assert_eq!(events(&rig, "server_restart").await.len(), 1);
    let pills = rig.module.pills();
    assert_eq!(pills[0]["text"], "INTERCOM LIVE");
    assert_eq!(pills[0]["count"], 0);
    assert_eq!(rig.call(Method::GET, &format!("{A}/health"), Some(("2", MEMBER)), None).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_live_page_and_its_overrides() {
    let (rig, _fake) = with_live_fake().await;
    let channel = rig.channel("Main", "party", 4, &[(1, true, true, 1)]).await;
    health(&rig).await;
    let (code, live) = rig.admin(Method::GET, &format!("{A}/live"), None).await;
    assert_eq!(code, StatusCode::OK, "{live}");
    assert_eq!((live["connected_count"].as_i64(), live["muted_all"].as_bool()), (Some(0), Some(false)));
    assert_eq!((live["channels"][0]["name"].as_str(), live["channels"][0]["muted"].as_bool()), (Some("Main"), Some(false)));

    let who = Some(("2", MEMBER));
    assert_eq!(rig.call(Method::POST, &format!("{A}/live/mute-all"), who, None).await.0, StatusCode::FORBIDDEN);
    let post = |path: String, body: Option<Value>| {
        let rig = &rig;
        async move { rig.call(Method::POST, &format!("{A}/live/{path}"), Some(("1", ADMIN)), body).await }
    };
    assert_eq!(post("mute-all".into(), None).await.0, StatusCode::OK, "on unless the page says false");
    assert_eq!(rig.admin(Method::GET, &format!("{A}/live"), None).await.1["muted_all"], true);
    assert_eq!(post("mute-all".into(), Some(json!({"on": false}))).await.0, StatusCode::OK);
    assert_eq!(post("release-all".into(), None).await.0, StatusCode::OK);
    assert_eq!(post(format!("channels/{channel}/mute"), Some(json!({"on": true}))).await.0, StatusCode::OK);
    assert_eq!(rig.admin(Method::GET, &format!("{A}/live"), None).await.1["channels"][0]["muted"], true);
    assert_eq!(post("users/2/mute".into(), None).await.0, StatusCode::OK);
    assert_eq!(post("channels/999/mute".into(), None).await, (StatusCode::NOT_FOUND, json!({"error": "That channel does not exist."})));
    assert_eq!(post("users/999/mute".into(), None).await, (StatusCode::NOT_FOUND, json!({"error": "That user does not exist."})));
    for (kind, user, on) in [("mute_all", None, None), ("unmute_all", None, None), ("release_all", None, None), ("mute_channel", None, Some(channel)), ("mute_user", Some(2), None)] {
        assert_eq!(events(&rig, kind).await, vec![(user, on, Some(1))], "{kind}");
    }

    // No module follows plans: the label cannot be taken from one.
    assert_eq!(rig.admin(Method::GET, &format!("{A}/production/plan"), None).await.0, StatusCode::NOT_FOUND);
    let (code, body) = rig.admin(Method::PUT, &format!("{A}/live/production"), Some(json!({"use_plan": true}))).await;
    assert_eq!((code, body), (StatusCode::NOT_FOUND, json!({"error": "No plan is available to use."})));
    rig.host.provide(
        "plans",
        relay_core::caps::PLAN,
        Arc::new(PlanCap {
            zone: Box::new(String::new),
            service_types: Box::new(Vec::new),
            offered: Box::new(Vec::new),
            label: Box::new(|| "Sunday Morning 9:00 AM".to_owned()),
            starts_at: Box::new(|| None),
            times: Box::new(|_, _| Vec::new()),
            people: Box::new(Vec::new),
            teams: Box::new(Vec::new),
        }),
    );
    assert_eq!(rig.admin(Method::GET, &format!("{A}/production"), None).await.1["plan_available"], true);
    let (code, body) = rig.admin(Method::PUT, &format!("{A}/live/production"), Some(json!({"use_plan": true}))).await;
    assert_eq!((code, body), (StatusCode::OK, json!({"label": "Sunday Morning 9:00 AM"})));
    for _ in 0..100 {
        if rig.module.pills()[0]["text"] == "INTERCOM LIVE · Sunday Morning 9:00 AM" {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the pill never showed the label: {:?}", rig.module.pills());
}

/// The next server-sent event of a stream, or `None` when it has ended.
async fn next(body: &mut Body) -> Option<Value> {
    let waited = tokio::time::timeout(Duration::from_secs(4), body.frame()).await.expect("a frame in time")?;
    let data = waited.expect("frame").into_data().expect("data");
    let text = String::from_utf8(data.to_vec()).unwrap();
    let json = text.strip_prefix("data: ").and_then(|t| t.strip_suffix("\n\n")).expect("an event");
    Some(serde_json::from_str(json).unwrap())
}

#[tokio::test]
async fn the_stream_sends_the_state_at_once_and_after_a_change() {
    let (rig, _fake) = with_live_fake().await;
    health(&rig).await;
    let request = Request::get(format!("{A}/live/stream")).header("x-user", "1").header("x-perms", ADMIN).body(Body::empty()).unwrap();
    let response = rig.module.routes().oneshot(request).await.unwrap();
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    assert_eq!(response.headers()["cache-control"], "no-store");
    let mut body = response.into_body();
    assert_eq!(next(&mut body).await.unwrap()["muted_all"], false);
    assert_eq!(rig.admin(Method::POST, &format!("{A}/live/mute-all"), None).await.0, StatusCode::OK);
    assert_eq!(next(&mut body).await.unwrap()["muted_all"], true);
    // Switching the module off ends the stream.
    rig.module.stop().await;
    assert!(next(&mut body).await.is_none());
}

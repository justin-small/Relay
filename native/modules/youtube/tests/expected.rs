#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The expected stream (#1224): the one the operator chose, checked against YouTube and a paired encoder, with a left-over broadcast live beside it.

mod fake;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use fake::{google, lock, now, rig, Google, Rig, API, CLOUD_SCOPE};
use relay_core::caps::{EncoderFeed, EncoderSeen};
use relay_module_youtube::expected::{Watch, AFTER_S, BEFORE_S, LOOK_EVERY_S, STALE_S};
use relay_module_youtube::service::Broadcast;
use serde_json::{json, Value};

const PAGE: &str = "/api/admin/youtube";
const SAVE: &str = "/api/admin/youtube/expected";
/// The stream scheduled for today, and the one left running from last week.
const A: &str = "AAAAAAAAAA1";
const B: &str = "BBBBBBBBBB2";

fn active() -> String {
    format!("{API}/liveBroadcasts?part=id,snippet,status&broadcastStatus=active")
}

fn upcoming() -> String {
    format!("{API}/liveBroadcasts?part=id,snippet,status,contentDetails&broadcastStatus=upcoming")
}

fn by_id(id: &str) -> String {
    format!("{API}/liveBroadcasts?part=id,snippet,status&id={id}")
}

fn item(id: &str, state: &str, title: &str) -> Value {
    json!({"id": id, "snippet": {"title": title, "scheduledStartTime": iso(now() + 600.0)}, "status": {"lifeCycleStatus": state, "privacyStatus": "public"}, "contentDetails": {}})
}

fn iso(at: f64) -> String {
    jiff::Timestamp::from_second(at as i64).unwrap().to_string()
}

fn items(list: Vec<Value>) -> (u16, Value) {
    (200, json!({ "items": list }))
}

/// What the paired encoder says, changed by a test.
type Encoder = Arc<Mutex<EncoderSeen>>;

fn encoder(r: &Rig) -> Encoder {
    let e = Arc::new(Mutex::new(EncoderSeen { id: "enc_1".into(), name: "Stream PC".into(), sending: Some(true), event: B.into(), heard: Some(Duration::from_secs(5)) }));
    let seen = Arc::clone(&e);
    r.host.provide("some_encoder", "stream.encoder.some_encoder", Arc::new(EncoderFeed { permission: "some_encoder.view", now: Box::new(move || vec![lock(&seen).clone()]) }));
    lock(&r.board.granted).push("some_encoder.view");
    e
}

/// A is chosen and paired with the encoder; B is live.
async fn chosen() -> (Rig, Google, Encoder) {
    let g = google().await;
    let r = rig(&g).await;
    r.connect(CLOUD_SCOPE);
    let e = encoder(&r);
    g.script("GET", &upcoming(), vec![items(vec![item(A, "ready", "Sunday Worship")])]);
    let (status, d, _) = r.post("/api/admin/youtube/expected/list", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{d}");
    assert_eq!((&d["choose"]["streams"][0]["id"], &d["choose"]["encoders"], &d["expected"]), (&json!(A), &json!([{"id": "enc_1", "name": "Stream PC"}]), &Value::Null));
    g.script("GET", &by_id(A), vec![items(vec![item(A, "ready", "Sunday Worship")])]);
    let (status, d, _) = r.put(SAVE, json!({"id": A, "encoder": "enc_1", "title": "Not what YouTube says"})).await;
    assert_eq!(status, StatusCode::OK, "{d}");
    assert_eq!((&d["expected"]["title"], &d["expected"]["verdict"]), (&json!("Sunday Worship"), &json!("waiting")), "asked about at once, and named as YouTube names it");
    (r, g, e)
}

async fn check(r: &Rig) -> Value {
    let (status, d, _) = r.post("/api/admin/youtube/check", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{d}");
    d["expected"].clone()
}

#[tokio::test]
async fn a_left_over_broadcast_does_not_stand_in_for_the_expected_one() {
    let (r, g, e) = chosen().await;
    let videos = format!("{API}/videos");
    // B is live and the encoder sends to it. A has not started.
    g.script("GET", &active(), vec![items(vec![item(B, "live", "Last week")])]);
    g.script("GET", &videos, vec![(200, json!({"items": []})), (200, json!({"items": []}))]);
    g.script("GET", &by_id(A), vec![items(vec![item(A, "ready", "Sunday Worship")])]);
    let x = check(&r).await;
    assert_eq!((&x["verdict"], &x["state"], &x["words"]), (&json!("waiting"), &json!("ready"), &json!("YouTube says this stream has not started.")));
    assert_eq!(x["watch"], json!(format!("https://www.youtube.com/watch?v={A}")), "the link is the expected stream's, not the live one's");
    assert_eq!(x["others"], json!([{"title": "Last week", "watch": format!("https://www.youtube.com/watch?v={B}")}]), "the live one is named as another stream");
    assert_eq!((&x["encoder"]["sending"], &x["encoder"]["event"]), (&json!(true), &json!("different")), "sending, and set to another stream: two facts");
    // The rows the status view had before say all is well: the channel is live. That is the mistake this check is for.
    let row = r.entry().unwrap();
    assert_eq!((row.on_air, row.health.as_str()), (Some(true), "ok"));

    // A goes live: it is in the list that is read anyway, so nothing more is asked.
    lock(&e).event = A.to_owned();
    g.clear_seen();
    g.script("GET", &active(), vec![items(vec![item(B, "live", "Last week"), item(A, "live", "Christmas Worship")])]);
    let x = check(&r).await;
    assert_eq!((&x["verdict"], &x["encoder"]["event"], &x["title"]), (&json!("live"), &json!("same"), &json!("Christmas Worship")), "renamed on YouTube since it was chosen");
    let others: Vec<&Value> = x["others"].as_array().unwrap().iter().map(|o| &o["title"]).collect();
    assert_eq!(others, [&json!("Last week")], "the expected stream is not another stream");
    assert!(g.seen().iter().all(|s| !s.url.contains("&id=AAAA") && s.method == "GET"), "no look by ID, and nothing is changed on YouTube: {:?}", g.seen());

    // The encoder's event is removed: not verified, though it still sends.
    lock(&e).event.clear();
    let (_, d, _) = r.get(PAGE).await;
    assert_eq!((&d["expected"]["encoder"]["event"], &d["expected"]["encoder"]["sending"], &d["expected"]["verdict"]), (&json!("unverified"), &json!(true), &json!("live")));

    // A ends and leaves the list: it is asked for once, and is not left standing as live.
    g.script("GET", &active(), vec![items(vec![])]);
    g.script("GET", &by_id(A), vec![items(vec![item(A, "complete", "Sunday Worship")])]);
    r.service().check().await;
    let (_, d, _) = r.get(PAGE).await;
    assert_eq!(d["expected"]["verdict"], json!("ended"));
}

#[tokio::test]
async fn an_old_answer_is_not_verified_and_neither_is_the_comparison() {
    let (r, _g, e) = chosen().await;
    lock(&e).event = A.to_owned();
    let encoders = || relay_module_youtube::expected::Encoders { shown: vec![lock(&e).clone()], hidden: vec![] };
    let x = r.service().expected(now(), &encoders());
    assert_eq!((&x["verdict"], &x["encoder"]["event"]), (&json!("waiting"), &json!("same")));
    let x = r.service().expected(now() + STALE_S + 1.0, &encoders());
    assert_eq!((&x["verdict"], &x["encoder"]["event"]), (&json!("unverified"), &json!("unverified")), "both need a recent answer");
    assert!(x["checked_at"].is_number(), "when it was last checked is still shown");

    // The encoder's half goes old, or away, by itself.
    let words = |change: fn(&mut EncoderSeen)| {
        let mut seen = lock(&e).clone();
        change(&mut seen);
        let x = r.service().expected(now(), &relay_module_youtube::expected::Encoders { shown: vec![seen], hidden: vec![] });
        assert_eq!((&x["verdict"], &x["encoder"]["event"]), (&json!("waiting"), &json!("unverified")));
        x["encoder"]["words"].as_str().unwrap().to_owned()
    };
    assert!(words(|s| s.heard = Some(Duration::from_secs(121))).contains("has not said lately"));
    assert!(words(|s| s.heard = None).contains("has not said lately"));
    assert!(words(|s| s.sending = None).contains("not connected"));
    assert!(words(|s| s.id = "enc_2".into()).contains("gone"), "another encoder is never compared: only the paired one");
}

#[tokio::test]
async fn no_encoder_is_compared_unless_one_is_paired() {
    let (r, _g, e) = chosen().await;
    lock(&e).event = A.to_owned();
    let (_, d, _) = r.put(SAVE, json!({"encoder": ""})).await;
    assert_eq!((&d["expected"]["id"], &d["expected"]["encoder"]), (&json!(A), &Value::Null));
}

#[tokio::test]
async fn what_the_browser_sends_is_checked_and_who_asks_decides_what_is_shown() {
    let (r, g, _e) = chosen().await;
    let (status, _, _) = r.put(SAVE, json!({"id": "CCCCCCCCCC3"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a stream Relay did not read from the channel");
    let (status, _, _) = r.put(SAVE, json!({"encoder": "enc_9"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "an encoder Relay does not know");
    assert_eq!(r.saved()["expected"]["encoder"], json!("enc_1"), "neither changed anything");
    assert!(r.notes().iter().any(|n| n.0 == "youtube.expected" && n.2 == "Sunday Worship"), "the choice is in the audit log");

    r.as_role("viewer");
    let (_, d, _) = r.get(PAGE).await;
    assert!(d.get("choose").is_none() && d["expected"]["id"] == json!(A), "a viewer sees the check and no choices");
    assert_eq!(r.put(SAVE, json!({"id": ""})).await.0, StatusCode::FORBIDDEN);
    // Without the encoder's own permission nothing about it is told.
    lock(&r.board.granted).clear();
    let (_, d, text) = r.get(PAGE).await;
    assert_eq!((&d["expected"]["encoder"]["sending"], &d["expected"]["encoder"]["name"]), (&Value::Null, &json!("")));
    assert!(!text.contains("Stream PC") && !text.contains(B));

    r.as_role("admin");
    g.clear_seen();
    let (_, d, _) = r.put(SAVE, json!({"id": ""})).await;
    assert_eq!((&d["expected"], &r.saved()["expected"]["encoder"]), (&Value::Null, &json!("")), "the check ends");
    assert!(g.seen().is_empty(), "and asks nothing");
}

#[tokio::test]
async fn a_stream_deleted_on_youtube_and_a_spent_allowance_are_told_apart() {
    let (r, g, _e) = chosen().await;
    g.script("GET", &active(), vec![items(vec![]), items(vec![])]);
    g.script("GET", &by_id(A), vec![items(vec![]), (403, json!({"error": {"errors": [{"reason": "quotaExceeded"}]}}))]);
    assert_eq!(check(&r).await["verdict"], json!("missing"));
    check(&r).await;
    assert!(r.service().quota_until() > now(), "the look by ID heeds the shared allowance too");
    g.clear_seen();
    r.service().check().await;
    assert!(g.seen().is_empty(), "nothing is asked until it is back");
    let x = r.service().expected(now() + STALE_S + 1.0, &relay_module_youtube::expected::Encoders::default());
    assert!(x["verdict"] == json!("unverified") && x["words"].as_str().unwrap().contains("daily allowance"), "{x}");
}

#[tokio::test]
async fn a_failed_look_at_the_chosen_stream_does_not_spoil_the_live_status() {
    let (r, g, _e) = chosen().await;
    g.script("GET", &active(), vec![items(vec![])]);
    g.script("GET", &by_id(A), vec![(500, json!({}))]);
    assert_eq!(check(&r).await["verdict"], json!("waiting"), "the last answer stays until it is old");
    let (_, _, text) = r.get(PAGE).await;
    assert!(!text.contains("did not answer as expected"), "the channel itself was read: {text}");
}

#[test]
fn the_looks_relay_takes_by_itself_are_bounded() {
    let b = |state: &str| Broadcast { id: A.into(), title: String::new(), state: state.into(), live: false, started: None, viewers: None, privacy: String::new() };
    let start = 1_000_000.0;
    let mut w = Watch::default();
    assert!(!w.due(start, start, true), "nothing chosen");
    w.follow(A);
    let mut looks = 0;
    // A check a minute, from a day before to a day after.
    for minute in -1440..=1440 {
        let at = start + f64::from(minute) * 60.0;
        w.listed(&[], at);
        if w.due(start, at, false) {
            assert!(minute == -1440 || (start - BEFORE_S..=start + AFTER_S).contains(&at));
            w.looking(at);
            w.answer(A, Some(&b("ready")), at);
            looks += 1;
        }
    }
    // One when it was chosen, then every 5 minutes from 60 before to 180 after: 240 / 5 + 1 = 49.
    assert_eq!((looks, LOOK_EVERY_S), (1 + 49, 300.0));
    assert!(w.due(start, start + 2.0 * AFTER_S, true), "Check now still asks");
    w.answer(A, Some(&b("complete")), start);
    assert!(!w.due(start, start + LOOK_EVERY_S, false), "an ended stream is not asked about again");
    assert!(!Watch::default().due(0.0, 0.0, false));
}

#[tokio::test]
async fn settings_saved_before_this_load_unchanged_and_ask_nothing_more() {
    let g = google().await;
    let r = rig(&g).await;
    r.connect(CLOUD_SCOPE);
    r.save(json!({"live_s": 90}));
    g.script("GET", &active(), vec![items(vec![])]);
    r.service().check().await;
    assert_eq!(g.seen().len(), 1, "the one check it made before");
    let (_, d, _) = r.get(PAGE).await;
    assert_eq!((&d["expected"], &d["settings"]["live_s"]), (&Value::Null, &json!(90)));
    assert!(d["settings"].get("expected").is_none(), "it has its own read");
}

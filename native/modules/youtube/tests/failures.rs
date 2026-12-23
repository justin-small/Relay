#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! What goes wrong is said, retried and does not stop the rest (#1060, #1063): binding, moved services, refused broadcasts, stale answers, rate limits,
//! Planning Center being away, module health, checking when another stream goes live, and an account that cannot be saved.

mod fake;

use std::sync::atomic::Ordering;

use axum::http::StatusCode;
use fake::{google, lock, now, rig, rig_with, tuning, until, Google, Rig, API, CLOUD_SCOPE};
use relay_core::caps::StreamEntry;
use relay_core::{HealthState, SettingsStore};
use relay_module_youtube::schedule::{local, pick, title_for, Cand, Problem, Svc, NO_PC};
use relay_module_youtube::service::{Waits, SLOW};
use relay_module_youtube::Tuning;
use serde_json::{json, Value};

const ZONE: &str = "America/New_York";

fn upcoming() -> String {
    format!("{API}/liveBroadcasts?part=id,snippet,status,contentDetails&broadcastStatus=upcoming")
}

fn active() -> String {
    format!("{API}/liveBroadcasts?part=id,snippet,status&broadcastStatus=active")
}

fn insert() -> String {
    format!("{API}/liveBroadcasts?part=id,snippet,status,contentDetails")
}

fn bind() -> String {
    format!("{API}/liveBroadcasts/bind")
}

fn item(id: &str, title: &str, start: f64) -> Value {
    json!({"id": id, "snippet": {"title": title, "scheduledStartTime": relay_core::timewin::iso(start as i64)}, "status": {"privacyStatus": "public"}, "contentDetails": {}})
}

fn refusal(status: u16, reason: &str) -> (u16, Value) {
    (status, json!({"error": {"errors": [{"reason": reason}]}}))
}

fn link() -> Value {
    json!({"id": "l1", "channel_id": "25769", "channel": "Live", "episode_id": "533082", "episode": "Sunday Morning", "slot": 0, "match": "next", "video": "", "auto": true})
}

async fn scheduled() -> (Rig, Google) {
    let g = google().await;
    let r = rig(&g).await;
    r.store.replace("timezone", &json!(ZONE)).unwrap();
    r.connect(CLOUD_SCOPE);
    (r, g)
}

/// A weekly rule for a service `minutes` from now.
fn rule_in(id: &str, minutes: f64) -> Value {
    let (date, minute) = local(now() + minutes * 60.0, ZONE);
    json!({"id": id, "day": date.weekday(), "time": format!("{:02}:{:02}", minute / 60, minute % 60), "name": id})
}

/// A schedule that follows one plan, and that plan's start.
fn plan_schedule(r: &Rig) -> f64 {
    let at = (now() + 3.0 * 86400.0).floor();
    r.save(json!({"schedule": {"on": true, "days_from": "sunday", "title": "{title}", "plan_types": ["671659"]}}));
    set_plan(r, at);
    at
}

fn set_plan(r: &Rig, at: f64) {
    lock(&r.plan.plans).insert("671659".into(), vec![json!({"id": "77", "title": "Advent", "series_title": "", "sort_date": at, "times": []})]);
}

fn problem(r: &Rig) -> String {
    r.planner().snapshot()["problem"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_broadcast_that_could_not_be_bound_is_bound_at_a_later_run() {
    let (r, g) = scheduled().await;
    r.save(json!({"schedule": {"on": true, "days_from": "sunday", "days_ahead": 1, "stream_id": "gone", "rules": [rule_in("svc", 120.0)]}}));
    g.script("GET", &upcoming(), vec![(200, json!({"items": []}))]);
    g.script("POST", &insert(), vec![(200, json!({"id": "made0000001"}))]);
    g.script("POST", &bind(), vec![refusal(404, "liveStreamNotFound"), refusal(404, "liveStreamNotFound")]);
    r.planner().run(false, false).await;
    assert_eq!(r.planner().stored().created.values().next().unwrap()["unbound"], json!(true), "remembered as not bound");
    assert!(problem(&r).contains("no longer exists"), "says the key is gone: {}", problem(&r));
    assert_eq!((r.health().state, r.planner().snapshot()["upcoming"][0]["bound"].clone()), (HealthState::Warn, json!(false)));

    g.script("GET", &upcoming(), vec![(200, json!({"items": [item("made0000001", "svc", now() + 7200.0)]})); 2]);
    r.planner().run(false, false).await;
    assert!(problem(&r).contains("no stream key"), "still raised while it does not hold: {}", problem(&r));

    g.clear_seen();
    g.script("POST", &bind(), vec![(200, json!({}))]);
    r.planner().run(false, false).await;
    assert!(g.seen().iter().any(|s| s.url.contains("id=made0000001&streamId=gone")), "bound again, and only that: {:?}", g.seen());
    assert_eq!(g.seen().iter().filter(|s| s.method == "POST").count(), 1);
    assert_eq!((problem(&r).as_str(), r.planner().stored().created.values().next().unwrap().get("unbound")), ("", None));
}

#[tokio::test]
async fn a_moved_service_moves_the_broadcast_relay_made() {
    let (r, g) = scheduled().await;
    let at = plan_schedule(&r);
    g.script("GET", &upcoming(), vec![(200, json!({"items": []}))]);
    g.script("POST", &insert(), vec![(200, json!({"id": "made0000001"}))]);
    r.planner().run(false, false).await;

    let later = at + 3600.0;
    set_plan(&r, later);
    g.clear_seen();
    g.script("GET", &upcoming(), vec![(200, json!({"items": [item("made0000001", "Advent", at)]}))]);
    g.script("GET", &format!("{API}/liveBroadcasts?part=snippet&id=made0000001"), vec![(200, json!({"items": [{"snippet": {"title": "Advent", "description": "Edited in Studio"}}]}))]);
    g.script("PUT", &format!("{API}/liveBroadcasts?part=snippet"), vec![(200, json!({}))]);
    r.planner().run(false, false).await;
    let put = g.seen().into_iter().find(|s| s.method == "PUT").expect("updated");
    assert_eq!(put.json["snippet"]["scheduledStartTime"], json!(relay_core::timewin::iso(later as i64)));
    assert_eq!(put.json["snippet"]["description"], json!("Edited in Studio"), "what was edited is kept");
    assert_eq!(r.planner().stored().created["plan:77"]["at"], json!(later));
    assert_eq!(problem(&r), "");

    // Cancelled: the broadcast stays on the channel, and the page says so.
    lock(&r.plan.plans).clear();
    g.script("GET", &upcoming(), vec![(200, json!({"items": [item("made0000001", "Advent", later)]}))]);
    r.planner().run(false, false).await;
    assert!(problem(&r).contains("cancelled or moved"), "{}", problem(&r));

    // Looking fewer days ahead is not a cancellation.
    r.put("/api/admin/youtube/schedule", json!({"days_ahead": 1})).await;
    g.script("GET", &upcoming(), vec![(200, json!({"items": [item("made0000001", "Advent", later)]}))]);
    r.planner().run(false, false).await;
    assert_eq!(problem(&r), "");
}

#[tokio::test]
async fn a_moved_service_whose_broadcast_relay_only_took_is_reported_not_changed() {
    let (r, g) = scheduled().await;
    let at = plan_schedule(&r);
    g.script("GET", &upcoming(), vec![(200, json!({"items": [item("studio0001", "By hand", at)]})); 2]);
    r.planner().run(false, false).await;
    set_plan(&r, at + 7200.0);
    r.planner().run(false, false).await;
    assert!(g.seen().iter().all(|s| s.method == "GET"), "nothing changed on YouTube");
    assert!(problem(&r).contains("change its time in YouTube Studio"), "{}", problem(&r));
}

#[tokio::test]
async fn one_refused_broadcast_does_not_stop_the_next_or_the_links() {
    let (r, g) = scheduled().await;
    r.save(json!({"schedule": {"on": true, "days_from": "sunday", "days_ahead": 1, "rules": [rule_in("first", 60.0), rule_in("second", 180.0)]}, "links": [link()]}));
    g.script("GET", &upcoming(), vec![(200, json!({"items": []}))]);
    g.script("POST", &insert(), vec![refusal(400, "invalidTitle"), (200, json!({"id": "made0000002"}))]);
    r.planner().run(true, false).await;
    assert_eq!(r.planner().stored().created.len(), 1, "the second is made");
    assert!(problem(&r).starts_with("Relay could not schedule first on "), "names the service: {}", problem(&r));
    assert_eq!(lock(&r.plan.writes).last().unwrap().1, "https://www.youtube.com/watch?v=made0000002", "and its link is sent");

    let svc = Svc { key: String::new(), name: "Faith > Fear".to_owned(), start: now(), title: "<>".to_owned() };
    assert_eq!(title_for("Faith <b> Fear", &svc, ZONE), "Faith b Fear", "no angle brackets");
    assert_eq!(title_for("{title}", &svc, ZONE), "Faith  Fear", "an empty title falls back to the name");
}

#[tokio::test]
async fn an_answer_that_is_old_or_cannot_be_asked_for_is_neither_on_nor_off_air() {
    let g = google().await;
    let r = rig_with(Tuning { waits: Waits { stale_checks: 0.001, step_s: 0.01, ..Waits::default() }, ..tuning(&g) }).await;
    r.connect(CLOUD_SCOPE);
    g.script("GET", &active(), vec![(200, json!({"items": []}))]);
    r.service().check().await;
    assert_eq!(r.entry().unwrap().on_air, Some(false), "a fresh answer");
    // A spent quota: nothing is asked, and once the answer is old it is not repeated.
    r.service().set_quota_until(now() + 3600.0);
    assert!(until(3.0, || {
        r.service().publish();
        r.entry().unwrap().on_air.is_none()
    })
    .await);

    let (r, g) = scheduled().await;
    r.save(json!({"account": fake::account(CLOUD_SCOPE, "cloud").replace("\"expires_at\":", "\"expires_at\":1.0,\"was\":")}));
    g.script("POST", "/cloud/v1/oauth/google/refresh", vec![(400, json!({"error": "invalid_grant"}))]);
    r.service().check().await;
    assert_eq!(r.entry().unwrap().on_air, None, "signed out is not off air");
}

#[tokio::test]
async fn a_short_rate_limit_waits_minutes_says_why_and_a_new_sign_in_clears_it() {
    let (r, g) = scheduled().await;
    g.script("GET", &active(), vec![refusal(403, "rateLimitExceeded")]);
    r.service().check().await;
    let wait = r.service().next_wait(now());
    assert!(wait > 0.0 && wait <= 300.0, "minutes, not until midnight: {wait}");
    assert_eq!(r.service().health(), ("warn", SLOW.to_owned()));
    for path in ["/api/admin/youtube/check", "/api/admin/youtube/schedule/check"] {
        let (s, d, _) = r.post(path, json!({})).await;
        assert_eq!((s, d["error"].as_str().unwrap().contains("did not ask YouTube")), (StatusCode::TOO_MANY_REQUESTS, true), "{path}");
    }
    g.script("POST", "/revoke", vec![(200, json!({}))]);
    r.post("/api/admin/youtube/account/disconnect", json!({})).await;
    assert_eq!(r.service().waiting(now()), None, "another account is not held to it");

    r.connect(CLOUD_SCOPE);
    g.script("GET", &upcoming(), vec![refusal(403, "userRateLimitExceeded")]);
    r.planner().run(false, true).await;
    assert_eq!(problem(&r), Problem::key("rate").words());
    assert!(r.service().quota_until() <= now() + 300.0);
}

#[tokio::test]
async fn planning_center_being_away_is_a_problem_the_module_health_shows() {
    let (r, g) = scheduled().await;
    r.save(json!({"schedule": {"on": true, "days_from": "sunday", "plan_types": ["671659"]}}));
    r.plan.off.store(true, Ordering::Relaxed);
    g.script("GET", &upcoming(), vec![(200, json!({"items": []}))]);
    assert_eq!(r.health().state, HealthState::Idle);
    r.planner().run(false, false).await;
    assert_eq!(problem(&r), NO_PC);
    let health = r.health();
    assert_eq!((health.state, health.detail.to_string()), (HealthState::Warn, NO_PC.to_owned()));
}

#[tokio::test]
async fn another_stream_going_live_brings_a_check() {
    let g = google().await;
    let r = rig(&g).await;
    r.connect(CLOUD_SCOPE);
    g.script("GET", &active(), vec![(200, json!({"items": []})); 3]);
    r.start().await;
    assert!(until(3.0, || r.entry().is_some()).await, "the first check; the next is ten minutes off");
    lock(&r.streams.entries).insert("obs_a".into(), StreamEntry { label: "OBS".into(), on_air: Some(true), health: "ok".into(), ..Default::default() });
    assert!(until(3.0, || g.seen().iter().filter(|s| s.url.contains("broadcastStatus=active")).count() >= 2).await, "OBS on air: checked again");
    r.stop().await;
}

#[tokio::test]
async fn a_failed_first_check_is_tried_again_soon() {
    let g = google().await;
    let r = rig_with(Tuning { waits: Waits { retry_s: 0.05, step_s: 0.01, ..Waits::default() }, ..tuning(&g) }).await;
    r.connect(CLOUD_SCOPE);
    r.save(json!({"links": [link()]}));
    r.start().await;
    // Nothing is scripted, so every call fails: each half asks again without waiting its usual time.
    let asked = |what: &str| g.seen().iter().filter(|s| s.url.contains(what)).count();
    assert!(until(3.0, || asked("broadcastStatus=active") >= 2 && asked("broadcastStatus=upcoming") >= 2).await);
    r.stop().await;
}

#[tokio::test]
async fn the_next_broadcast_is_not_one_that_never_started() {
    let cand = |id: &str, start: f64| Cand { id: id.to_owned(), title: String::new(), start: Some(start), privacy: String::new(), bound: true, live: false };
    let at = now();
    let list = [cand("abandoned", at - 7200.0), cand("justdue", at - 600.0), cand("later", at + 600.0)];
    assert_eq!(pick(&link(), &list, ZONE, at).unwrap().id, "justdue");
}

#[tokio::test]
async fn an_account_that_cannot_be_saved_says_so_and_keeps_its_access() {
    let (r, g) = scheduled().await;
    r.store.refuse_writes(usize::MAX);
    let (_, d, _) = r.post("/api/admin/youtube/account/disconnect", json!({})).await;
    assert_eq!((&d["ok"], &d["state"]), (&json!(false), &json!("connected")));
    assert!(d["message"].as_str().unwrap().contains("could not save"), "{d}");
    assert!(g.seen().is_empty(), "access is not revoked while the account stays");

    let g = google().await;
    let r = rig(&g).await;
    r.save(json!({"client_id": "c.apps.googleusercontent.com", "client_secret": "s"}));
    r.store.refuse_writes(usize::MAX);
    g.script("POST", "/device/code", vec![(200, json!({"device_code": "d", "user_code": "U", "verification_url": "https://www.google.com/device", "expires_in": 600, "interval": 0.01}))]);
    g.script("POST", "/token", vec![(200, json!({"access_token": "a", "refresh_token": "b", "expires_in": 3600}))]);
    g.script("GET", &format!("{API}/channels"), vec![(200, json!({"items": [{"id": "UC", "snippet": {"title": "Grace"}}]}))]);
    g.script("POST", "/revoke", vec![(200, json!({}))]);
    r.post("/api/admin/youtube/account/connect", json!({})).await;
    assert!(until(3.0, || r.service().account.status()["message"].as_str().is_some_and(|m| m.contains("could not save"))).await);
    assert_eq!(r.service().account.status()["state"], json!("disconnected"));
}

/// TEST-05: a save the store refused is never answered as saved, and changes nothing.
#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let g = google().await;
    let r = rig(&g).await;
    // Disconnecting the account is in `an_account_that_cannot_be_saved_says_so_and_keeps_its_access` above.
    for uri in ["/api/admin/youtube/settings", "/api/admin/youtube/schedule", "/api/admin/youtube/links"] {
        let before = r.store.all();
        r.store.refuse_next_write();
        let (code, said, _) = r.put(uri, serde_json::json!({})).await;
        r.store.assert_refused(&before, code, &said);
    }
}

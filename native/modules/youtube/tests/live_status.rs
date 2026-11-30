//! `tests/test_youtube.py` against a fake Google on real sockets: connecting the channel (relay-cloud and the device flow, #304), reading live broadcasts and
//! viewers into the shared stream status, quota and refusals, how often it checks, the admin routes and what the browser may see, and switching the module off
//! and on while Relay runs.

mod fake;

use axum::http::StatusCode;
use fake::{account, google, lock, rig, until, Google, Rig, API};
use relay_module_youtube::account::{Tokens, CLOUD_DOWN};
use relay_module_youtube::service::{quota_reset, DEVICE_SCOPE, UNREACHABLE};
use relay_core::HealthState;
use serde_json::{json, Value};

fn list() -> String {
    format!("{API}/liveBroadcasts?part=id,snippet,status&broadcastStatus=active&broadcastType=all&maxResults=5")
}

fn broadcast(id: &str, state: &str, title: &str, start: &str) -> Value {
    json!({"id": id, "snippet": {"title": title, "actualStartTime": start}, "status": {"lifeCycleStatus": state, "privacyStatus": "public"}})
}

const CHURCH: &str = "church.apps.googleusercontent.com";

/// A rig with the church's own Google app saved and the channel connected through it (the device flow).
async fn connected() -> (Rig, Google) {
    let g = google().await;
    let r = rig(&g).await;
    r.save(json!({"client_id": CHURCH, "client_secret": "church-app-secret", "account": account(DEVICE_SCOPE, "device")}));
    (r, g)
}

#[tokio::test]
async fn not_connected_asks_nothing_and_connect_without_the_cloud_says_so() {
    let g = google().await;
    let r = rig(&g).await;
    r.service().check().await;
    assert!(r.entry().is_none(), "no stream status entry");
    assert_eq!(r.service().health(), ("idle", "Not connected. Press Connect on the YouTube page.".to_owned()));
    assert_eq!(r.health().state, HealthState::Idle);
    let (_, d, _) = r.post("/api/admin/youtube/account/connect", json!({})).await;
    assert_eq!((&d["ok"], &d["error"]), (&json!(false), &json!(CLOUD_DOWN)), "relay-cloud not answering: a fixed sentence");
    let urls: Vec<(String, String)> = g.seen().into_iter().map(|s| (s.method, s.url)).collect();
    assert_eq!(urls, [("POST".to_owned(), "/cloud/v1/oauth/google/start".to_owned())], "without the church's app, Connect asks relay-cloud");
}

#[tokio::test]
async fn connecting_with_the_churchs_own_app_goes_through_the_device_flow() {
    let g = google().await;
    let r = rig(&g).await;
    r.save(json!({"client_id": CHURCH, "client_secret": "church-app-secret"}));
    g.script("POST", "/device/code", vec![(200, json!({"device_code": "d", "user_code": "WXYZ-1234", "verification_url": "https://www.google.com/device", "expires_in": 600, "interval": 0.01}))]);
    g.script("POST", "/token", vec![(200, json!({"access_token": "yt-access", "refresh_token": "yt-refresh", "expires_in": 3600, "scope": DEVICE_SCOPE}))]);
    g.script("GET", &format!("{API}/channels"), vec![(200, json!({"items": [{"id": "UCgrace", "snippet": {"title": "Grace Church"}}]}))]);
    let polled = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = std::sync::Arc::clone(&polled);
    r.service().account.set_on_change(Some(std::sync::Arc::new(move || {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    })));

    let (_, d, text) = r.post("/api/admin/youtube/account/connect", json!({})).await;
    assert_eq!((&d["ok"], &d["state"], &d["code"], &d["url"]), (&json!(true), &json!("waiting"), &json!("WXYZ-1234"), &json!("https://www.google.com/device")), "the code to enter");
    assert!(!text.contains("church-app-secret") && !text.contains("\"d\""), "no secret and no device code in what the page reads");
    assert!(until(3.0, || r.service().account.status()["state"] == json!("connected")).await, "connected once the code was entered");
    let st = r.service().account.status();
    assert_eq!((&st["account"], &st["scopes"], &st["connected_by"]), (&json!("Grace Church"), &json!([DEVICE_SCOPE]), &json!("Pat Owner")), "the channel, what was granted, who connected it");

    let seen = g.seen();
    assert_eq!(seen[0].form["client_id"], CHURCH, "asked with the church's client id");
    assert_eq!(seen[0].form["scope"], DEVICE_SCOPE, "device sign-in asks for the scope Google allows there that can schedule");
    assert_eq!((seen[1].form["client_secret"].as_str(), seen[1].form["grant_type"].as_str()), ("church-app-secret", "urn:ietf:params:oauth:grant-type:device_code"), "the token exchange used the church's secret");
    assert_eq!(seen[2].bearer, "yt-access", "the channel was read with the new token");
    assert_eq!(polled.load(std::sync::atomic::Ordering::SeqCst), 1, "connecting asks the service to check now");
    let stored = r.saved()["account"].as_str().unwrap().to_owned();
    assert!(stored.contains("yt-refresh"), "the tokens are in the account setting, which the server seals");
    let page = r.get("/api/admin/youtube").await;
    assert!(!page.2.contains("yt-refresh") && !page.2.contains("church-app-secret") && !page.2.contains("yt-access"), "never in what the admin page reads");
    assert!(r.board.records.lock().unwrap().iter().any(|n| n.0 == "youtube.connect" && n.2 == "Grace Church"), "connecting is in the audit log");
}

#[tokio::test]
async fn an_account_with_no_channel_and_an_error_reading_it_are_fixed_sentences() {
    let (r, g) = connected().await;
    let tokens = Tokens { access_token: "t".into(), ..Tokens::default() };
    let provider = r.service().account.provider();
    g.script("GET", &format!("{API}/channels"), vec![(200, json!({"items": []})), (403, json!({}))]);
    assert_eq!(provider.identity(&tokens).await.unwrap_err().message(), "That Google account has no YouTube channel. Sign in with the church's channel.");
    assert_eq!(provider.identity(&tokens).await.unwrap_err().message(), "YouTube did not say which channel this is. Try again.");
}

#[tokio::test]
async fn connected_not_live_then_live_with_viewers_on_the_status_view() {
    let (r, g) = connected().await;
    g.script("GET", &list(), vec![(200, json!({"items": []}))]);
    r.service().check().await;
    let seen = g.seen();
    assert_eq!(seen.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(), [list().as_str()], "one call");
    assert_eq!(seen[0].bearer, "yt-access", "with the bearer token");
    let e = r.entry().unwrap();
    assert_eq!((e.label.as_str(), e.on_air, e.health.as_str(), e.viewers), ("YouTube", Some(false), "idle", None), "published off air");
    assert_eq!(r.service().health(), ("idle", "Connected; not live.".to_owned()));
    assert_eq!(r.service().next_wait(fake::now()), 600.0, "waits the idle time");
    assert_eq!(r.health().state, HealthState::Idle);

    g.clear_seen();
    g.script("GET", &list(), vec![(200, json!({"items": [broadcast("vid1", "live", "Sunday Worship", "2026-11-15T15:00:00Z"), broadcast("vid2", "testing", "Backup feed", "")]}))]);
    g.script("GET", &format!("{API}/videos"), vec![(200, json!({"items": [{"id": "vid1", "liveStreamingDetails": {"concurrentViewers": "142"}}]}))]);
    r.service().check().await;
    assert_eq!(g.seen()[1].url, format!("{API}/videos?part=liveStreamingDetails&id=vid1"), "asked for the viewers of the live one only");
    let e = r.entry().unwrap();
    assert_eq!((e.on_air, e.health.as_str(), e.viewers, e.live_since), (Some(true), "ok", Some(142), Some(1_794_754_800.0)), "on air, since the broadcast started");
    assert!(e.detail.contains("Sunday Worship"), "titles only in the admin detail");
    assert_eq!(r.service().health(), ("ok", "Live: Sunday Worship".to_owned()));
    assert_eq!(r.health().state, HealthState::Ok);
    let snap = r.service().snapshot();
    let states: Vec<&Value> = snap["broadcasts"].as_array().unwrap().iter().map(|b| &b["state"]).collect();
    assert_eq!(states, [&json!("live"), &json!("testing")], "two broadcasts");
    assert_eq!(snap["broadcasts"][0]["studio"], json!("https://studio.youtube.com/video/vid1/livestreaming"));
    assert_eq!(snap["broadcasts"][0]["watch"], json!("https://www.youtube.com/watch?v=vid1"));
    assert_eq!(r.service().next_wait(fake::now()), 60.0, "waits the live time");

    g.script("GET", &list(), vec![(200, json!({"items": [broadcast("vid1", "live", "Sunday Worship", "2026-11-15T15:00:00Z")]}))]);
    g.script("GET", &format!("{API}/videos"), vec![(200, json!({"items": [{"id": "vid1", "liveStreamingDetails": {}}]}))]);
    r.service().check().await;
    let e = r.entry().unwrap();
    assert_eq!((e.viewers, e.on_air), (None, Some(true)), "live with no viewer count: still on air");

    g.script("GET", &list(), vec![(200, json!({"items": []}))]);
    r.service().check().await;
    assert_eq!(r.service().next_wait(fake::now()), 600.0, "idle");
    lock(&r.streams.entries).insert("obs_a".into(), relay_core::caps::StreamEntry { label: "OBS Studio".into(), on_air: Some(true), health: "ok".into(), ..Default::default() });
    assert_eq!(r.service().next_wait(fake::now()), 60.0, "another stream on air (OBS): check as often as when live");
}

#[tokio::test]
async fn refusals_are_fixed_sentences_and_quota_stops_the_asking() {
    let (r, g) = connected().await;
    g.script("GET", &list(), vec![(401, json!({"error": {"code": 401}}))]);
    r.service().check().await;
    assert_eq!(r.service().health(), ("warn", "YouTube refused Relay's sign-in. Relay will try again.".to_owned()), "401");
    g.script("POST", "/token", vec![(200, json!({"access_token": "yt-access-2", "expires_in": 3600}))]);
    g.script("GET", &list(), vec![(200, json!({"items": []}))]);
    r.service().check().await;
    assert_eq!(r.service().health(), ("idle", "Connected; not live.".to_owned()), "refreshed and fine");
    assert_eq!(g.seen().last().unwrap().bearer, "yt-access-2", "used the new token");

    let quota = (403, json!({"error": {"code": 403, "errors": [{"reason": "quotaExceeded", "message": "<b>quota</b>"}]}}));
    g.script("GET", &list(), vec![quota]);
    r.service().check().await;
    let (level, text) = r.service().health();
    assert_eq!(level, "warn");
    assert!(text.contains("daily allowance") && !text.contains("<b>"), "{text}");
    let wait = r.service().next_wait(fake::now());
    assert!(wait > 0.0 && wait <= 25.0 * 3600.0, "waits until after midnight Pacific time: {wait}");
    let n = g.seen().len();
    r.service().check().await;
    assert_eq!(g.seen().len(), n, "asks nothing while the quota is used up");
    assert_eq!(quota_reset(1_763_218_800.0), 1_763_280_300.0, "the reset is just after midnight Pacific (08:05 UTC)");
    r.service().set_quota_until(0.0);

    for (status, reason, want) in [
        (403, "insufficientPermissions", "YouTube did not give Relay permission to read the channel. Press Connect again."),
        (403, "liveStreamingNotEnabled", "This channel cannot go live yet (live streaming is not switched on in YouTube Studio)."),
    ] {
        g.script("GET", &list(), vec![(status, json!({"error": {"errors": [{"reason": reason}]}}))]);
        r.service().check().await;
        assert_eq!(r.service().health().1, want, "{reason}");
    }
    g.script("GET", &list(), vec![(500, json!({"error": {"message": "backend <error>"}}))]);
    r.service().check().await;
    assert_eq!(r.service().health(), ("warn", "YouTube did not answer as expected. Relay will try again.".to_owned()), "other");
    r.service().check().await; // nothing scripted: cannot reach
    assert_eq!(r.service().health(), ("warn", UNREACHABLE.to_owned()), "unreachable");
    assert_eq!(r.entry().unwrap().health, "warn", "the status view shows the warning");
    assert_eq!(r.health().state, HealthState::Warn);
}

#[tokio::test]
async fn a_revoked_account_asks_to_sign_in_again() {
    let (r, g) = connected().await;
    r.save(json!({"account": account(DEVICE_SCOPE, "device").replace("\"expires_at\":", "\"expires_at\":1.0,\"was\":")}));
    g.script("POST", "/token", vec![(400, json!({"error": "invalid_grant"}))]);
    r.service().check().await;
    assert_eq!(r.service().health(), ("warn", "YouTube needs signing in again.".to_owned()));
    assert_eq!(r.health().state, HealthState::Warn);
    assert_eq!(r.entry().unwrap().health, "warn", "the status view warns");
    assert_eq!(r.service().account.status()["state"], json!("sign_in"));
    assert!(until(3.0, || r.board.records.lock().unwrap().iter().any(|n| n.0 == "youtube.signed_out")).await, "and the audit log says so");
}

#[tokio::test]
async fn the_admin_routes_and_what_the_browser_may_see() {
    let (r, g) = connected().await;
    let a = "/api/admin/youtube";
    let (s, body, text) = r.get(a).await;
    assert_eq!((s, &body["account"]["state"], &body["health"]["level"]), (StatusCode::OK, &json!("connected"), &json!("idle")));
    assert!(!text.contains("church-app-secret") && !text.contains("yt-refresh"), "no secret in the read");
    r.as_role("viewer");
    assert_eq!(r.get(a).await.0, StatusCode::OK, "a viewer reads");
    assert_eq!(r.put(&format!("{a}/settings"), json!({"live_s": 45})).await.0, StatusCode::FORBIDDEN, "a viewer cannot change settings");
    assert_eq!(r.post(&format!("{a}/account/connect"), json!({})).await.0, StatusCode::FORBIDDEN, "a viewer cannot connect");
    assert_eq!(r.post(&format!("{a}/check"), json!({})).await.0, StatusCode::FORBIDDEN, "a viewer cannot check");
    assert_eq!(r.get(&format!("{a}/account")).await.1["account"], json!("Grace Church"), "a viewer reads the account");
    r.as_role("admin");

    let (s, d, _) = r.put(&format!("{a}/settings"), json!({"live_s": 45, "idle_s": 900, "client_id": CHURCH, "client_secret": ""})).await;
    assert_eq!((s, &d["settings"]["live_s"], &d["settings"]["idle_s"]), (StatusCode::OK, &json!(45), &json!(900)), "saved");
    assert_eq!(r.saved()["client_secret"], json!("church-app-secret"), "a blank secret keeps the saved one");
    assert_eq!(d["settings"]["client_secret_set"], json!(true));
    let (s, d, _) = r.put(&format!("{a}/settings"), json!({"client_id": "not-a-google-id"})).await;
    assert_eq!((s, &d["error"]), (StatusCode::BAD_REQUEST, &json!("That is not a Google client ID: it ends in .apps.googleusercontent.com.")));
    assert_eq!(r.put(&format!("{a}/settings"), json!([1])).await.0, StatusCode::UNPROCESSABLE_ENTITY, "a body that is not an object");
    let (_, d, text) = r.put(&format!("{a}/settings"), json!({"clear_client": true})).await;
    assert_eq!((r.saved()["client_id"].clone(), r.saved()["client_secret"].clone()), (json!(""), json!("")), "back to Relay's app");
    assert!(!text.contains("builtin") && d["settings"]["client_secret_set"] == json!(false));
    let notes = r.notes();
    let own: Vec<&Option<Value>> = notes.iter().filter(|n| n.0 == "youtube.client").map(|n| &n.3).collect();
    assert_eq!(own, [&Some(json!({"own_app": false}))], "only a change of the app is written, and it says whether it is the church's own, never the secret");

    // Connect with Relay's own app: a link through relay-cloud, and no poll secret for the page.
    g.script("POST", "/cloud/v1/oauth/google/start", vec![(201, json!({"session": "S".repeat(43), "poll": "P".repeat(43), "expires_in": 900, "interval": 2, "url": "https://accounts.google.com/o/oauth2/v2/auth?state=x"}))]);
    let (_, d, text) = r.post(&format!("{a}/account/connect"), json!({})).await;
    assert_eq!((&d["ok"], &d["state"], &d["code"], &d["url"]), (&json!(true), &json!("waiting"), &json!(""), &json!("https://accounts.google.com/o/oauth2/v2/auth?state=x")), "a link through relay-cloud");
    assert!(!text.contains(&"P".repeat(43)), "the poll secret is not in what the page reads");
    assert_eq!(g.seen().last().unwrap().form["scopes"], fake::CLOUD_SCOPE, "asked for the scope relay-cloud allows");
    let (_, d, _) = r.post(&format!("{a}/account/cancel"), json!({})).await;
    assert_eq!((&d["ok"], &d["state"]), (&json!(true), &json!("connected")), "cancelled: the connected account is as it was");

    g.script("POST", "/revoke", vec![(200, json!({}))]);
    let (_, d, _) = r.post(&format!("{a}/account/disconnect"), json!({})).await;
    assert_eq!((&d["ok"], &d["state"]), (&json!(true), &json!("disconnected")), "disconnected");
    assert_eq!(g.seen().last().unwrap().form, [("token".to_owned(), "yt-refresh".to_owned())].into(), "revoked the refresh token");
    assert_eq!(r.saved()["account"], json!(""), "and forgotten");
    r.service().check().await;
    assert!(r.entry().is_none(), "disconnected: off the status view");
    let actions: Vec<String> = r.notes().into_iter().map(|n| n.0).collect();
    for want in ["youtube.connect_start", "youtube.disconnect"] {
        assert!(actions.iter().any(|x| x == want), "{want} is in the audit log: {actions:?}");
    }
    let off = r.notes().into_iter().find(|n| n.0 == "youtube.disconnect").unwrap();
    assert_eq!((off.2.as_str(), &off.3), ("Grace Church", &Some(json!({"revoked": true}))));

    let (s, d, _) = r.post(&format!("{a}/check"), json!({})).await;
    assert_eq!((s, &d["account"]["state"]), (StatusCode::OK, &json!("disconnected")), "Check now answers with the state");
}

#[tokio::test]
async fn switching_off_stops_the_asking_and_clears_the_status_and_on_again_resumes() {
    let (r, g) = connected().await;
    g.script("GET", &list(), vec![(200, json!({"items": [broadcast("vid1", "live", "Sunday Worship", "2026-11-15T15:00:00Z")]})); 3]);
    g.script("GET", &format!("{API}/videos"), vec![(200, json!({"items": [{"id": "vid1", "liveStreamingDetails": {"concurrentViewers": "7"}}]})); 3]);
    r.start().await;
    assert!(until(3.0, || r.entry().is_some_and(|e| e.viewers == Some(7))).await, "started: it reads the channel and publishes");
    assert!(r.service().running());
    r.stop().await;
    assert!(r.entry().is_none(), "stop clears the status view");
    assert!(!r.service().running(), "and ends the task");
    let after = g.seen().len();
    // allow-sleep: shows that nothing more is sent once the module is off
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(g.seen().len(), after, "off: it asks Google nothing");
    r.start().await;
    assert!(until(3.0, || g.seen().len() > after).await, "switched on again, it asks again");
    r.stop().await;
}

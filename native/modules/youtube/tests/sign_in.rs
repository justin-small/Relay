#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The shared sign-in (`relay_core::oauth`, #1130) as YouTube uses it: an install connected before it stays connected, only someone who may connect sees a
//! waiting sign-in, nothing prints a token, and a disconnect during a refresh stays a disconnect.

mod fake;

use axum::http::StatusCode;
use fake::{google, lock, now, rig, until, API};
use relay_module_youtube::account::{Client, Tokens};
use serde_json::{json, Value};

/// The `account` setting as builds before the shared helper wrote it, spelled out so that a change of the shape fails here. `expires` in the past makes
/// Relay refresh.
fn stored(via: &str, expires: f64) -> String {
    format!(
        r#"{{"tokens":{{"access_token":"old-access","refresh_token":"old-refresh","expires_at":{expires},"scope":"https://www.googleapis.com/auth/youtube.force-ssl","extra":{{}}}},"id":"UCgrace","name":"Grace Church","via":"{via}","connected_at":1700000000,"connected_by":"Pat Owner"}}"#
    )
}

#[tokio::test]
async fn an_account_connected_before_the_shared_helper_stays_connected() {
    for (via, refresh_at) in [("cloud", "/cloud/v1/oauth/google/refresh"), ("device", "/token")] {
        let g = google().await;
        let r = rig(&g).await;
        // The same settings key and field, still sealed on disk.
        assert!(relay_core::Module::secret_settings(&*r.module).contains(&"account"));
        r.save(json!({"client_id": "church.apps.googleusercontent.com", "client_secret": "s", "account": stored(via, now() + 7200.0)}));
        let account = &r.service().account;
        let st = account.status();
        assert_eq!((&st["state"], &st["account"], &st["connected_at"], &st["connected_by"]), (&json!("connected"), &json!("Grace Church"), &json!(1_700_000_000), &json!("Pat Owner")), "{via}");
        assert_eq!(account.token().await.unwrap(), "old-access", "{via}: the stored token is used");
        assert!(g.seen().is_empty(), "{via}: with no sign-in of any kind");

        // Its refresh token still goes to the app that issued it, and a rotated one is kept in the same shape.
        r.save(json!({"account": stored(via, 1.0)}));
        g.script("POST", refresh_at, vec![(200, json!({"access_token": "new-access", "refresh_token": "new-refresh", "expires_in": 3600}))]);
        assert_eq!(account.token().await.unwrap(), "new-access", "{via}");
        let sent = g.seen().pop().unwrap();
        assert_eq!((sent.url.as_str(), sent.form["refresh_token"].as_str()), (refresh_at, "old-refresh"), "{via}");
        let kept: Value = serde_json::from_str(r.saved()["account"].as_str().unwrap()).unwrap();
        assert_eq!((&kept["tokens"]["refresh_token"], &kept["name"], &kept["via"]), (&json!("new-refresh"), &json!("Grace Church"), &json!(via)));
        assert_eq!(account.status()["state"], json!("connected"), "{via}");
    }
}

#[tokio::test]
async fn only_someone_who_may_connect_sees_how_to_finish_a_waiting_sign_in() {
    let g = google().await;
    let r = rig(&g).await;
    g.script("POST", "/cloud/v1/oauth/google/start", vec![(201, json!({"session": "s", "poll": "p", "url": "https://accounts.google.com/o/x", "interval": 60}))]);
    let (s, _, _) = r.post("/api/admin/youtube/account/connect", json!({})).await;
    assert_eq!(s, StatusCode::OK);
    for uri in ["/api/admin/youtube/account", "/api/admin/youtube"] {
        r.as_role("admin");
        assert!(r.get(uri).await.2.contains("https://accounts.google.com/o/x"), "{uri}: an admin gets the link");
        for role in ["viewer", "operator"] {
            r.as_role(role);
            let (s, _, text) = r.get(uri).await;
            assert_eq!(s, StatusCode::OK);
            assert!(text.contains("waiting") && !text.contains("accounts.google.com"), "{uri} {role}: {text}");
        }
    }
    for role in ["viewer", "operator"] {
        r.as_role(role);
        for step in ["connect", "cancel", "disconnect"] {
            assert_eq!(r.post(&format!("/api/admin/youtube/account/{step}"), json!({})).await.0, StatusCode::FORBIDDEN, "{role} {step}");
        }
    }
    r.service().account.cancel().await;
}

#[tokio::test]
async fn connecting_is_audited_with_who_and_which_account() {
    let g = google().await;
    let r = rig(&g).await;
    r.save(json!({"client_id": "church.apps.googleusercontent.com", "client_secret": "s"}));
    g.script("POST", "/device/code", vec![(200, json!({"device_code": "d", "user_code": "U", "verification_url": "https://www.google.com/device", "expires_in": 600, "interval": 0.01}))]);
    g.script("POST", "/token", vec![(200, json!({"access_token": "a", "refresh_token": "b", "expires_in": 3600}))]);
    g.script("GET", &format!("{API}/channels"), vec![(200, json!({"items": [{"id": "UC", "snippet": {"title": "Grace"}}]}))]);
    r.post("/api/admin/youtube/account/connect", json!({})).await;
    let want = ("youtube.connect".to_owned(), "Connected YouTube (sign-in started by Pat Owner)".to_owned(), "Grace".to_owned());
    assert!(until(3.0, || lock(&r.board.records).contains(&want)).await, "{:?}", lock(&r.board.records));
}

#[test]
fn no_token_or_secret_is_printed() {
    let tokens = Tokens { access_token: "AAA".into(), refresh_token: "BBB".into(), extra: [("id_token".to_owned(), json!("CCC"))].into_iter().collect(), ..Tokens::default() };
    let client = Client { id: "app".into(), secret: "DDD".into() };
    let printed = format!("{tokens:?} {client:?}");
    for secret in ["AAA", "BBB", "CCC", "DDD"] {
        assert!(!printed.contains(secret), "{printed}");
    }
}

#[tokio::test]
async fn a_disconnect_while_a_refresh_is_answered_stays_disconnected() {
    for reply in [
        (200, json!({"access_token": "late", "expires_in": 3600})),
        (200, json!({"access_token": "late", "refresh_token": "rotated", "expires_in": 3600})),
    ] {
        let g = google().await;
        let r = rig(&g).await;
        r.save(json!({"account": stored("cloud", 1.0)}));
        g.script("POST", "/cloud/v1/oauth/google/refresh", vec![reply]);
        g.script("POST", "/revoke", vec![(200, json!({}))]);
        let release = g.hold("POST", "/cloud/v1/oauth/google/refresh");
        let account = std::sync::Arc::clone(&r.service().account);
        let asking = tokio::spawn({
            let account = std::sync::Arc::clone(&account);
            async move { account.token().await }
        });
        assert!(until(3.0, || g.seen().iter().any(|s| s.url.ends_with("/refresh"))).await);
        r.post("/api/admin/youtube/account/disconnect", json!({})).await;
        release.notify_one();
        asking.await.unwrap().unwrap();
        assert_eq!(account.status()["state"], json!("disconnected"));
        assert_eq!(r.saved()["account"], json!(""));
    }
}

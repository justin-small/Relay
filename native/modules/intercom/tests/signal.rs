#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! LiveKit's webhook and the signalling proxy: what is believed, what reaches the media server, and what cuts a phone off.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use common::{with_live_fake, Rig};
use futures_util::{SinkExt, StreamExt};
use relay_core::Module;
use relay_module_intercom::livekit::{self, identity, room_name, sign};
use relay_module_intercom::{rtcproxy, webhook};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt;

const WAIT: Duration = Duration::from_secs(4);

fn hook_token(secret: &str, body: &[u8], exp: i64) -> String {
    sign(&json!({"iss": "relay", "exp": exp, "sha256": STANDARD.encode(ring::digest::digest(&ring::digest::SHA256, body))}), secret)
}

#[test]
fn only_a_signature_over_this_body_is_believed() {
    let now = 1_000_000;
    let body = br#"{"event":"room_started"}"#;
    let good = hook_token("s", body, now + 10);
    assert!(webhook::verify(&good, body, "relay", "s", now));
    assert!(webhook::verify(&format!("Bearer {good}"), body, "relay", "s", now));
    assert!(!webhook::verify(&good, b"{}", "relay", "s", now), "another body");
    assert!(!webhook::verify(&good, body, "relay", "other", now), "another secret");
    assert!(!webhook::verify(&good, body, "someone", "s", now), "another issuer");
    assert!(!webhook::verify(&good, body, "relay", "s", now + 10 + webhook::LEEWAY_S + 1), "expired");
    assert!(webhook::verify(&good, body, "relay", "s", now + 10 + webhook::LEEWAY_S), "inside the leeway");
}

#[test]
fn only_our_rooms_and_events_are_read() {
    let ours = webhook::parse(br#"{"event":"track_published","room":{"name":"ch-4"},"participant":{"identity":"u2-d7"},"track":{"source":"MICROPHONE"}}"#).unwrap();
    assert_eq!((ours.kind, ours.channel, ours.user, ours.device), ("track_published", 4, Some(2), Some(7)));
    assert_eq!(ours.detail, json!({"room": "ch-4", "source": "microphone"}));
    for other in [r#"{"event":"egress_started","room":{"name":"ch-4"}}"#, r#"{"event":"room_started","room":{"name":"ch-x"}}"#, r#"{"event":"room_started","room":{"name":"ch-1234567890"}}"#, "[]", "no"] {
        assert_eq!(webhook::parse(other.as_bytes()), None, "{other}");
    }
}

#[test]
fn only_a_join_token_for_one_of_our_rooms_gets_a_phone_in() {
    let now = 1_000_000;
    let join = |claims: &Value| rtcproxy::check_token(&sign(claims, "s"), "relay", "s", now);
    let good = json!({"iss": "relay", "sub": "u2-d7", "exp": now + 60, "video": {"roomJoin": true, "room": "ch-4"}});
    assert_eq!(join(&good), Some((2, 7)));
    let bad = [
        ("exp", Value::Null),
        ("exp", json!(now - 31)),
        ("nbf", json!(now + 31)),
        ("iss", json!("x")),
        ("sub", json!("relay")),
        ("video", json!({"roomAdmin": true, "room": "ch-4"})),
        ("video", json!({"roomJoin": true, "room": "lobby"})),
    ];
    for (field, value) in bad {
        let mut claims = good.clone();
        claims[field] = value;
        assert_eq!(join(&claims), None, "{claims}");
    }
    assert_eq!(rtcproxy::check_token(&sign(&good, "other"), "relay", "s", now), None);
    assert_eq!(rtcproxy::token_from("a=1&access_token=t.o.k", ""), "t.o.k");
    assert_eq!(rtcproxy::token_from("", "Bearer abc"), "abc");
    assert_eq!(rtcproxy::token_from("", "Basic abc"), "");
}

async fn post(rig: &Rig, token: &str, body: Vec<u8>) -> StatusCode {
    let req = Request::builder().method(Method::POST).uri(webhook::PATH).header("authorization", token).body(Body::from(body)).unwrap();
    rig.module.routes().oneshot(req).await.unwrap().status()
}

async fn joins(rig: &Rig) -> Vec<(Option<i64>, Option<i64>, Option<i64>)> {
    sqlx::query_as("select user_id, device_id, channel_id from intercom_events where kind = 'participant_joined'").fetch_all(&rig.pool).await.unwrap()
}

#[tokio::test]
async fn a_signed_event_is_logged_and_an_unsigned_one_is_not() {
    let (rig, _fake) = with_live_fake().await;
    let (_, secret) = livekit::keys_in(&rig.folder, None).unwrap();
    let channel = rig.channel("Main", "party", 4, &[(1, true, true, 1)]).await;
    let body = json!({"event": "participant_joined", "room": {"name": room_name(channel)}, "participant": {"identity": identity(1, 999)}}).to_string().into_bytes();
    assert_eq!(post(&rig, "nope", body.clone()).await, StatusCode::UNAUTHORIZED);
    assert!(joins(&rig).await.is_empty());
    assert_eq!(post(&rig, &hook_token(&secret, &body, livekit::unix_now() + 30), body.clone()).await, StatusCode::OK);
    // The phone it names does not exist, so that id is left out.
    assert_eq!(joins(&rig).await, vec![(Some(1), None, Some(channel))]);
    assert_eq!(post(&rig, "x", vec![b'x'; webhook::MAX_BODY + 1]).await, StatusCode::PAYLOAD_TOO_LARGE);
}

/// A signalling socket that echoes every frame, with the request path it was opened with.
async fn echo() -> (u16, tokio::sync::mpsc::Receiver<(String, Option<String>)>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::mpsc::channel(2);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let seen = move |req: &tokio_tungstenite::tungstenite::handshake::server::Request, res| {
                    let bearer = req.headers().get("authorization").and_then(|h| h.to_str().ok()).map(str::to_owned);
                    tx.try_send((req.uri().to_string(), bearer)).ok();
                    Ok(res)
                };
                let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(socket, seen).await else { return };
                while let Some(Ok(m)) = ws.next().await {
                    if (m.is_text() || m.is_binary()) && ws.send(m).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (port, rx)
}

#[tokio::test]
async fn the_proxy_carries_a_signed_in_phones_frames_and_cuts_it_when_signed_out() {
    // The module's media server is the echo; it never answers the room service, which this test does not need.
    let (port, mut asked) = echo().await;
    let folder = common::folder();
    let rig = common::rig(port, folder.clone()).await;
    let (key, secret) = livekit::keys_in(&folder, None).unwrap();
    let channel = rig.channel("Main", "party", 4, &[(1, true, true, 1)]).await;
    let (device, credential) = rig.phone(1).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = rig.module.routes();
    tokio::spawn(async move { axum::serve(listener, router).await.ok() });
    let token = livekit::mint_token(&key, &secret, channel, 1, device, "Ada", true, livekit::unix_now());
    let url = format!("ws://{addr}/intercom/rtc?access_token={token}&auto_subscribe=1");

    assert!(tokio_tungstenite::connect_async(url.clone()).await.is_err(), "the phone is not connected yet");

    let mut phone = tokio_tungstenite::connect_async(format!("ws://{addr}/intercom/ws")).await.unwrap().0;
    phone.send(Message::text(json!({"type": "hello", "credential": credential}).to_string())).await.unwrap();
    tokio::time::timeout(WAIT, phone.next()).await.unwrap().unwrap().unwrap();

    // Guition sends the token in Authorization. LiveKit must see it too, without putting it in the URL.
    let mut request = format!("ws://{addr}/intercom/rtc?sdk=esp32").into_client_request().unwrap();
    let bearer = format!("Bearer {token}");
    request.headers_mut().insert("authorization", bearer.parse().unwrap());
    let mut panel = tokio_tungstenite::connect_async(request).await.unwrap().0;
    assert_eq!(tokio::time::timeout(WAIT, asked.recv()).await.unwrap().unwrap(), ("/rtc?sdk=esp32".to_owned(), Some(bearer)));
    panel.close(None).await.unwrap();

    let mut rtc = tokio_tungstenite::connect_async(url.clone()).await.expect("upgrade").0;
    assert_eq!(tokio::time::timeout(WAIT, asked.recv()).await.unwrap().unwrap(), (format!("/rtc?access_token={token}&auto_subscribe=1"), None));
    rtc.send(Message::binary(vec![1, 2, 3])).await.unwrap();
    assert_eq!(tokio::time::timeout(WAIT, rtc.next()).await.unwrap().unwrap().unwrap(), Message::binary(vec![1, 2, 3]));

    let (code, _) = rig.admin(Method::DELETE, &format!("/api/admin/intercom/phones/{device}"), None).await;
    assert_eq!(code, StatusCode::OK);
    match tokio::time::timeout(WAIT, rtc.next()).await.unwrap().unwrap().unwrap() {
        Message::Close(Some(frame)) => assert_eq!(u16::from(frame.code), 4403),
        other => panic!("expected a close, got {other:?}"),
    }
}

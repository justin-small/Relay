#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! A caption panel on a channel (#498): it waits with a pairing code, the channel editor adds it, and from then on it
//! signs in over the phones' socket and is told its channels.

mod common;

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use common::with_live_fake;
use futures_util::{SinkExt, StreamExt};
use relay_core::caps::{pairing_code, PanelCert, PanelDirectory, PanelsCap, PANELS, PANEL_CERT};
use relay_core::Module;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

struct OnePanel;

impl PanelDirectory for OnePanel {
    fn known(&self, id: &str) -> bool {
        id == "panel-1"
    }
    fn control_key(&self, _id: &str) -> Option<String> {
        None
    }
    fn service(&self, _id: &str) -> Value {
        json!({})
    }
    fn display_name(&self, _id: &str) -> String {
        "Booth".to_owned()
    }
}

const KEY: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// Says hello as the panel and returns what comes back: the welcome, or `None` when the socket is closed.
async fn hello(url: &str, key: &str) -> Option<Value> {
    let mut ws = tokio_tungstenite::connect_async(url).await.unwrap().0;
    ws.send(Message::Text(json!({"type": "hello", "credential": format!("panel:panel-1:{key}")}).to_string().into())).await.unwrap();
    match ws.next().await? {
        Ok(Message::Text(t)) => serde_json::from_str(t.as_str()).ok(),
        _ => None,
    }
}

#[tokio::test]
async fn the_live_pages_mute_reaches_a_talking_panel() {
    let (rig, _fake) = with_live_fake().await;
    rig.host.provide("core", PANELS, Arc::new(PanelsCap(Arc::new(OnePanel))));
    rig.host.provide("core", PANEL_CERT, Arc::new(PanelCert { fingerprint: Box::new(|| vec!["AA"; 32].join(":")), port: Box::new(|| 8443) }));
    let channel = rig.channel("Stage", "party", 4, &[]).await;
    let path = format!("/api/admin/intercom/channels/{channel}");
    let (_, view) = rig.admin(Method::GET, &path, None).await;
    let panels = json!([{"panel": "panel-1", "code": pairing_code(&"aa".repeat(32), KEY), "can_talk": true, "can_listen": true}]);
    // A panel is in the waiting list once it has said hello.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/intercom/ws", listener.local_addr().unwrap());
    let router = rig.module.routes();
    tokio::spawn(async move { axum::serve(listener, router).await.ok() });
    assert_eq!(hello(&url, KEY).await, None);
    let save = json!({"version": view["channel"]["version"], "name": "Stage", "mode": "party", "max_talkers": 4, "latch_seconds": 30, "members": [], "panels": panels});
    let (status, saved) = rig.admin(Method::PUT, &path, Some(save)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    let mut ws = tokio_tungstenite::connect_async(&url).await.unwrap().0;
    ws.send(Message::Text(json!({"type": "hello", "credential": format!("panel:panel-1:{KEY}")}).to_string().into())).await.unwrap();
    until(&mut ws, "welcome").await;
    ws.send(Message::Text(json!({"type": "talk.request", "channels": [channel], "seq": 1}).to_string().into())).await.unwrap();
    until(&mut ws, "talk.granted").await;

    let (_, live) = rig.admin(Method::GET, "/api/admin/intercom/live", None).await;
    let row = &live["connected"][0];
    assert_eq!((row["panel"].clone(), row["phone"].clone()), (json!(true), json!("Caption panel")));
    let mute = format!("/api/admin/intercom/live/users/{}/mute", row["user_id"]);
    assert_eq!(rig.admin(Method::POST, &mute, Some(json!({"on": true}))).await.0, StatusCode::OK);
    until(&mut ws, "talk.released").await;
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The next message of this type.
async fn until(ws: &mut Ws, kind: &str) -> Value {
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        loop {
            if let Message::Text(t) = ws.next().await.expect("open").expect("message") {
                let v: Value = serde_json::from_str(t.as_str()).unwrap();
                if v["type"] == kind {
                    return v;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no {kind}"))
}

#[tokio::test]
async fn a_panel_is_added_by_its_code_and_then_signs_in_to_its_channel() {
    let (rig, _fake) = with_live_fake().await;
    rig.host.provide("core", PANELS, Arc::new(PanelsCap(Arc::new(OnePanel))));
    rig.host.provide("core", PANEL_CERT, Arc::new(PanelCert { fingerprint: Box::new(|| vec!["AA"; 32].join(":")), port: Box::new(|| 8443) }));
    let channel = rig.channel("Stage", "party", 4, &[]).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/intercom/ws", listener.local_addr().unwrap());
    let router = rig.module.routes();
    tokio::spawn(async move { axum::serve(listener, router).await.ok() });

    assert_eq!(hello(&url, KEY).await, None, "a panel on no channel is not let in");
    let path = format!("/api/admin/intercom/channels/{channel}");
    let code = pairing_code(&"aa".repeat(32), KEY);
    let (_, view) = rig.admin(Method::GET, &path, None).await;
    assert_eq!(view["channel"]["waiting"], json!([{"panel": "panel-1", "name": "Booth", "code": code}]));

    let save = |version: i64, panels: Value| json!({"version": version, "name": "Stage", "mode": "party", "max_talkers": 4, "latch_seconds": 30, "members": [], "panels": panels});
    let version = view["channel"]["version"].as_i64().unwrap();
    let wrong = json!([{"panel": "panel-1", "code": "0000 0000 0000 0000", "can_talk": true, "can_listen": true}]);
    assert_eq!(rig.admin(Method::PUT, &path, Some(save(version, wrong))).await.0, StatusCode::CONFLICT);
    let right = json!([{"panel": "panel-1", "code": code, "can_talk": true, "can_listen": true}]);
    let (status, saved) = rig.admin(Method::PUT, &path, Some(save(version, right))).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["channel"]["panels"][0]["name"], "Booth");

    let welcome = hello(&url, KEY).await.expect("welcome");
    assert_eq!(welcome["type"], "welcome");
    assert_eq!(welcome["channels"][0]["name"], "Stage");
    assert_eq!(welcome["channels"][0]["talk_selected"], 1);
    assert_eq!(hello(&url, &"c".repeat(32)).await, None, "another key is not this panel");

    let (status, saved) = rig.admin(Method::PUT, &path, Some(save(version + 1, json!([])))).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(hello(&url, KEY).await.expect("still paired")["channels"], json!([]));
}

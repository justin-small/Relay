#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Looks, timers, messages and props made, changed and deleted from Relay (#634), and what a change leaves alone.

mod fake;

use axum::http::{Method, StatusCode};
use fake::{rig, until, Rig};
use relay_core::Module;
use relay_module_propresenter::objects::{apply, editable, token_names, Kind};
use serde_json::{json, Value};

const B: &str = "/api/admin/propresenter/objects";

async fn ready(extra: Value) -> Rig {
    let r = rig().await;
    r.configure(extra);
    r.start().await;
    let f = &r.ctx().follower;
    assert!(until(6.0, || f.is_up()).await, "connects");
    r
}

/// What was written to ProPresenter: method, path and body.
fn written(r: &Rig) -> Vec<(String, String, Value)> {
    r.fake
        .lock()
        .requests
        .iter()
        .filter(|q| q.0 != "GET" && !q.1.starts_with("/v1/status/"))
        .map(|q| (q.0.clone(), q.1.clone(), serde_json::from_slice(&q.2).unwrap_or(Value::Null)))
        .collect()
}

#[tokio::test]
async fn creates_changes_and_deletes() {
    let r = ready(json!({})).await;
    let looks = r.send(Method::GET, &format!("{B}/looks"), None).await;
    assert_eq!((looks.0, looks.1["objects"][0]["name"].clone()), (StatusCode::OK, json!("Default")));

    for (path, body) in [
        ("looks", json!({"name": "Sunday"})),
        ("timers", json!({"name": "Start", "type": "countdown", "seconds": 300, "overrun": false})),
        ("messages", json!({"name": "Car", "text": "Lights on: {plate}"})),
        ("messages/MSG1", json!({"name": "Nursery", "text": "Room {room}, {child}"})),
        ("timers/T1", json!({"name": "Segment", "type": "until", "seconds": 36000, "period": "am"})),
    ] {
        assert_eq!(r.send(Method::POST, &format!("{B}/{path}"), Some(body)).await.0, StatusCode::OK, "{path}");
    }
    for path in ["looks/L2", "props/PR1"] {
        assert_eq!(r.send(Method::DELETE, &format!("{B}/{path}"), None).await.0, StatusCode::OK, "{path}");
    }
    let sent = written(&r);
    assert_eq!(
        sent.iter().map(|w| format!("{} {}", w.0, w.1)).collect::<Vec<_>>(),
        ["POST /v1/looks", "POST /v1/timers", "POST /v1/messages", "PUT /v1/message/MSG1", "PUT /v1/timer/T1", "DELETE /v1/look/L2", "DELETE /v1/prop/PR1"]
    );
    assert_eq!(sent[0].2["id"], json!({"uuid": "", "name": "Sunday", "index": 0}));
    assert_eq!(sent[0].2["screens"][0]["announcements"], false, "a new look is what is live");
    assert_eq!(sent[1].2["countdown"], json!({"duration": 300}));
    assert_eq!(sent[2].2["tokens"][0]["name"], "plate");
    assert_eq!(sent[3].2["tokens"], json!([{"name": "room", "text": {"text": "3"}}, {"name": "child", "text": {"text": ""}}]), "a kept token keeps its value");
    assert!(sent[4].2.get("countdown").is_none() && sent[4].2["count_down_to_time"]["period"] == "am");

    for (path, body) in [("props", json!({"name": "New"})), ("looks", json!({"name": "  "})), ("timers", json!({"name": "x", "type": "countdown", "seconds": -1}))] {
        assert_eq!(r.send(Method::POST, &format!("{B}/{path}"), Some(body)).await.0, StatusCode::BAD_REQUEST, "{path}");
    }
    assert_eq!(written(&r).len(), 7);
    r.module.stop().await;
}

#[tokio::test]
async fn view_only_writes_nothing() {
    let r = ready(json!({"view_only": true})).await;
    assert_ne!(r.send(Method::POST, &format!("{B}/looks"), Some(json!({"name": "Sunday"}))).await.0, StatusCode::OK);
    assert_ne!(r.send(Method::DELETE, &format!("{B}/looks/L2"), None).await.0, StatusCode::OK);
    assert!(written(&r).is_empty());
    r.module.stop().await;
}

#[test]
fn a_change_keeps_what_relay_does_not_edit() {
    let look = json!({"id": {"uuid": "L1", "name": "Old", "index": 3}, "screens": [{"slide": true, "media": true, "mask": "M"}]});
    let out = apply(Kind::Looks, look, &json!({"name": "New", "screens": [{"media": false}]})).unwrap();
    assert_eq!(out, json!({"id": {"uuid": "L1", "name": "New", "index": 3}, "screens": [{"slide": true, "media": false, "mask": "M"}]}));
    assert_eq!(token_names("{a} and {b}, {a} {} {"), ["a", "b"]);
    assert_eq!(editable(Kind::Timers, &json!({"id": {"uuid": "T", "name": "n"}, "elapsed": {"start_time": 5}}))["type"], "elapsed");
}

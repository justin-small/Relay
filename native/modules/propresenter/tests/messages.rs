//! What parent paging asks of ProPresenter by name (`propresenter.messages`, #681): a message is triggered and cleared, only `/v1/message/...` is
//! reachable, view-only mode refuses a write before it leaves, and a failure is a short kind. A fake ProPresenter over real sockets (`tests/fake`).

mod fake;

use std::sync::Arc;

use fake::rig;
use relay_core::caps::{Failure, ProMessages, PRO_MESSAGES};
use relay_module_propresenter::messages::message_path;
use serde_json::json;

async fn cap(r: &fake::Rig) -> Arc<ProMessages> {
    r.start().await;
    r.host.using::<ProMessages>(PRO_MESSAGES).expect("offered while the module is on")
}

#[tokio::test]
async fn a_message_is_triggered_and_cleared_through_the_name() {
    let r = rig().await;
    r.configure(json!({"view_only": false}));
    let m = cap(&r).await;
    assert!(m.0.configured());
    m.0.post("/v1/message/MSG1/trigger".into(), Some(json!([{"name": "room", "text": {"text": "X7K"}}]))).await.expect("triggered");
    m.0.action("/v1/message/MSG1/clear".into()).await.expect("cleared");
    let posts = r.fake.requests("POST");
    let trigger = posts.iter().find(|p| p.0 == "/v1/message/MSG1/trigger").expect("ProPresenter was told");
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&trigger.1).unwrap(), json!([{"name": "room", "text": {"text": "X7K"}}]));
    assert!(r.fake.lock().requests.iter().any(|q| q.0 == "GET" && q.1 == "/v1/message/MSG1/clear"), "and cleared with the GET that acts");
}

#[tokio::test]
async fn only_messages_are_reachable() {
    let r = rig().await;
    r.configure(json!({"view_only": false}));
    let m = cap(&r).await;
    r.fake.lock().requests.clear();
    for path in ["/v1/timers/start", "/v1/message/", "/v1/message/../timers/start", "/v1/message//x", "/v1/message/a?b=1", "v1/message/x", "/v1/capture/start"] {
        assert_eq!(m.0.action(path.into()).await.unwrap_err(), Failure { kind: "invalid", status: 0 }, "{path}");
        assert_eq!(m.0.post(path.into(), None).await.unwrap_err().kind, "invalid", "{path}");
        assert_eq!(m.0.read(path.into()).await.unwrap_err().kind, "invalid", "{path}");
        assert_eq!(m.0.put(path.into(), json!({})).await.unwrap_err().kind, "invalid", "{path}");
    }
    assert!(r.fake.lock().requests.iter().all(|q| !q.1.contains("timers") && !q.1.contains("capture")), "nothing else was sent");
    assert!(message_path("/v1/message/Parent%20Page") && message_path("/v1/message/Parent%20Page/trigger"));
}

#[tokio::test]
async fn view_only_refuses_a_write_before_it_leaves_and_an_unset_address_is_said() {
    let r = rig().await;
    r.configure(json!({"view_only": true}));
    let m = cap(&r).await;
    r.fake.lock().requests.clear();
    assert_eq!(m.0.post("/v1/message/MSG1/trigger".into(), None).await.unwrap_err(), Failure { kind: "view_only", status: 0 });
    assert_eq!(m.0.put("/v1/message/MSG1".into(), json!({})).await.unwrap_err().kind, "view_only");
    assert_eq!(m.0.action("/v1/message/MSG1/clear".into()).await.unwrap_err().kind, "view_only");
    assert!(r.fake.lock().requests.iter().all(|q| !q.1.starts_with("/v1/message/")), "view-only: nothing left");
    let missing = m.0.read("/v1/message/Nope".into()).await.unwrap_err();
    assert_eq!((missing.kind, missing.status), ("http", 404), "a message ProPresenter does not have is a refusal, not its text");
    r.configure(json!({"host": ""}));
    assert!(!m.0.configured());
    assert_eq!(m.0.read("/v1/message/MSG1".into()).await.unwrap_err().kind, "network", "not set up is as good as unreachable");
}

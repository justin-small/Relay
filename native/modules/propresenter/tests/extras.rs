#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Stage layouts, props and video inputs (#810): the control routes, their names as a slide tag says them, and view-only.

mod fake;

use axum::http::{Method, StatusCode};
use fake::{rig, until, Rig};
use relay_core::Module;
use relay_module_propresenter::extras::{stage_targets, stage_view};
use serde_json::{json, Value};

const B: &str = "/api/admin/propresenter";

fn acted(r: &Rig) -> Vec<String> {
    r.fake.lock().requests.iter().map(|(_, p, _)| p.clone()).filter(|p| p.ends_with("/trigger") || p.ends_with("/clear") || p.contains("/layout/")).collect()
}

async fn up(r: &Rig) {
    let f = &r.ctx().follower;
    assert!(until(6.0, || f.is_up()).await, "connects");
}

async fn read(r: &Rig, what: &str) -> Value {
    let (status, body, _) = r.send(Method::GET, &format!("{B}/{what}"), None).await;
    assert_eq!(status, StatusCode::OK, "{what}: {body}");
    body
}

#[tokio::test]
async fn lists_and_changes_layouts_props_and_video_inputs() {
    let r = rig().await;
    r.configure(json!({}));
    r.start().await;
    up(&r).await;
    let stage = read(&r, "stage-layouts").await;
    assert_eq!(stage["screens"][0]["name"], "Front");
    assert_eq!(stage["screens"][0]["layout"], "LAY1");
    assert_eq!(stage["layouts"][1]["name"], "Sermon");
    assert_eq!(read(&r, "props").await["props"][0]["active"], true);
    assert_eq!(read(&r, "video-inputs").await["inputs"][0]["name"], "Camera 1");

    for path in ["stage-layouts/SC2/LAY2", "props/PR1/trigger", "props/PR1/clear", "video-inputs/VI1/trigger"] {
        assert_eq!(r.send(Method::POST, &format!("{B}/{path}"), None).await.0, StatusCode::OK, "{path}");
    }
    assert_eq!(acted(&r), ["/v1/stage/screen/SC2/layout/LAY2", "/v1/prop/PR1/trigger", "/v1/prop/PR1/clear", "/v1/video_inputs/VI1/trigger"]);
    assert_eq!(r.send(Method::POST, &format!("{B}/props/PR1/delete"), None).await.0, StatusCode::BAD_REQUEST);
    r.module.stop().await;
}

#[tokio::test]
async fn view_only_changes_nothing() {
    let r = rig().await;
    r.configure(json!({"view_only": true}));
    r.start().await;
    up(&r).await;
    for path in ["stage-layouts/SC1/LAY2", "props/PR1/trigger", "video-inputs/VI1/trigger"] {
        assert_ne!(r.send(Method::POST, &format!("{B}/{path}"), None).await.0, StatusCode::OK, "{path}");
    }
    assert!(acted(&r).is_empty());
    r.module.stop().await;
}

#[test]
fn a_tag_names_every_screen_or_one() {
    let view = stage_view(
        &json!([{"uuid": "SC1", "name": "Front"}, {"uuid": "SC2", "name": "Back"}]),
        &json!([{"id": {"uuid": "L1", "name": "Sermon"}}, {"id": {"uuid": "L2", "name": "Songs: two up"}}]),
        &json!([]),
    );
    assert_eq!(stage_targets(&view, "sermon").unwrap(), (vec!["SC1".to_owned(), "SC2".to_owned()], "L1".to_owned()));
    assert_eq!(stage_targets(&view, "Back: Sermon").unwrap(), (vec!["SC2".to_owned()], "L1".to_owned()));
    assert_eq!(stage_targets(&view, "Songs: two up").unwrap().1, "L2", "a layout with a colon is a layout first");
    for unknown in ["Nope", "Side: Sermon", "Back: Nope"] {
        assert!(stage_targets(&view, unknown).unwrap_err().starts_with("There is no stage"), "{unknown}");
    }
}

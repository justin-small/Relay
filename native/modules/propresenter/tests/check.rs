#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The pre-service check (#812): each row passes, fails or does not apply, and running it only reads.

mod fake;

use std::collections::BTreeMap;

use axum::http::{Method, StatusCode};
use fake::{rig, Rig};
use relay_core::Module;
use relay_module_propresenter::client::is_action_path;
use serde_json::{json, Value};

const B: &str = "/api/admin/propresenter";

async fn check(r: &Rig) -> BTreeMap<String, Value> {
    let (status, body, _) = r.send(Method::GET, &format!("{B}/check"), None).await;
    assert_eq!(status, StatusCode::OK);
    body["rows"].as_array().unwrap().iter().map(|row| (row["id"].as_str().unwrap().to_owned(), row.clone())).collect()
}

fn status<'a>(rows: &'a BTreeMap<String, Value>, id: &str) -> &'a str {
    rows[id]["status"].as_str().unwrap()
}

#[tokio::test]
async fn says_what_is_missing_and_only_reads() {
    let r = rig().await;
    r.configure(json!({"tags": {"enabled": true}}));
    r.start().await;
    {
        let mut f = r.fake.lock();
        f.screens_audience = true;
        f.screens_stage = false;
    }
    let rows = check(&r).await;
    assert_eq!(status(&rows, "connected"), "pass");
    for id in ["macros", "looks", "timers", "playlist", "songs"] {
        assert_eq!(status(&rows, id), "na", "{id}: nothing is expected yet, and Planning Center is off");
    }
    assert_eq!((status(&rows, "audience_screens"), status(&rows, "stage_screens")), ("pass", "fail"));

    let want = json!({"check": {"macros": ["lights up", "Walk in"], "looks": ["Sermon"], "timers": ["Segment"], "playlist": "Youth"}});
    assert_eq!(r.send(Method::POST, B, Some(want)).await.0, StatusCode::OK);
    r.fake.lock().requests.clear();
    let rows = check(&r).await;
    assert_eq!((status(&rows, "macros"), rows["macros"]["items"].clone()), ("fail", json!(["Walk in"])), "names are compared as people read them");
    assert_eq!((status(&rows, "looks"), status(&rows, "timers"), status(&rows, "playlist")), ("pass", "pass", "pass"), "a playlist in a folder is found");
    assert!(rows["macros"]["fix"].as_str().is_some_and(|f| !f.is_empty()) && rows["looks"]["fix"] == "");
    let sent = r.fake.lock().requests.clone();
    assert!(sent.iter().all(|(m, p, _)| m == "GET" && !is_action_path(p)), "only reads: {sent:?}");
    r.module.stop().await;
}

#[tokio::test]
async fn tag_warnings_come_from_every_presentation_in_the_playlist() {
    let r = rig().await;
    r.configure(json!({"tags": {"enabled": true}, "check": {"playlist": "Sunday"}}));
    r.start().await;
    {
        let mut f = r.fake.lock();
        f.song("Great Song", "Songs", vec![("Verse 1", vec!["a"])]);
        f.notes.insert(0, "[relay:nonsense]".into());
        f.index = Some(0);
    }
    let rows = check(&r).await;
    assert_eq!(status(&rows, "tags"), "fail", "{:?}", rows["tags"]);
    assert!(rows["tags"]["items"][0].as_str().unwrap().contains("Unknown action \"nonsense\""));
    r.module.stop().await;
}

#[tokio::test]
async fn an_unreachable_propresenter_fails_one_row_and_skips_the_rest() {
    let r = rig().await;
    r.configure(json!({"port": 9, "computers": []}));
    r.start().await;
    let rows = check(&r).await;
    assert_eq!(status(&rows, "connected"), "fail");
    assert!(rows.iter().filter(|(id, _)| *id != "connected").all(|(_, row)| row["status"] == "na"));
    r.module.stop().await;
}

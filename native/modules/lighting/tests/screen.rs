#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! A cue page on a tablet screen (`tests/test_lighting_screen.py` ported): the per-page key, the page and its presses with no sign-in, rate limits, and what a
//! screen is told. A fake lighting program, no real one.

mod fake;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use fake::rig;
use relay_core::net::Net;
use relay_module_lighting::backend::{self, Backend, BackendError, Caps, Fut, Kind, Program, Timing};
use serde_json::{json, Value};

static CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static DROP: AtomicBool = AtomicBool::new(false);

struct Fake;

impl Backend for Fake {
    fn caps(&self) -> Caps {
        Caps { list: false, state: true, level: false }
    }
    fn press<'a>(&'a self, cue: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            CALLS.lock().unwrap().push(format!("press {cue}"));
            if DROP.load(Ordering::SeqCst) {
                return Err(BackendError::new("secret detail"));
            }
            Ok(())
        })
    }
    fn release<'a>(&'a self, cue: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            CALLS.lock().unwrap().push(format!("release {cue}"));
            Ok(())
        })
    }
    fn state(&self) -> Fut<'_, BTreeMap<String, bool>> {
        Box::pin(async { Ok(BTreeMap::from([("a".to_owned(), true), ("zzz".to_owned(), true)])) })
    }
}

fn open(_p: Program, _n: Net, _t: Timing) -> Arc<dyn Backend> {
    Arc::new(Fake)
}

static KIND: Kind = Kind { id: "fakescreen", label: "Fake program", about: "", fields: &["host"], default_port: 0, caps: Caps { list: false, state: true, level: false }, open };

fn calls() -> Vec<String> {
    CALLS.lock().unwrap().clone()
}

fn key_of(link: &str) -> String {
    link.split("key=").nth(1).unwrap_or("").to_owned()
}

#[tokio::test]
async fn the_screen_end_to_end() {
    backend::register(&KIND);
    let r = rig();
    r.start().await;
    let a = "/api/admin/lighting";
    r.put(&format!("{a}/settings"), json!({"backend": "fakescreen"})).await;
    let (_, v, _) = r.put(&format!("{a}/pages"), json!({"pages": [
        {"id": "p1", "name": "Worship", "cols": 4, "rows": 3, "cues": [
            {"id": "a", "name": "Walk-in", "x": 0, "y": 0, "w": 2, "h": 1, "style": {"label": "WALK IN", "shape": "circle", "bg": "#112233"}},
            {"id": "b", "name": "Verse", "x": 2, "y": 0, "w": 1, "h": 1}]},
        {"id": "p2", "name": "Kids", "cols": 6, "rows": 4, "cues": [{"id": "c", "name": "Games", "x": 1, "y": 1, "w": 2, "h": 2}]}]})).await;
    let shape: Vec<(String, Vec<String>)> = v["pages"].as_array().unwrap().iter().map(|p| (p["id"].as_str().unwrap().to_owned(), p["cues"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap().to_owned()).collect())).collect();
    assert_eq!(shape, [("p1".to_owned(), vec!["a".to_owned(), "b".into()]), ("p2".into(), vec!["c".into()])], "two pages saved, each with its own cues");
    assert_eq!((v["pages"][0]["cues"][0]["style"]["shape"].clone(), v["pages"][0]["cues"][0]["style"]["label"].clone()), (json!("circle"), json!("WALK IN")), "a look is saved");
    assert_eq!((v["pages"][1]["cols"].clone(), v["pages"][1]["rows"].clone(), v["pages"][1]["cues"][0]["w"].clone()), (json!(6), json!(4), json!(2)), "a place and a grid are saved");
    let screen = |id: &str, key: &str| format!("/lighting/screen?lighting={id}&key={key}");

    // -- the screen is off until switched on ----------------------------------------------------------------------------------------------
    assert_eq!(r.get(&screen("p1", &"a".repeat(32))).await.0, StatusCode::NOT_FOUND, "a page with no key is not found");
    r.as_role("operator");
    assert_eq!(r.put(&format!("{a}/pages/p1/screen"), json!({"on": true})).await.0, StatusCode::FORBIDDEN, "an operator cannot switch it on");
    assert_eq!(r.get(&format!("{a}/pages/p1/link")).await.0, StatusCode::FORBIDDEN, "an operator cannot read the link");
    r.as_role("admin");
    assert_eq!(r.put(&format!("{a}/pages/nope/screen"), json!({"on": true})).await.0, StatusCode::NOT_FOUND, "an unknown page is 404");
    assert_eq!(r.put(&format!("{a}/pages/p1/screen"), json!({"on": false, "rotate": true})).await.0, StatusCode::BAD_REQUEST, "a key cannot be rotated while off");
    let (_, v, _) = r.put(&format!("{a}/pages/p1/screen"), json!({"on": true})).await;
    let link = v["link"].as_str().unwrap().to_owned();
    let key1 = key_of(&link);
    assert!(link.contains("/lighting/screen?lighting=p1&key=") && key1.len() == 32, "the link names the page and a 128-bit key: {link}");
    r.put(&format!("{a}/pages/p2/screen"), json!({"on": true})).await;
    let key2 = key_of(r.get(&format!("{a}/pages/p2/link")).await.1["link"].as_str().unwrap());
    assert_ne!(key1, key2, "each page has its own key");
    let (_, now, _) = r.get(a).await;
    assert_eq!(r.put(&format!("{a}/pages"), json!({"pages": now["pages"]})).await.0, StatusCode::OK);
    assert!(r.get(&format!("{a}/pages/p1/link")).await.1["link"].as_str().unwrap().ends_with(&key1), "a page save does not touch keys");
    assert!(!r.get(a).await.2.contains(&key1) && !r.saved()["passwords"].as_str().unwrap_or("").contains(&key1), "no read of the settings carries a key");

    // -- the page -------------------------------------------------------------------------------------------------------------------
    let (s, _, page) = r.get(&screen("p1", &key1)).await;
    assert_eq!(s, StatusCode::OK, "it opens with the right key");
    assert!(page.contains("WALK IN") && !page.contains("Games"), "it holds this page's buttons, not another's");
    assert!(page.contains("/static/layout-render.js") && page.contains("/static/layout.css") && page.contains("/static/modules/lighting/screen.js"), "it is drawn by core's shared renderer");
    assert_eq!(r.get(&screen("p1", &key2)).await.0, StatusCode::NOT_FOUND, "another page's key does not open it");
    assert_eq!(r.get("/lighting/screen?lighting=p1").await.0, StatusCode::NOT_FOUND, "no key");
    let (_, _, wrong) = r.get(&screen("p1", "bad")).await;
    let (_, _, missing) = r.get(&screen("zz", "bad")).await;
    assert!(wrong.starts_with("Not found") && missing.starts_with("Not found"), "a wrong key is the same plain 404 as a missing page");
    assert!(page.contains("cache-control: no-store") && page.contains("referrer-policy: no-referrer"), "the page is not cached and sends no referrer");
    assert!(page.contains("id=\"ltData\"") && page.contains(&key1), "the page carries its own key for its presses");

    // -- pressing -------------------------------------------------------------------------------------------------------------------
    r.ctx().guard.reset();
    let before = r.audit().len();
    CALLS.lock().unwrap().clear();
    let press = format!("/lighting/_/press/p1?key={key1}");
    let (s, _, _) = r.post(&press, json!({"cue": "a"})).await;
    assert_eq!((s, calls()), (StatusCode::OK, vec!["press a".to_owned()]), "a tap fires the cue once");
    assert!(r.audit().contains(&"Lighting: Worship, Walk-in (from the Worship screen)".to_owned()), "it is logged with the page and where it came from: {:?}", r.audit());
    CALLS.lock().unwrap().clear();
    let (s, v, _) = r.post(&press, json!({"cue": "c"})).await;
    assert_eq!((s, v, calls()), (StatusCode::NOT_FOUND, json!({"error": "refused"}), Vec::<String>::new()), "a cue on another page is refused, and nothing is sent");
    assert_eq!(r.post(&press, json!({})).await.1, json!({"error": "refused"}), "no cue");
    assert_eq!((r.post(&format!("/lighting/_/press/p1?key={}", "0".repeat(32)), json!({"cue": "a"})).await.0, calls()), (StatusCode::NOT_FOUND, Vec::<String>::new()), "a wrong key presses nothing");
    assert_eq!(r.post(&format!("/lighting/_/press/p3?key={key1}"), json!({"cue": "a"})).await.0, StatusCode::NOT_FOUND, "an unknown page stops it");
    assert_eq!(r.audit().len(), before + 1, "refused taps are not logged");
    assert_eq!(r.post(&press, json!("junk")).await.0, StatusCode::UNPROCESSABLE_ENTITY, "a body that is not an object is a 422");

    // -- what a screen is told ------------------------------------------------------------------------------------------------------
    DROP.store(true, Ordering::SeqCst);
    let (s, v, text) = r.post(&press, json!({"cue": "b"})).await;
    assert_eq!((s, v), (StatusCode::BAD_GATEWAY, json!({"error": "unreachable"})), "only a short code");
    assert!(!text.contains("secret"), "never the program's text");
    DROP.store(false, Ordering::SeqCst);
    r.ctx().service.close().await;
    assert_eq!(r.post(&press, json!({"cue": "b"})).await.1, json!({"error": "unreachable"}), "no program is unreachable too");
    r.ctx().service.restart().await;
    let (s, v, _) = r.get(&format!("/lighting/_/state/p1?key={key1}")).await;
    assert_eq!((s, v), (StatusCode::OK, json!({"state": {"a": true}})), "only this page's cues, and none that nothing reports on");
    assert_eq!(r.get("/lighting/_/state/p1?key=nope").await.0, StatusCode::NOT_FOUND, "state needs the key too");

    // -- rate limits ----------------------------------------------------------------------------------------------------------------
    r.ctx().guard.reset();
    CALLS.lock().unwrap().clear();
    let limit = r.ctx().guard.max_presses;
    let mut codes = Vec::new();
    for _ in 0..limit + 3 {
        codes.push(r.post(&press, json!({"cue": "a"})).await.0);
    }
    assert_eq!((codes.iter().filter(|c| **c == StatusCode::OK).count(), codes[codes.len() - 1]), (limit, StatusCode::TOO_MANY_REQUESTS), "a flood of taps is cut off");
    assert_eq!(calls().len(), limit, "the program saw only the allowed taps");
    assert_eq!(r.post(&press, json!({"cue": "a"})).await.1, json!({"error": "slow"}), "the screen is told to slow down");
    assert_eq!(r.send_from([10, 0, 0, 77], axum::http::Method::POST, &press, Some(json!({"cue": "a"}))).await.0, StatusCode::OK, "another address is counted apart");
    r.ctx().guard.reset();
    let before = r.audit().len();
    let mut codes = Vec::new();
    for i in 0..r.ctx().guard.max_bad_keys + 4 {
        codes.push(r.get(&screen("p1", &format!("{i:032x}"))).await.0);
    }
    assert_eq!((codes[0], codes[codes.len() - 1]), (StatusCode::NOT_FOUND, StatusCode::TOO_MANY_REQUESTS), "guessing keys is slowed down");
    assert_eq!(r.get(&screen("p1", &key1)).await.0, StatusCode::TOO_MANY_REQUESTS, "and the right key waits too");
    assert_eq!(r.audit().len(), before, "guesses are never logged");
    r.ctx().guard.reset();

    // -- rotating and turning off ---------------------------------------------------------------------------------------------------
    let (_, v, _) = r.put(&format!("{a}/pages/p1/screen"), json!({"on": true, "rotate": true})).await;
    let new = key_of(v["link"].as_str().unwrap());
    assert_ne!(new, key1);
    assert_eq!(r.get(&screen("p1", &key1)).await.0, StatusCode::NOT_FOUND, "the old link stops at once");
    r.ctx().guard.reset();
    assert_eq!(r.get(&screen("p1", &new)).await.0, StatusCode::OK, "the new link works");
    assert_eq!(r.put(&format!("{a}/pages/p1/screen"), json!({"on": false})).await.1, json!({"on": false, "link": ""}), "turning off");
    assert_eq!(r.get(&format!("{a}/pages/p1/link")).await.1, json!({"on": false, "link": ""}), "the link is gone");
    assert_eq!(r.get(&screen("p1", &new)).await.0, StatusCode::NOT_FOUND, "and the page");
    assert!(r.notes().iter().any(|n| n.contains("Turned off the lighting screen for Worship")), "switching is in the audit trail: {:?}", r.notes());
    assert!(r.notes().iter().any(|n| n.contains("Turned on the lighting screen for Worship with a new key")), "a new key says so: {:?}", r.notes());
    assert_eq!(r.get(&format!("{a}/pages/nope/link")).await.0, StatusCode::NOT_FOUND);

    // -- a Hold cue ----------------------------------------------------------------------------------------------------------------
    r.ctx().guard.reset();
    let (_, now, _) = r.get(a).await;
    let mut pages = now["pages"].clone();
    pages[1]["cues"][0]["hold"] = json!(true);
    r.put(&format!("{a}/pages"), json!({"pages": pages})).await;
    let link = r.get(&format!("{a}/pages/p2/link")).await.1["link"].as_str().unwrap().to_owned();
    let press = format!("/lighting/_/press/p2?key={}", key_of(&link));
    CALLS.lock().unwrap().clear();
    assert_eq!(r.post(&press, json!({"cue": "c", "hold": true})).await.0, StatusCode::OK);
    assert_eq!(calls(), ["press c"], "held: still on");
    assert_eq!(r.post(&press, json!({"cue": "c", "release": true})).await.0, StatusCode::OK);
    assert_eq!(calls(), ["press c", "release c"]);
    CALLS.lock().unwrap().clear();
    r.post(&format!("{a}/press"), json!({"cue": "c"})).await;
    assert_eq!(calls(), ["press c", "release c"], "a caller that cannot hold gets a tap");
    CALLS.lock().unwrap().clear();
    r.post(&format!("{a}/press"), json!({"cue": "a"})).await;
    assert_eq!(calls(), ["press a"], "an ordinary cue is never released");
    r.stop().await;
}

#[tokio::test]
async fn a_page_name_cannot_close_the_page_or_its_script() {
    let r = rig();
    r.start().await;
    let key = "d".repeat(32);
    r.save(json!({"programs": [], "pages": [{"id": "p1", "name": "</title><script>alert(1)</script>&\"'", "key": key, "key_on": true, "cols": 2, "rows": 1,
        "cues": [{"id": "a", "name": "</script><img src=x>", "x": 0, "y": 0, "w": 1, "h": 1}]}]}));
    let (s, _, page) = r.get(&format!("/lighting/screen?lighting=p1&key={key}")).await;
    assert_eq!(s, StatusCode::OK);
    let (head, rest) = page.split_once("<title>").unwrap();
    let _ = head;
    let title = rest.split("</title>").next().unwrap();
    assert!(!title.contains('<') && title.contains("&lt;script&gt;"), "the title is escaped: {title}");
    let data = page.split("id=\"ltData\" type=\"application/json\">").nth(1).unwrap().split("</script>").next().unwrap();
    assert!(!data.contains('<') && !data.contains('>') && !data.contains('&') && !data.contains('\''), "nothing in the data can close the script: {data}");
    let parsed: Value = serde_json::from_str(data).unwrap();
    assert_eq!(parsed["page"]["cues"][0]["name"], json!("</script><img src=x>"), "yet it reads back as written");
    assert!(parsed["page"].get("key").is_none() && parsed["key"] == json!(key));
}

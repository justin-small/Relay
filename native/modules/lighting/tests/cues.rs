#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The cue interface through a fake program (`tests/test_lighting.py` ported): the programs listed with what each needs, the admin routes and their
//! permissions, the audit trail, the slide-tag hook, several programs at once, a press that is never repeated, health, and the module switched off.
//! One test, in order, since the fakes record into shared state.

mod fake;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use fake::rig;
use relay_core::caps::{BoardWidgets, TagAction};
use relay_core::future::BoxFuture;
use relay_core::net::Net;
use relay_core::HealthState;
use relay_module_lighting::backend::{self, Backend, BackendError, Caps, Cue, Fut, Kind, Program, Timing};
use relay_module_lighting::board_press;
use relay_module_lighting::routes::fire;
use serde_json::{json, Value};

static CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static SECOND: Mutex<Vec<String>> = Mutex::new(Vec::new());
static OPENED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static DROP: AtomicBool = AtomicBool::new(false);

struct Fake {
    second: bool,
}

const GONE: &str = "The lighting program did not answer. The cue may or may not have happened.";

impl Backend for Fake {
    fn caps(&self) -> Caps {
        Caps { list: true, state: true, level: !self.second }
    }
    fn list_cues(&self) -> Fut<'_, Vec<Cue>> {
        let second = self.second;
        Box::pin(async move {
            Ok(if second {
                vec![Cue::button("a", "Chorus"), Cue::button("z", "Strobe")]
            } else {
                vec![Cue::button("a", "Walk-in"), Cue::button("b", "Verse"), Cue::button("c", "Blackout"), Cue { id: "s9".into(), name: "House".into(), kind: "slider" }]
            })
        })
    }
    fn set_level<'a>(&'a self, cue: &'a str, percent: i64) -> Fut<'a, ()> {
        Box::pin(async move {
            CALLS.lock().unwrap().push(format!("level {cue} {percent}"));
            Ok(())
        })
    }
    fn levels(&self) -> Fut<'_, BTreeMap<String, i64>> {
        Box::pin(async { Ok(BTreeMap::from([("s9".to_owned(), 40)])) })
    }
    fn press<'a>(&'a self, cue: &'a str) -> Fut<'a, ()> {
        let second = self.second;
        Box::pin(async move {
            (if second { &SECOND } else { &CALLS }).lock().unwrap().push(format!("press {cue}"));
            if DROP.load(Ordering::SeqCst) {
                return Err(BackendError::new(GONE));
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
        let second = self.second;
        Box::pin(async move { Ok(if second { BTreeMap::from([("a".to_owned(), true), ("z".to_owned(), false)]) } else { BTreeMap::from([("a".to_owned(), true)]) }) })
    }
    fn cached_state(&self) -> Option<BTreeMap<String, bool>> {
        Some(if self.second { BTreeMap::from([("a".to_owned(), true), ("z".to_owned(), false)]) } else { BTreeMap::from([("a".to_owned(), true), ("b".to_owned(), false)]) })
    }
    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async { json!({"ok": true, "detail": "Fake is fine."}) })
    }
}

/// A program that cannot list (like Vista).
struct Blind;

impl Backend for Blind {
    fn press<'a>(&'a self, _cue: &'a str) -> Fut<'a, ()> {
        Box::pin(async { Err(BackendError::new(GONE)) })
    }
}

fn open_fake(p: Program, _net: Net, _t: Timing) -> Arc<dyn Backend> {
    OPENED.lock().unwrap().push((p.id.clone(), p.host));
    Arc::new(Fake { second: false })
}

fn open_second(p: Program, _net: Net, _t: Timing) -> Arc<dyn Backend> {
    OPENED.lock().unwrap().push((p.id.clone(), p.host));
    Arc::new(Fake { second: true })
}

fn open_blind(_p: Program, _net: Net, _t: Timing) -> Arc<dyn Backend> {
    Arc::new(Blind)
}

static FAKE: Kind = Kind { id: "fake", label: "Fake program", about: "", fields: &["host", "port"], default_port: 0, caps: Caps { list: true, state: true, level: true }, open: open_fake };
static SECOND_KIND: Kind = Kind { id: "second", label: "Second program", about: "", fields: &["host", "port"], default_port: 0, caps: Caps { list: true, state: true, level: false }, open: open_second };
static BLIND: Kind = Kind { id: "blind", label: "Blind program", about: "", fields: &["host", "port"], default_port: 0, caps: Caps { list: false, state: false, level: false }, open: open_blind };

fn calls() -> Vec<String> {
    CALLS.lock().unwrap().clone()
}

fn texts(v: &Value, key: &str) -> Vec<String> {
    v.as_array().unwrap().iter().map(|x| x[key].as_str().unwrap().to_owned()).collect()
}

#[tokio::test]
async fn the_cue_interface_end_to_end() {
    backend::register(&FAKE);
    backend::register(&SECOND_KIND);
    backend::register(&BLIND);
    let r = rig();
    let a = "/api/admin/lighting";
    r.start().await;

    // -- admin routes -----------------------------------------------------------------------------------------------------------------
    let (s, v, _) = r.get(a).await;
    assert_eq!((s, v["active"].clone(), v["cues"].clone()), (StatusCode::OK, json!(false), json!([])), "no program yet: nothing active");
    assert_eq!(texts(&v["backends"], "id"), ["blind", "fake", "lightkey", "qlcplus", "second", "thelightingcontroller", "vista"], "the programs are listed");
    let by_id = |id: &str| v["backends"].as_array().unwrap().iter().find(|b| b["id"] == json!(id)).unwrap().clone();
    for (id, fields, port) in [("qlcplus", json!(["host", "port", "functions"]), 9999), ("lightkey", json!(["host", "port", "fade"]), 21600), ("vista", json!(["host", "port", "console"]), 8000), ("thelightingcontroller", json!(["host", "port", "password"]), 7348), ("fake", json!(["host", "port"]), 0)] {
        assert_eq!((by_id(id)["fields"].clone(), by_id(id)["default_port"].clone()), (fields, json!(port)), "{id} says which fields it needs");
    }
    for id in ["qlcplus", "lightkey", "vista", "thelightingcontroller"] {
        assert!(!by_id(id)["about"].as_str().unwrap().is_empty(), "{id} says what it needs");
    }
    r.as_role("operator");
    assert_eq!(r.put(&format!("{a}/settings"), json!({"backend": "fake"})).await.0, StatusCode::FORBIDDEN, "an operator cannot choose the program");
    r.as_role("viewer");
    assert_eq!(r.post(&format!("{a}/press"), json!({"cue": "a"})).await.0, StatusCode::FORBIDDEN, "a viewer cannot fire");
    r.as_role("admin");

    let (s, v, _) = r.put(&format!("{a}/settings"), json!({"backend": "fake", "host": "10.0.0.5", "port": 1234, "password": "pw"})).await;
    assert_eq!((s, v["active"].clone(), v["can_list"].clone()), (StatusCode::OK, json!(true), json!(true)), "the program is chosen");
    assert!(v["programs"][0].get("password").is_none() && v["programs"][0]["has_password"] == json!(true), "the password is never sent back");
    assert_eq!(r.ctx().service.programs()[0]["password"], json!("pw"), "but it is kept");
    r.put(&format!("{a}/settings"), json!({"host": "10.0.0.6"})).await;
    assert_eq!(r.ctx().service.programs()[0]["password"], json!("pw"), "an empty password leaves the saved one");
    assert_eq!(r.ctx().service.programs()[0]["host"], json!("10.0.0.6"), "and the host changed");
    assert_eq!(r.put(&format!("{a}/settings"), json!({"host": "no spaces/please"})).await.0, StatusCode::BAD_REQUEST, "a bad address is a 400");
    assert_eq!(r.saved()["backend"], json!(""), "the flat settings from before #484 are blanked so the old password does not stay");
    let (_, v, _) = r.get(a).await;
    assert_eq!((texts(&v["cues"], "name"), v["state"].clone()), (vec!["Walk-in".to_owned(), "Verse".into(), "Blackout".into(), "House".into()], json!({"a": true})), "listed cues and state");
    assert_eq!((v["can_set_level"].clone(), v["levels"].clone(), v["cues"][3]["kind"].clone()), (json!(true), json!({"s9": 40}), json!("slider")), "a slider's level is listed");
    assert_eq!(r.post(&format!("{a}/test"), json!({})).await.1, json!({"ok": true, "detail": "Fake is fine."}), "the connection test");
    let no_body = {
        use axum::body::Body;
        use axum::http::Request;
        use relay_core::access::Peer;
        use tower::ServiceExt;
        let mut req = Request::builder().method("POST").uri(format!("{a}/test")).body(Body::empty()).unwrap();
        req.extensions_mut().insert(Peer([10, 0, 0, 9].into()));
        relay_core::Module::routes(&*r.module).oneshot(req).await.unwrap().status()
    };
    assert_eq!(no_body, StatusCode::OK, "the test needs no body");

    assert_eq!(r.put(&format!("{a}/pages"), json!({})).await.0, StatusCode::BAD_REQUEST, "pages must be a list");
    let (_, v, _) = r.put(&format!("{a}/pages"), json!({"pages": [{"name": "Worship", "cues": [{"id": "b", "name": "Verse"}]}]})).await;
    assert_eq!(texts(&v["pages"], "name"), ["Worship"], "pages are saved");

    CALLS.lock().unwrap().clear();
    r.as_role("operator");
    assert_eq!(r.post(&format!("{a}/press"), json!({"cue": "b"})).await.0, StatusCode::OK, "an operator fires a cue on a page");
    r.as_role("admin");
    assert_eq!(r.post(&format!("{a}/press"), json!({"cue": "c"})).await.0, StatusCode::OK, "the admin fires an unassigned listed cue");
    assert_eq!(r.post(&format!("{a}/press"), json!({"cue": "zzz"})).await.0, StatusCode::NOT_FOUND, "an unknown cue is 404");
    assert_eq!(r.post(&format!("{a}/press"), json!({})).await.0, StatusCode::BAD_REQUEST, "no cue is a 400");
    assert_eq!(r.post(&format!("{a}/release"), json!({"cue": "b"})).await.0, StatusCode::OK, "release");
    assert_eq!(calls(), ["press b", "press c", "release b"], "the program was told once each");

    CALLS.lock().unwrap().clear();
    r.as_role("viewer");
    assert_eq!(r.post(&format!("{a}/level"), json!({"cue": "s9", "level": 5})).await.0, StatusCode::FORBIDDEN, "a viewer cannot set a level");
    r.as_role("operator");
    assert_eq!(r.post(&format!("{a}/level"), json!({"cue": "s9", "level": 70})).await.0, StatusCode::OK, "an operator sets a level");
    r.as_role("admin");
    assert_eq!(r.post(&format!("{a}/level"), json!({"cue": "s9", "level": 101})).await.0, StatusCode::BAD_REQUEST, "a level over 100 is refused");
    assert_eq!(r.post(&format!("{a}/level"), json!({"cue": "s9", "level": "5"})).await.0, StatusCode::BAD_REQUEST, "a text level is refused");
    assert_eq!(r.post(&format!("{a}/level"), json!({"cue": "s9", "level": 5.0})).await.0, StatusCode::BAD_REQUEST, "a fraction is not a whole number");
    assert_eq!(r.post(&format!("{a}/level"), json!({"cue": "zzz", "level": 5})).await.0, StatusCode::NOT_FOUND, "a level on an unknown cue is 404");
    assert_eq!(calls(), ["level s9 70"], "the program was told once");
    assert_eq!(r.put(&format!("{a}/settings"), json!({"functions": true})).await.1["programs"][0]["functions"], json!(true), "the functions setting is saved");
    r.put(&format!("{a}/settings"), json!({"functions": false})).await;
    assert_eq!(r.post(&format!("{a}/press"), json!("not an object")).await.0, StatusCode::UNPROCESSABLE_ENTITY, "a body that is not an object is a 422");

    // -- audit trail ------------------------------------------------------------------------------------------------------------------
    assert!(r.notes().contains(&"Lighting: Worship, Verse".to_owned()), "a press is recorded with the page and the cue: {:?}", r.notes());
    assert!(r.notes().contains(&"Lighting: House to 70%".to_owned()), "a level says where it went: {:?}", r.notes());

    // -- the slide tag hook -----------------------------------------------------------------------------------------------------------
    CALLS.lock().unwrap().clear();
    assert_eq!(fire(r.ctx(), "b", None, false, "").await, json!({"ok": true}), "fire reaches the module");
    CALLS.lock().unwrap().clear();
    let c = fire(r.ctx(), "c", None, false, "").await;
    assert_eq!((c["ok"].clone(), calls()), (json!(false), Vec::<String>::new()), "a cue not on a page cannot be fired");
    let tag = r.host.using::<TagAction>("tag.action.light").expect("the tag action is offered while on");
    let said = (tag.0)(Some(" verse ".into())).await;
    assert_eq!((said, calls()), (Ok("Lighting cue verse fired.".to_owned()), vec!["press b".to_owned()]), "a cue is fired by its name, any case, and the program was told its id");
    let said = (tag.0)(Some("Blackout".into())).await;
    assert!(said.as_ref().is_err_and(|e| e.contains("name")), "a name that is not on a page is refused: {said:?}");
    assert!((tag.0)(None).await.is_err(), "a tag with no name says what it needs");
    assert!(r.audit().contains(&"Lighting: Worship, Verse (from a ProPresenter slide tag)".to_owned()), "a tag press is recorded as coming from the slide tag: {:?}", r.audit());
    CALLS.lock().unwrap().clear();
    r.put(&format!("{a}/settings"), json!({"backend": "blind"})).await;
    r.put(&format!("{a}/pages"), json!({"pages": [{"name": "Hand", "cues": [{"id": "g1", "name": "Hand cue"}]}]})).await;
    let (_, v, _) = r.get(a).await;
    assert_eq!((v["can_list"].clone(), v["cues"].clone(), v["pages"].as_array().unwrap().len()), (json!(false), json!([]), 1), "a program that cannot list shows no cues but keeps its pages");
    r.as_role("operator");
    assert_eq!(r.post(&format!("{a}/press"), json!({"cue": "g1"})).await.0, StatusCode::BAD_GATEWAY, "a hand-added cue can be fired from the page");
    r.as_role("admin");
    r.put(&format!("{a}/settings"), json!({"backend": "fake"})).await;

    // -- several programs at once -----------------------------------------------------------------------------------------------------
    CALLS.lock().unwrap().clear();
    OPENED.lock().unwrap().clear();
    let (s, v, _) = r.put(&format!("{a}/settings"), json!({"programs": [
        {"id": "main", "name": "Sanctuary", "backend": "fake", "host": "10.0.0.5", "password": "one"},
        {"name": "Youth room", "backend": "second", "host": "10.0.0.9", "password": "two"},
        {"name": "Lobby", "backend": "fake", "host": "10.0.0.7"}]})).await;
    let ids = texts(&v["programs"], "id");
    assert_eq!((s, ids.clone(), v["programs"].as_array().unwrap().iter().map(|p| p["active"].clone()).collect::<Vec<_>>()), (StatusCode::OK, vec!["main".to_owned(), "p2".into(), "p3".into()], vec![json!(true); 3]), "three programs, two of the same kind");
    assert!(v["programs"].as_array().unwrap().iter().all(|p| p.get("password").is_none()), "no password comes back");
    assert_eq!(r.ctx().service.programs().iter().map(|p| p["password"].as_str().unwrap().to_owned()).collect::<Vec<_>>(), ["one", "two", ""], "each program keeps its own password");
    assert_eq!(OPENED.lock().unwrap().clone(), [("main".to_owned(), "10.0.0.5".to_owned()), ("p2".into(), "10.0.0.9".into()), ("p3".into(), "10.0.0.7".into())], "each backend got its own program's settings");
    let (_, v, _) = r.get(a).await;
    let listed: Vec<(String, String)> = v["cues"].as_array().unwrap().iter().filter(|c| ["Walk-in", "Chorus", "Strobe"].contains(&c["name"].as_str().unwrap())).map(|c| (c["id"].as_str().unwrap().to_owned(), c["program"].as_str().unwrap().to_owned())).collect();
    assert_eq!(listed, [("a", "main"), ("p2:a", "p2"), ("p2:z", "p2"), ("p3:a", "p3")].map(|(a, b)| (a.to_owned(), b.to_owned())), "every program's cues are listed, the first bare and the others prefixed");
    let want = json!({"a": true, "p2:a": true, "p2:z": false});
    let got: Value = ["a", "p2:a", "p2:z"].iter().map(|k| ((*k).to_owned(), v["state"][k].clone())).collect::<serde_json::Map<_, _>>().into();
    assert_eq!(got, want, "two programs both having a cue a do not clash");
    r.put(&format!("{a}/pages"), json!({"pages": [{"name": "Both", "cues": [{"id": "b", "name": "Verse"}, {"id": "p2:a", "name": "Chorus"}]}]})).await;
    CALLS.lock().unwrap().clear();
    SECOND.lock().unwrap().clear();
    r.as_role("operator");
    assert_eq!((r.post(&format!("{a}/press"), json!({"cue": "p2:a"})).await.0, r.post(&format!("{a}/press"), json!({"cue": "b"})).await.0), (StatusCode::OK, StatusCode::OK), "a cue goes to its own program");
    assert_eq!((SECOND.lock().unwrap().clone(), calls()), (vec!["press a".to_owned()], vec!["press b".to_owned()]), "only that program was told");
    assert_eq!(r.post(&format!("{a}/press"), json!({"cue": "p9:a"})).await.0, StatusCode::NOT_FOUND, "a program that is not there is not a prefix");
    r.as_role("admin");
    let (_, v, _) = r.put(&format!("{a}/settings"), json!({"programs": [{"id": "main", "backend": "fake", "host": "10.0.0.5"}]})).await;
    assert_eq!(texts(&v["programs"], "id"), ["main"], "a program removed leaves the rest");
    let kept: Value = serde_json::from_str(r.saved()["passwords"].as_str().filter(|s| !s.is_empty()).unwrap_or("{}")).unwrap();
    assert_eq!(kept, json!({"main": "one"}), "its password does not linger, the kept one stays");
    assert_eq!(r.post(&format!("{a}/test"), json!({"program": "main"})).await.1, json!({"ok": true, "detail": "Fake is fine."}), "test one program");
    r.put(&format!("{a}/settings"), json!({"programs": [{"id": "main", "backend": "fake"}, {"backend": "blind"}]})).await;
    let all = r.post(&format!("{a}/test"), json!({})).await.1;
    assert!(all["detail"].as_str().unwrap().contains("Fake is fine."), "a test of all says each program: {all}");
    assert_eq!(all["ok"], json!(false), "and is ok only when every program is");
    let health = r.health();
    assert_eq!(health.state, HealthState::Warn, "a program whose test failed is not ready");
    assert!(health.detail.contains("no connection test"), "health says what is wrong: {}", health.detail);
    r.post(&format!("{a}/test"), json!({"program": "main"})).await;
    assert_eq!(r.health().state, HealthState::Warn, "another program answering does not clear it");
    r.put(&format!("{a}/settings"), json!({"programs": [{"id": "main", "backend": "fake"}]})).await;
    let missing = r.post(&format!("{a}/test"), json!({"program": "nope"})).await.1;
    assert_eq!(missing, json!({"ok": false, "detail": "Choose the lighting program first."}), "a program that is not there cannot be tested");

    // -- boards -----------------------------------------------------------------------------------------------------------------------
    r.put(&format!("{a}/pages"), json!({"pages": [{"name": "Worship", "cues": [{"id": "a", "name": "Walk-in", "style": {"bg": "#112233"}}, {"id": "b", "name": "Verse"}]}]})).await;
    let widgets = r.host.using::<BoardWidgets>("board.widgets.lighting").expect("the widgets are offered while on");
    let defs = (widgets.definitions)();
    assert_eq!((defs.len(), defs[0]["type"].clone(), defs[0]["press_permission"].clone()), (1, json!("lighting.cue"), json!("lighting.control")), "one cue button");
    assert_eq!(defs[0]["fields"][0]["options"], json!([["a", "Walk-in"], ["b", "Verse"]]), "its choices are the cues on the pages");
    assert_eq!(defs[0]["presets"][0], json!({"name": "Walk-in", "props": {"cue": "a"}, "style": defs[0]["presets"][0]["style"]}), "a preset per cue");
    assert_eq!(defs[0]["presets"][0]["style"]["bg"], json!("#112233"));
    let shown = (widgets.data)(&[json!({"id": "i1", "props": {"cue": "a"}}), json!({"id": "i2", "props": {"cue": "b"}}), json!({"id": "i3", "props": {}})]);
    assert_eq!(shown, json!({"i1": {"lit": true}, "i2": {"lit": false}, "i3": {"lit": false}}), "which are lit, from what the program last said");
    CALLS.lock().unwrap().clear();
    assert_eq!(board_press(r.ctx(), &json!({"props": {"cue": "a"}}), None).await, json!({"ok": true}), "a press on a board");
    assert_eq!(calls(), ["press a"]);
    assert_eq!(board_press(r.ctx(), &json!({"props": {}}), None).await, json!({"ok": false, "error": "Choose the cue for this button."}));
    let refused = board_press(r.ctx(), &json!({"props": {"cue": "zzz"}}), None).await;
    assert_eq!(refused, json!({"ok": false, "error": "The lighting program did not take that press."}), "a cue not on a page is refused in the board's words");

    // -- a dropped connection is never retried ------------------------------------------------------------------------------------------
    CALLS.lock().unwrap().clear();
    DROP.store(true, Ordering::SeqCst);
    r.as_role("operator");
    let (s, v, text) = r.post(&format!("{a}/press"), json!({"cue": "b"})).await;
    assert_eq!((s, v["error"].as_str().unwrap().contains("may or may not")), (StatusCode::BAD_GATEWAY, true), "the operator is told");
    assert!(!text.contains("secret detail"), "and the error does not leak the library's text");
    assert_eq!(calls(), ["press b"], "the press was tried exactly once");
    DROP.store(false, Ordering::SeqCst);
    r.as_role("admin");

    // -- health -----------------------------------------------------------------------------------------------------------------------
    assert!(fake::until(5.0, || r.health().state == HealthState::Ok).await, "ready once it has answered: {}", r.health().detail);
    r.put(&format!("{a}/settings"), json!({"programs": []})).await;
    assert_eq!(r.health().state, HealthState::Warn, "no program is a warning");
    r.put(&format!("{a}/settings"), json!({"programs": [{"id": "main", "backend": "nothing-ships-this"}]})).await;
    assert_eq!(r.health().state, HealthState::Error, "a program this version does not have is an error");

    // -- switched off -----------------------------------------------------------------------------------------------------------------
    r.stop().await;
    assert!(r.host.using::<TagAction>("tag.action.light").is_none(), "the slide tag does nothing while lighting is off");
    assert!(!r.ctx().service.any_open(), "no program is held open");
    r.start().await;
    r.stop().await;
}

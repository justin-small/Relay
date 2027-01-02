#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! A touch panel paired with one desk (#1276): what it is told before and after, what each access lets it do, and that a second desk, a pairing
//! taken back, an old code and a desk that is away all leave the desk alone.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use common::fakes::{lock, wait_for, Osc};
use common::rig::{desk, rig, Rig, A};
use http_body_util::BodyExt;
use relay_core::caps::{page_ref, pairing_code, PanelCert, PanelDirectory, PanelsCap, PANELS, PANEL_CERT};
use relay_core::Module;
use relay_module_audio_mixers::osc::Arg;
use relay_module_audio_mixers::pairing::{Access, Asked, Pending, CODE_FOR, PANELS_MAX, PENDING_FOR};
use relay_module_audio_mixers::settings::{clean_settings, public};
use serde_json::{json, Value};
use tower::ServiceExt;

struct Panels;

impl PanelDirectory for Panels {
    fn known(&self, id: &str) -> bool {
        id == panel() || id == "2".repeat(32)
    }
    fn control_key(&self, _id: &str) -> Option<String> {
        None
    }
    fn service(&self, _id: &str) -> Value {
        Value::Null
    }
    fn display_name(&self, _id: &str) -> String {
        "Sound booth".to_owned()
    }
}

fn panel() -> String {
    "1".repeat(32)
}

fn key() -> String {
    "b".repeat(32)
}

fn code(key: &str) -> String {
    pairing_code(&vec!["AA"; 32].join(":"), key)
}

/// Two desks that answer, and everything a panel needs of core.
async fn site() -> (Rig, Osc, Osc) {
    let (a, b) = (Osc::start(false).await, Osc::start(false).await);
    a.set("/ch/01/config/name", Arg::from("Lead"));
    a.set("/ch/01/mix/fader", Arg::Float(0.5));
    a.set("/ch/01/mix/on", Arg::Int(1));
    let r = rig(json!({"desks": [desk("x", "FOH", "x32", a.port), desk("y", "Monitors", "x32", b.port)]}));
    r.host.provide("core", PANELS, Arc::new(PanelsCap(Arc::new(Panels))));
    r.host.provide("core", PANEL_CERT, Arc::new(PanelCert { fingerprint: Box::new(|| vec!["AA"; 32].join(":")), port: Box::new(|| 8443) }));
    r.start().await;
    *lock(&r.board.held) = ["audio_mixers.view", "audio_mixers.control", "audio_mixers.manage"].map(str::to_owned).into();
    let d = r.service().desk("x").unwrap();
    wait_for("the first channel", || d.mirror.strip("in1").is_some_and(|s| s.name.is_some() && s.muted == Some(false) && s.db == Some(-10.0))).await;
    (r, a, b)
}

async fn ask(r: &Rig, what: &str, extra: Value) -> (StatusCode, Value) {
    let mut body = json!({"panel": panel(), "key": key()});
    for (k, v) in extra.as_object().unwrap() {
        body[k] = v.clone();
    }
    r.send(Method::POST, &format!("/mixer/_panel/{what}"), Some(body)).await
}

async fn pair_as(r: &Rig, access: &str) {
    assert_eq!(ask(r, "state", json!({"pair": true, "desk": page_ref("audio_mixers", "x")})).await.1, json!({"state": "pair", "name": "FOH"}));
    let (st, body) = r.send(Method::POST, &format!("{A}/x/panels/{}", panel()), Some(json!({"code": code(&key()), "access": access}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_panel_is_paired_by_its_code_and_then_mixes_its_own_desk() {
    let (r, x, y) = site().await;
    let uri = format!("{A}/x/panels/{}", panel());
    // Until it is paired it is told nothing of the desk and can change nothing.
    assert_eq!(ask(&r, "state", json!({})).await, (StatusCode::OK, json!({"state": "unpaired"})));
    assert_eq!(r.send(Method::GET, A, None).await.1["panels"], json!([]), "a panel nobody is pairing does not wait on the page");
    for route in ["wall", "channel", "sends", "scenes", "control"] {
        assert_eq!(ask(&r, route, json!({"action": "mute", "strip": "in1", "value": true, "was": false, "n": 1, "to": "mix1"})).await.0, StatusCode::FORBIDDEN, "{route}");
    }
    assert_eq!(ask(&r, "state", json!({"panel": "3".repeat(32)})).await.0, StatusCode::NOT_FOUND, "a panel nobody has heard of");
    assert_eq!(ask(&r, "state", json!({"key": "nope"})).await.0, StatusCode::NOT_FOUND);
    assert_eq!(ask(&r, "state", json!({"pair": true, "desk": "0".repeat(16)})).await.1, json!({"state": "no_desk"}));
    let tunnelled = Request::post("/mixer/_panel/state").header("cf-ray", "1").body(Body::from(json!({"panel": panel(), "key": key()}).to_string())).unwrap();
    assert_eq!(r.module.routes().oneshot(tunnelled).await.unwrap().status(), StatusCode::NOT_FOUND, "never through the remote access tunnel");

    // It waits with its code, for the desk it chose.
    assert_eq!(ask(&r, "state", json!({"pair": true, "desk": page_ref("audio_mixers", "x")})).await.1["state"], json!("pair"));
    let (_, page) = r.send(Method::GET, A, None).await;
    assert_eq!(page["panels"], json!([{"id": panel(), "name": "Sound booth", "paired": false, "desk": null, "access": null, "code": code(&key()), "wants": "x"}]));
    for (what, body, want) in [
        ("another code", json!({"code": "0000 0000 0000 0000", "access": "mix"}), StatusCode::CONFLICT),
        ("no access", json!({"code": code(&key())}), StatusCode::BAD_REQUEST),
        ("an unknown access", json!({"code": code(&key()), "access": "root"}), StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(r.send(Method::POST, &uri, Some(body)).await.0, want, "{what}");
    }
    let other = format!("{A}/y/panels/{}", panel());
    assert_eq!(r.send(Method::POST, &other, Some(json!({"code": code(&key()), "access": "mix"}))).await.0, StatusCode::CONFLICT, "not a desk it did not ask for");
    pair_as(&r, "mix").await;
    let (_, page) = r.send(Method::GET, A, None).await;
    assert_eq!((&page["panels"][0]["paired"], &page["panels"][0]["desk"], &page["panels"][0]["access"], &page["panels"][0]["code"]), (&json!(true), &json!("x"), &json!("mix"), &Value::Null));
    assert!(!page.to_string().contains("key_sha") && page["settings"].get("panels").is_none(), "the page never sees the key's hash");

    // Paired: it mixes its own desk, whatever desk it names.
    let (_, st) = ask(&r, "state", json!({})).await;
    assert_eq!((&st["state"], &st["name"], &st["access"], &st["can"]["sends"]), (&json!("ok"), &json!("FOH"), &json!("mix"), &json!(true)));
    let mute = json!({"action": "mute", "strip": "in1", "value": true, "was": false, "desk": "y"});
    assert_eq!(ask(&r, "control", mute.clone()).await, (StatusCode::OK, json!({"ok": true})));
    wait_for("the mute", || x.heard("/ch/01/mix/on", &[Arg::Int(0)])).await;
    assert!(!y.heard("/ch/01/mix/on", &[Arg::Int(0)]), "the second desk is left alone");
    assert!(lock(&r.board.notes).iter().any(|n| n == &("audio_mixers.mute".to_owned(), "FOH: muted Lead (panel Sound booth)".to_owned())), "the log names the panel");
    assert_eq!(ask(&r, "state", json!({"key": "c".repeat(32)})).await.1, json!({"state": "unpaired"}), "another key is not the panel");

    // Somebody else moved first: nothing is put back over it.
    let d = r.service().desk("x").unwrap();
    wait_for("the desk's answer", || d.mirror.strip("in1").unwrap().muted == Some(true)).await;
    assert_eq!(ask(&r, "control", mute).await, (StatusCode::CONFLICT, json!({"error": "Someone else changed that first."})));
    let sent = x.times_heard("/ch/01/mix/fader");
    for (was, want) in [(json!(-20.0), StatusCode::CONFLICT), (Value::Null, StatusCode::CONFLICT)] {
        assert_eq!(ask(&r, "control", json!({"action": "level", "strip": "in1", "value": 0, "was": was})).await.0, want);
    }
    assert_eq!(ask(&r, "control", json!({"action": "level", "strip": "in1", "value": 0})).await.0, StatusCode::BAD_REQUEST, "it must say what it showed");
    assert_eq!(x.times_heard("/ch/01/mix/fader"), sent, "a refused change never reaches the desk");
    assert_eq!(ask(&r, "control", json!({"action": "level", "strip": "in1", "value": -5, "was": -10.0})).await.0, StatusCode::OK);

    // Sends on faders.
    assert_eq!(ask(&r, "control", json!({"action": "send", "strip": "in1", "to": "mix3", "on": true})).await.0, StatusCode::BAD_REQUEST, "never at unity by default");
    assert_eq!(ask(&r, "control", json!({"action": "send", "strip": "in1", "to": "mix3", "on": true, "db": -10.0})).await.0, StatusCode::OK);
    wait_for("the send", || d.mirror.strip("in1").unwrap().sends.get(&3) == Some(&(Some(true), Some(-10.0)))).await;
    let (_, sends) = ask(&r, "sends", json!({"to": "mix3"})).await;
    assert_eq!((&sends["to"], &sends["sends"]["in1"]), (&json!("mix3"), &json!({"on": true, "pre": null, "db": -10.0})));
    let stale = json!({"action": "send", "strip": "in1", "to": "mix3", "on": true, "db": 0.0, "was": {"on": true, "db": -30.0}});
    assert_eq!(ask(&r, "control", stale).await.0, StatusCode::CONFLICT);
    assert_eq!(ask(&r, "sends", json!({"to": "main1"})).await.0, StatusCode::CONFLICT);
    assert_eq!(ask(&r, "sends", json!({"to": "mix99"})).await.0, StatusCode::NOT_FOUND);

    // Only what it was allowed.
    for action in ["name", "colour", "assign", "preamp", "scene"] {
        assert_eq!(ask(&r, "control", json!({"action": action, "strip": "in1", "value": 1, "confirm": true})).await.0, StatusCode::FORBIDDEN, "{action}");
    }
    assert_eq!(r.send(Method::PUT, &uri, Some(json!({"access": "full"}))).await.0, StatusCode::OK);
    assert_eq!(ask(&r, "control", json!({"action": "name", "strip": "in1", "value": "Vox", "was": "Lead"})).await.0, StatusCode::OK);
    assert_eq!(ask(&r, "control", json!({"action": "scene", "value": 3})).await.0, StatusCode::BAD_REQUEST, "a recall is confirmed first");
    assert_eq!(ask(&r, "control", json!({"action": "scene", "value": 3, "confirm": true})).await.0, StatusCode::OK);
    wait_for("the recall", || x.heard("/-action/goscene", &[Arg::Int(2)])).await;
    assert_eq!(r.send(Method::PUT, &uri, Some(json!({"access": "monitor"}))).await.0, StatusCode::OK);
    assert_eq!(ask(&r, "control", json!({"action": "mute", "strip": "in2", "value": true, "was": null})).await.0, StatusCode::FORBIDDEN, "monitoring only");
    assert_eq!(ask(&r, "scenes", json!({})).await.1["most"], json!(100), "but it may look");

    // Taken back: at once, and its key is never asked about again on the page.
    assert_eq!(r.send(Method::DELETE, &other, None).await.0, StatusCode::NOT_FOUND, "not by way of another desk");
    assert_eq!(r.send(Method::DELETE, &uri, None).await.0, StatusCode::OK);
    assert_eq!(ask(&r, "control", json!({"action": "mute", "strip": "in1", "value": false, "was": true})).await.0, StatusCode::FORBIDDEN);
    assert_eq!(ask(&r, "state", json!({})).await.1, json!({"state": "unpaired"}));
    assert_eq!(r.send(Method::GET, A, None).await.1["panels"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_desk_that_is_away_takes_nothing_and_a_removed_desk_unpairs() {
    let (r, x, _y) = site().await;
    pair_as(&r, "full").await;
    let d = r.service().desk("x").unwrap();
    d.driver.stop().await;
    let sent = x.times_heard("/ch/01/mix/on");
    let (st, said) = ask(&r, "control", json!({"action": "mute", "strip": "in1", "value": true, "was": false})).await;
    assert_eq!((st, said), (StatusCode::CONFLICT, json!({"error": relay_module_audio_mixers::drivers::NOT_CONNECTED})));
    assert_eq!(x.times_heard("/ch/01/mix/on"), sent);
    let (st, _) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"desks": [r.service().settings()["desks"][1]]}))).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ask(&r, "state", json!({})).await.1, json!({"state": "unpaired"}));
}

#[tokio::test(flavor = "multi_thread")]
async fn setting_up_a_panel_is_for_managers() {
    let (r, _x, _y) = site().await;
    ask(&r, "state", json!({"pair": true, "desk": page_ref("audio_mixers", "x")})).await;
    lock(&r.board.refuse).push("audio_mixers.manage");
    *lock(&r.board.held) = ["audio_mixers.view", "audio_mixers.control"].map(str::to_owned).into();
    assert!(r.send(Method::GET, A, None).await.1.get("panels").is_none(), "an operator does not see the codes");
    let uri = format!("{A}/x/panels/{}", panel());
    for (method, body) in [(Method::POST, json!({"code": code(&key()), "access": "full"})), (Method::PUT, json!({"access": "full"})), (Method::DELETE, json!({}))] {
        assert_eq!(r.send(method, &uri, Some(body)).await.0, StatusCode::FORBIDDEN);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paired_panel_follows_its_desk_until_it_is_unpaired() {
    let (r, x, _y) = site().await;
    pair_as(&r, "mix").await;
    let req = Request::post("/mixer/_panel/wall").body(Body::from(json!({"panel": panel(), "key": key()}).to_string())).unwrap();
    let res = r.module.routes().oneshot(req).await.unwrap();
    assert_eq!(res.headers()["content-type"], "text/event-stream");
    let mut body = res.into_body();
    let mut text = String::new();
    // Read until `want` has been said, within the harness's usual five seconds.
    macro_rules! until {
        ($want:expr) => {
            tokio::time::timeout(Duration::from_secs(5), async {
                while !text.contains($want) {
                    let frame = body.frame().await.expect("the stream is open").unwrap();
                    text.push_str(std::str::from_utf8(frame.data_ref().unwrap()).unwrap());
                }
            })
            .await
            .unwrap_or_else(|_| panic!("no {} in {text}", $want))
        };
    }
    until!(r#"["in1","Lead",null,-10.0,false]"#);
    assert!(text.contains(r#"["mix1","#) && text.contains(r#"["dca1","#), "every kind of strip");
    x.say("/ch/01/mix/on", &[Arg::Int(0)]).await;
    until!(r#"["in1","Lead",null,-10.0,true]"#);
    assert_eq!(r.send(Method::DELETE, &format!("{A}/x/panels/{}", panel()), None).await.0, StatusCode::OK);
    until!(r#"{"type":"unpaired"}"#);
    let end = tokio::time::timeout(Duration::from_secs(5), body.frame()).await.expect("the stream ends");
    assert!(end.is_none());
}

#[test]
fn a_code_grows_old_and_a_panel_that_stops_asking_is_forgotten() {
    let (p, now) = (Pending::default(), Instant::now());
    assert_eq!(p.ask("a", "k", "x", now), Asked::New);
    assert_eq!(p.ask("a", "k", "x", now), Asked::Waiting);
    assert_eq!(p.ask("a", "k", "y", now), Asked::New, "it chose another desk");
    assert_eq!(p.get("a", now), Some(("k".to_owned(), "y".to_owned())));
    assert_eq!(p.get("a", now + PENDING_FOR), None, "it has stopped asking");
    let step = PENDING_FOR / 2;
    let mut t = now;
    while t + step < now + CODE_FOR {
        t += step;
        assert_eq!(p.ask("a", "k", "y", t), Asked::Waiting);
    }
    t += step;
    assert_eq!(p.ask("a", "k", "y", t), Asked::Expired);
    assert_eq!(p.get("a", t), None, "an old code pairs nothing");
    assert_eq!(p.ask("a", "k2", "y", t), Asked::New, "the panel makes another key");
    for i in 1..PANELS_MAX {
        assert_eq!(p.ask(&format!("p{i}"), "k", "x", t), Asked::New);
    }
    assert_eq!(p.ask("one more", "k", "x", t), Asked::Full);
    assert_eq!(p.ask("a", "k3", "x", t), Asked::New, "one already waiting may start again");
}

#[test]
fn every_access_names_what_it_allows() {
    let all = ["mute", "level", "send", "name", "colour", "assign", "preamp", "scene", "anything else"];
    let may = |a: Access| all.iter().copied().filter(|x| a.allows(x)).collect::<Vec<_>>();
    assert!(may(Access::Monitor).is_empty());
    assert_eq!(may(Access::Mix), ["mute", "level", "send"]);
    assert_eq!(may(Access::Full), all[..8]);
    for a in [Access::Monitor, Access::Mix, Access::Full] {
        assert_eq!(Access::parse(a.id()), Some(a));
    }
}

#[test]
fn a_saved_pairing_is_cleaned_and_never_leaves_with_the_settings() {
    let good = json!({"desk": "x", "access": "mix", "key_sha": "a".repeat(64)});
    let with = |field: &str, v: Value| {
        let mut p = good.clone();
        p[field] = v;
        p
    };
    let raw = json!({"desks": [{"id": "x", "model": "x32"}], "panels": {
        "1".repeat(32): good, "2".repeat(32): with("desk", json!("gone")), "3".repeat(32): with("access", json!("root")),
        "4".repeat(32): with("key_sha", json!("short")), "not a panel": good, "5".repeat(32): "nonsense",
    }});
    let s = clean_settings(&raw);
    assert_eq!(s["panels"], json!({"1".repeat(32): good}));
    assert_eq!(clean_settings(&s), s);
    assert!(public(&s).get("panels").is_none() && public(&s)["desks"] == s["desks"], "a snapshot cannot bring a pairing back");
    assert!(clean_settings(&json!({})).get("panels").is_none());
}

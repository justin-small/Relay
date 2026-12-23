//! The admin routes (`test_audio_mixers.py`'s routes sections and `test_ah_showfile.py`'s upload): permissions, the settings, the long poll, the control of a
//! connected desk, the watchdog's baseline, the name push, and a show file uploaded for a desk's patch.

mod common;

use axum::http::{Method, StatusCode};
use common::fakes::{wait_for, Osc};
use common::rig::{desk, rig, A};
use common::*;
use relay_module_audio_mixers::drivers::NOT_CONNECTED;
use relay_module_audio_mixers::osc::Arg;
use serde_json::{json, Value};

fn held(r: &common::rig::Rig, perms: &[&str]) {
    *common::fakes::lock(&r.board.held) = perms.iter().map(|p| (*p).to_owned()).collect();
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_and_permissions() {
    // A desk that never answers, so "not connected" holds however long the machine takes.
    let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let r = rig(json!({}));
    r.start().await;
    held(&r, &["audio_mixers.manage", "audio_mixers.control", "audio_mixers.view"]);
    let (st, body) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"desks": [{"model": "x32", "name": "FOH", "host": "127.0.0.1", "port": port}]}))).await;
    assert_eq!(st, StatusCode::OK);
    let did = body["settings"]["desks"][0]["id"].as_str().unwrap().to_owned();
    assert!(did.starts_with('d') && did.len() == 8, "a new id: {did}");
    for (what, payload, want) in [
        ("a bad address", json!({"desks": [{"model": "x32", "host": "not a host!"}]}), StatusCode::BAD_REQUEST),
        ("an unknown model", json!({"desks": [{"model": "nope"}]}), StatusCode::BAD_REQUEST),
        ("nine desks", json!({"desks": vec![json!({"model": "x32"}); 9]}), StatusCode::BAD_REQUEST),
        ("a desk that is not an object", json!({"desks": [3]}), StatusCode::BAD_REQUEST),
        ("nothing to save", json!({"junk": 1}), StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(payload)).await.0, want, "{what}");
    }
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!([1]))).await.0, StatusCode::UNPROCESSABLE_ENTITY, "a body that is not an object");
    // A viewer.
    r.board.refuse.lock().unwrap().extend(["audio_mixers.manage", "audio_mixers.control"]);
    held(&r, &["audio_mixers.view"]);
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"desks": []}))).await.0, StatusCode::FORBIDDEN, "a viewer cannot set up");
    let (st, view) = r.send(Method::GET, A, None).await;
    assert_eq!(st, StatusCode::OK, "a viewer can read");
    assert!(view["settings"].get("watchdog").is_none(), "a viewer does not see the watchdog");
    assert_eq!(r.send(Method::POST, &format!("{A}/{did}/control"), Some(json!({"action": "mute", "strip": "in1", "value": true}))).await.0, StatusCode::FORBIDDEN, "a viewer cannot mute");
    assert_eq!(r.send(Method::POST, &format!("{A}/{did}/baseline"), None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(r.send(Method::GET, &format!("{A}/names"), None).await.0, StatusCode::FORBIDDEN, "a viewer cannot preview names");
    // An operator.
    r.board.refuse.lock().unwrap().retain(|p| *p != "audio_mixers.control");
    held(&r, &["audio_mixers.view", "audio_mixers.control"]);
    let (st, said) = r.send(Method::POST, &format!("{A}/{did}/control"), Some(json!({"action": "mute", "strip": "in1", "value": true}))).await;
    assert_eq!((st, said), (StatusCode::CONFLICT, json!({"error": NOT_CONNECTED})), "an operator may, but the desk is not connected yet");
    assert_eq!(r.send(Method::POST, &format!("{A}/{did}/control"), Some(json!({"action": "explode"}))).await.0, StatusCode::BAD_REQUEST, "nothing to do");
    assert_eq!(r.send(Method::POST, &format!("{A}/nope/control"), Some(json!({"action": "mute"}))).await.0, StatusCode::NOT_FOUND);
    assert_eq!(r.send(Method::POST, &format!("{A}/{did}/baseline"), None).await.0, StatusCode::FORBIDDEN, "an operator cannot save a baseline");
    assert_eq!(r.send(Method::POST, &format!("{A}/names"), Some(json!({"rows": [{"key": "x", "name": "y"}]}))).await.0, StatusCode::BAD_REQUEST, "names need a confirm");
    assert_eq!(r.send(Method::POST, &format!("{A}/names"), Some(json!({"confirm": true}))).await.0, StatusCode::BAD_REQUEST, "and some rows");
    // The administrator again.
    r.board.refuse.lock().unwrap().clear();
    held(&r, &["audio_mixers.view", "audio_mixers.control", "audio_mixers.manage"]);
    assert_eq!(r.send(Method::POST, &format!("{A}/{did}/baseline"), None).await.0, StatusCode::CONFLICT, "not connected: no baseline");
    *common::fakes::lock(&r.board.people) = vec![json!({"id": 3, "name": "Dana"})];
    assert_eq!(r.send(Method::GET, &format!("{A}/people"), None).await.1, json!({"people": [{"id": 3, "name": "Dana"}]}), "people for the watchdog");
    assert_eq!(r.send(Method::GET, &format!("{A}/wait?since=-5"), None).await.0, StatusCode::OK, "the long poll answers");
    let (_, full) = r.send(Method::GET, A, None).await;
    assert!(full["models"].as_array().unwrap().iter().all(|m| m["tested"] == json!(false)), "models listed, all untested");
    assert_eq!(full["models"].as_array().unwrap().len(), 22);
    assert_eq!(full["max_desks"], json!(8));
    assert!(full["settings"].get("watchdog").is_some(), "the administrator sees the watchdog");
    let notes = r.board.notes.lock().unwrap().clone();
    assert_eq!(notes[0].0, "audio_mixers.settings", "setting up is written to the audit log");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_long_poll_waits_for_a_change() {
    let fx = Osc::start(false).await;
    fx.set("/ch/01/config/name", Arg::from("Lead"));
    let r = rig(json!({"desks": [desk("x", "FOH", "x32", fx.port)]}));
    r.start().await;
    held(&r, &["audio_mixers.view"]);
    let v = r.service().version();
    let r = std::sync::Arc::new(r);
    let (r2, uri) = (std::sync::Arc::clone(&r), format!("{A}/wait?since={}", i64::try_from(v).unwrap()));
    // Nothing else changes until Relay does something: the wait ends when the version moves.
    let poll = tokio::spawn(async move { r2.send(Method::GET, &uri, None).await });
    wait_for("the desk is heard", || r.service().desk("x").unwrap().driver.connected()).await;
    let (st, body) = poll.await.unwrap();
    assert_eq!(st, StatusCode::OK);
    assert!(body["version"].as_u64().unwrap() > v, "it answers with the newer version");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connected_desk_through_the_routes() {
    let fx = Osc::start(false).await;
    fx.set("/ch/01/config/name", Arg::from("Lead"));
    let r = rig(json!({"desks": [desk("x", "FOH", "x32", fx.port)]}));
    r.start().await;
    held(&r, &["audio_mixers.view", "audio_mixers.control", "audio_mixers.manage"]);
    let x = r.service().desk("x").unwrap();
    wait_for("it connects", || x.driver.connected()).await;
    wait_for("the channel's name", || x.mirror.strip("in1").unwrap().name.as_deref() == Some("Lead")).await;
    let url = format!("{A}/x/control");
    assert_eq!(r.send(Method::POST, &url, Some(json!({"action": "mute", "strip": "in1", "value": true}))).await, (StatusCode::OK, json!({"ok": true})), "muted");
    wait_for("sent", || fx.heard("/ch/01/mix/on", &[Arg::Int(0)])).await;
    assert_eq!(r.send(Method::POST, &url, Some(json!({"action": "level", "strip": "in1", "value": -10}))).await.1, json!({"ok": true}), "a level");
    wait_for("as the X32's number", || fx.heard("/ch/01/mix/fader", &[Arg::Float(0.5)])).await;
    assert_eq!(r.send(Method::POST, &url, Some(json!({"action": "mute", "strip": "in99", "value": true}))).await.0, StatusCode::CONFLICT, "no such strip");
    assert_eq!(r.send(Method::POST, &url, Some(json!({"action": "level", "strip": "in1", "value": "loud"}))).await.1, json!({"error": "Give a level in dB."}));
    assert_eq!(r.send(Method::POST, &url, Some(json!({"action": "colour", "strip": "in1", "value": "red"}))).await.0, StatusCode::OK, "a colour");
    wait_for("the colour goes out", || fx.value("/ch/01/config/color") == Some(Arg::Int(1))).await;
    assert_eq!(r.send(Method::POST, &url, Some(json!({"action": "colour", "strip": "in1", "value": "mauve"}))).await.1, json!({"error": "Pick one of the desk's colours."}));
    assert_eq!(r.send(Method::POST, &url, Some(json!({"action": "send", "strip": "in1", "mix": 1, "on": true, "db": -10}))).await.1, json!({"ok": true}), "a send");
    wait_for("the send is turned on", || fx.heard("/ch/01/mix/01/on", &[Arg::Int(1)])).await;
    wait_for("at its level", || fx.heard("/ch/01/mix/01/level", &[Arg::Float(0.5)])).await;
    assert_eq!(r.send(Method::POST, &url, Some(json!({"action": "send", "strip": "in1", "mix": 99, "on": true}))).await.0, StatusCode::CONFLICT, "no such mix");
    // The audit log says what was done.
    let notes = r.board.notes.lock().unwrap().clone();
    assert!(notes.iter().any(|n| n.0 == "audio_mixers.mute" && n.1 == "FOH: muted Lead"), "{notes:?}");
    assert!(notes.iter().any(|n| n.0 == "audio_mixers.level" && n.1 == "FOH: set Lead to -10 dB"), "{notes:?}");
    // And the baseline can be saved now that the desk is heard.
    let (st, body) = r.send(Method::POST, &format!("{A}/x/baseline"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(body["desks"][0]["baseline_at"].as_f64().unwrap() > 0.0);
    assert_eq!(r.service().baseline("x").unwrap()["names"]["in1"], json!("Lead"));
}

fn upload_uri(did: &str, name: &str) -> String {
    format!("{A}/{did}/patch?name={name}")
}

/// TEST-05: every route that saves says so when the settings could not be written, and changes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn every_write_route_says_when_it_could_not_save() {
    let fx = Osc::start(false).await;
    let r = rig(json!({"desks": [desk("x", "FOH", "x32", fx.port), {"id": "av", "name": "Stage", "model": "avantis"}]}));
    r.start().await;
    held(&r, &["audio_mixers.view", "audio_mixers.control", "audio_mixers.manage"]);
    let x = r.service().desk("x").unwrap();
    wait_for("it connects", || x.driver.connected()).await;
    for (method, uri, body) in [
        ("PUT", format!("{A}/settings"), json!({"desks": []})),
        ("POST", format!("{A}/x/baseline"), json!({})),
        ("DELETE", format!("{A}/av/patch"), json!({})),
    ] {
        let said = r.store.refuses(relay_core::Module::routes(&*r.module), method, &uri, &body).await;
        assert!(said.contains("The settings could not be saved."), "{method} {uri}: {said}");
    }
    // A show file is not JSON, so it is sent as it is.
    let before = r.store.all();
    r.store.refuse_next_write();
    let (code, said) = r.raw(Method::POST, &upload_uri("av", "FOH.tar.gz"), fixture("avantis-bridge-3.tar.gz"), "application/octet-stream").await;
    r.store.assert_refused(&before, code, &said);
    assert!(said.to_string().contains("The settings could not be saved."), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_show_file_uploaded_for_a_desks_patch() {
    let (b3, b4) = (fixture("avantis-bridge-3.tar.gz"), fixture("avantis-bridge-4.tar.gz"));
    let r = rig(json!({}));
    r.start().await;
    held(&r, &["audio_mixers.view", "audio_mixers.manage"]);
    let (_, saved) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"desks": [{"model": "avantis", "name": "FOH"}, {"model": "dlive", "name": "Stage"}, {"model": "qu16", "name": "Youth"}, {"model": "x32", "name": "Other"}]}))).await;
    let id = |m: &str| saved["settings"]["desks"].as_array().unwrap().iter().find(|d| d["model"] == json!(m)).unwrap()["id"].as_str().unwrap().to_owned();
    let (av, dl, qu, x32) = (id("avantis"), id("dlive"), id("qu16"), id("x32"));
    let post = |did: &str, data: Vec<u8>| {
        let uri = upload_uri(did, "FOH.tar.gz");
        let r = &r;
        async move { r.raw(Method::POST, &uri, data, "application/octet-stream").await }
    };
    // Uploading a show to a desk.
    let (st, body) = post(&av, b3.clone()).await;
    assert_eq!(st, StatusCode::OK);
    let p = body["patch"].clone();
    assert_eq!((&p["file"], &p["firmware"], p["inputs"].as_array().unwrap().len()), (&json!("FOH.tar.gz"), &json!("Bridge-3"), 64), "kept with its file name and firmware");
    assert!(p["read_at"].as_f64().unwrap() > 0.0, "and the time it was read");
    assert_eq!(r.send(Method::GET, &format!("{A}/{av}/patch"), None).await.1["patch"], p, "read back");
    assert_eq!(r.store.0.lock().unwrap()["audio_mixers"]["patches"][&av]["firmware"], json!("Bridge-3"), "it is saved with the settings");
    let list = r.service().patch_list();
    assert_eq!(list.iter().map(|x| (x["desk"].clone(), x["name"].clone(), x["model"].clone(), x["family"].clone(), x["inputs"].as_array().unwrap().len())).collect::<Vec<_>>(), [(json!(av), json!("FOH"), json!("avantis"), json!("avantis"), 64)], "the signal map gets it");
    // A bad file changes nothing.
    let (st, body) = post(&av, b"not a show".to_vec()).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("not a show file"), "refused with a sentence");
    assert_eq!(r.send(Method::GET, &format!("{A}/{av}/patch"), None).await.1["patch"], p, "the stored patch is as it was");
    assert_eq!(post(&av, show("Bridge-9", &avantis_dat(&none()))).await.0, StatusCode::BAD_REQUEST, "a newer format is refused");
    let (st, body) = post(&dl, b4.clone()).await;
    assert!(st == StatusCode::BAD_REQUEST && body["error"].as_str().unwrap().contains("Nothing was changed"), "an Avantis show on a dLive desk: {body}");
    assert_eq!(r.send(Method::GET, &format!("{A}/{dl}/patch"), None).await.1["patch"], Value::Null, "nothing stored for the dLive");
    let (st, body) = post(&qu, b4.clone()).await;
    assert!(st == StatusCode::BAD_REQUEST && body["error"].as_str().unwrap().contains("Qu shows are not supported"), "Qu is refused for now: {body}");
    assert_eq!(post(&x32, b4.clone()).await.0, StatusCode::BAD_REQUEST, "other makes too");
    assert_eq!(post("nope", b4.clone()).await.0, StatusCode::NOT_FOUND, "no such desk");
    assert_eq!(r.send(Method::GET, &format!("{A}/nope/patch"), None).await.0, StatusCode::NOT_FOUND, "no such desk to read");
    // A dLive desk, and clearing.
    let dlive = show("14", &dlive_dat(0, [(0, 4), (relay_module_audio_mixers::showfile::NONE_DLIVE, 0), (relay_module_audio_mixers::showfile::NONE_DLIVE, 0), (relay_module_audio_mixers::showfile::NONE_DLIVE, 0)]));
    let (st, body) = post(&dl, dlive).await;
    assert_eq!((st, &body["patch"]["family"]), (StatusCode::OK, &json!("dlive")), "a dLive show on a dLive desk");
    assert_eq!(r.service().patch_list().iter().map(|x| x["name"].clone()).collect::<Vec<_>>(), [json!("FOH"), json!("Stage")], "both desks reach the signal map");
    r.board.refuse.lock().unwrap().push("audio_mixers.manage");
    assert_eq!(r.send(Method::DELETE, &format!("{A}/{dl}/patch"), None).await.0, StatusCode::FORBIDDEN, "a viewer cannot clear");
    r.board.refuse.lock().unwrap().clear();
    assert_eq!(r.send(Method::DELETE, &format!("{A}/{dl}/patch"), None).await.1, json!({"patch": null}), "cleared");
    assert_eq!(r.service().patch_list().len(), 1, "only one left");
    let (_, again) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"desks": [{"id": av, "model": "avantis", "name": "FOH renamed"}]}))).await;
    assert_eq!(again["settings"]["patches"][&av]["inputs"].as_array().unwrap().len(), 64, "saving desks keeps their patch");
    let (_, none) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"desks": []}))).await;
    assert_eq!(none["settings"]["patches"], json!({}), "removing a desk drops its patch");
    // Too large a file is refused before it is read.
    let big = vec![0u8; relay_module_audio_mixers::showfile::MAX_UPLOAD + 1];
    let (_, saved) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"desks": [{"model": "avantis", "name": "FOH"}]}))).await;
    let did = saved["settings"]["desks"][0]["id"].as_str().unwrap().to_owned();
    let (st, body) = post(&did, big).await;
    assert_eq!((st, body["error"].clone()), (StatusCode::PAYLOAD_TOO_LARGE, json!("That file is too large to be a show.")));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_config_still_loads() {
    // A config.json written by the Python module (no patches key) cleans to the same desks and gains an empty patches table.
    let r = rig(json!({"desks": [{"id": "old", "name": "Old desk", "model": "x32", "host": "10.0.0.9", "port": 10023, "midi_channel": 1, "ahnet": false, "scene_names": 0}], "watchdog": {"on": false, "user_id": 0, "names": true, "scene": true, "mutes": []}, "baselines": {}, "names": {"style": "first"}}));
    let s = r.service().settings();
    assert_eq!(s["desks"][0]["id"], json!("old"));
    assert_eq!(s["patches"], json!({}));
    assert_eq!(s["desks"][0]["port"], json!(10023));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_status_lists_the_desks_and_a_desk_that_left_its_baseline_gets_a_pill() {
    use relay_core::Module;
    let fx = Osc::start(false).await;
    fx.set("/ch/01/config/name", Arg::from("Lead"));
    let r = rig(json!({"desks": [desk("x", "FOH", "x32", fx.port)], "watchdog": {"names": true}}));
    assert!(r.module.status().is_empty() && r.module.pills().is_empty(), "nothing before it starts");
    r.start().await;
    held(&r, &["audio_mixers.view", "audio_mixers.manage"]);
    let x = r.service().desk("x").unwrap();
    wait_for("the channel's name", || x.mirror.strip("in1").and_then(|s| s.name).as_deref() == Some("Lead")).await;
    assert_eq!(r.module.status()["audio_mixers"]["desks"][0]["name"], json!("FOH"));
    assert_eq!(r.send(Method::POST, &format!("{A}/x/baseline"), None).await.0, StatusCode::OK);
    assert!(r.module.pills().is_empty(), "as saved: no pill");
    fx.say("/ch/01/config/name", &[Arg::from("Vox")]).await; // changed at the desk
    wait_for("the new name", || x.mirror.strip("in1").and_then(|s| s.name).as_deref() == Some("Vox")).await;
    assert_eq!(r.module.pills(), vec![json!({"id": "audio_mixers", "text": "Desk changed (1)", "href": "#audio_mixers"})]);
}

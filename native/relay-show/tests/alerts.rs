#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Alerts and stage messages (the rules of `tests/test_alerts.py`), with a clock the test moves and fakes for the panels.

mod common;

use std::sync::Arc;

use common::*;
use relay_show::alerts::{Alerts, Refused, MAX_PAGE_STREAMS, OUTCOME_KEEP_S};
use serde_json::{json, Value};

struct Rig {
    alerts: Arc<Alerts>,
    env: Arc<FakeEnv>,
    clock: Arc<Manual>,
    history: Arc<MemHistory>,
    store: Arc<MemStore>,
}

fn rig() -> Rig {
    let env = Arc::new(FakeEnv::default());
    let clock = Manual::new();
    let store = Arc::new(MemStore::default());
    let history = Arc::new(MemHistory::default());
    let alerts = Alerts::new(std::sync::Arc::clone(&env) as _, std::sync::Arc::clone(&store) as _, std::sync::Arc::clone(&history) as _, std::sync::Arc::clone(&clock) as _);
    for (n, name) in [(1, "Booth"), (2, "Wedge L"), (3, "Wedge R")] {
        env.names.lock().unwrap().insert(pid(n), name.into());
        env.open.lock().unwrap().push(pid(n));
    }
    Rig { alerts, env, clock, history, store }
}

fn button(r: &Rig, name: &str) -> Value {
    r.alerts.settings()["buttons"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap().clone()
}

fn saved(r: &Rig) -> (Value, Value) {
    let out = r
        .alerts
        .save(&json!({"auto_stop_s": 60, "buttons": [
            {"name": " FOH  booth ", "icon": "headphones", "panels": [pid(1)], "screens": ["Booth TV", "booth tv"]},
            {"name": "Everyone on stage", "icon": "people", "panels": [pid(2), pid(3)]},
        ]}))
        .unwrap();
    let _ = out;
    (button(r, "FOH booth"), button(r, "Everyone on stage"))
}

/// SHOW-01: a save that cannot be written changes nothing, and a running alert keeps running.
#[test]
fn a_save_that_is_not_written_keeps_the_old_setup() {
    let r = rig();
    let (foh, _) = saved(&r);
    let id = foh["id"].as_str().unwrap();
    r.alerts.press(id, "Keys", None).unwrap();
    r.store.1.store(true, std::sync::atomic::Ordering::Relaxed);
    let body = json!({"auto_stop_s": 90, "buttons": []});
    assert_eq!(r.alerts.try_save(&body).unwrap_err(), relay_show::alerts::NotSaved::NotWritten);
    assert_eq!(r.alerts.settings()["auto_stop_s"], 60);
    assert_eq!(r.alerts.state()["buttons"][0]["state"], "on");
}

/// SHOW-20: a save over an older copy is refused, and a tap from a page that has not heard of the alert leaves it on.
#[test]
fn a_second_editor_and_a_second_tap_change_nothing() {
    let r = rig();
    let (foh, _) = saved(&r);
    let mut body = r.alerts.settings();
    body["rev"] = r.alerts.admin_view()["rev"].clone();
    body["auto_stop_s"] = json!(90);
    r.alerts.try_save(&body).unwrap();
    body["auto_stop_s"] = json!(120);
    assert_eq!(r.alerts.try_save(&body).unwrap_err(), relay_show::alerts::NotSaved::Stale);
    assert_eq!(r.alerts.settings()["auto_stop_s"], 90);

    let id = foh["id"].as_str().unwrap();
    r.alerts.press_seen(id, "Keys", None, Some("idle")).unwrap();
    r.clock.advance(5.0);
    let state = r.alerts.press_seen(id, "Bass", None, Some("idle")).unwrap();
    assert_eq!(state["buttons"][0]["state"], "on");
    let state = r.alerts.press_seen(id, "Bass", None, Some("on")).unwrap();
    assert_eq!(state["buttons"][0]["state"], "cancelled");
}

#[test]
fn defaults_and_refusals() {
    let r = rig();
    assert_eq!(
        r.alerts.settings(),
        json!({"auto_stop_s": 120, "buttons": [], "require_signin": false,
            "messages": {"presets": [], "free": {"panels": [], "screens": [], "level": "info"}, "message_s": 10, "banner_s": 300},
            "replies": []})
    );
    let bad: Vec<(Value, &str)> = vec![
        (json!({"auto_stop_s": 10, "buttons": []}), "auto-stop"),
        (json!({"auto_stop_s": 120, "buttons": [{"name": "", "panels": [pid(1)]}]}), "needs a name"),
        (json!({"auto_stop_s": 120, "buttons": [{"name": "A", "panels": [], "screens": []}]}), "flashes nothing"),
        (json!({"auto_stop_s": 120, "buttons": [{"name": "A", "panels": [pid(1)]}, {"name": "a", "panels": [pid(2)]}]}), "two buttons"),
        (json!({"auto_stop_s": 120, "buttons": [{"name": "A", "panels": ["nope"]}]}), "panel ids"),
        (json!({"auto_stop_s": 60, "buttons": [{"name": "A", "panels": [pid(1)], "icon": "trumpet"}]}), "icon"),
    ];
    for (body, words) in bad {
        let e = r.alerts.save(&body).unwrap_err();
        assert!(e.contains(words), "{words}: {e}");
    }
    let (foh, _) = saved(&r);
    assert_eq!(foh["name"], "FOH booth");
    assert_eq!(foh["screens"], json!(["Booth TV"]));
    assert_eq!(foh["icon"], "headphones");
    assert_eq!(foh["id"].as_str().unwrap().len(), 8);
    assert_eq!(r.store.read()["auto_stop_s"], 60);
}

use relay_show::alerts::Store;

#[test]
fn sending_and_acknowledging() {
    let r = rig();
    let (foh, stage) = saved(&r);
    let mut sender = r.alerts.subscribe_sender().unwrap();
    let first = drain(&mut sender);
    assert_eq!(first[0]["buttons"].as_array().unwrap().iter().map(|b| b["state"].clone()).collect::<Vec<_>>(), vec![json!("idle"), json!("idle")]);
    let mut screen = r.alerts.subscribe_screen("booth TV").unwrap();
    drain(&mut screen);
    assert_eq!(r.alerts.screen_names(), vec!["booth TV"]);

    let state = r.alerts.press(foh["id"].as_str().unwrap(), "Drums\n\x07", None).unwrap();
    assert_eq!(row(&state, "FOH booth")["state"], "on");
    assert_eq!(row(&state, "FOH booth")["from"], "Drums");
    assert_eq!(row(&state, "FOH booth")["icon"], "headphones");
    assert_eq!(row(&state, "FOH booth")["ends_in_s"], 60);
    let msg = r.env.take(&pid(1));
    assert_eq!(msg.len(), 1);
    assert_eq!((msg[0]["type"].clone(), msg[0]["from"].clone(), msg[0]["to"].clone(), msg[0]["ends_in_s"].clone(), msg[0]["hz"].clone()),
        (json!("alert"), json!("Drums"), json!("FOH booth"), json!(60), json!(1)));
    let alert_id = msg[0]["id"].as_str().unwrap().to_owned();
    assert_eq!(drain(&mut screen).iter().map(|m| m["id"].clone()).collect::<Vec<_>>(), vec![json!(alert_id)]);
    assert!(r.env.take(&pid(2)).is_empty(), "a panel not on the button hears nothing");
    assert_eq!(row(drain(&mut sender).last().unwrap(), "FOH booth")["state"], "on");
    assert_eq!(r.alerts.press("ffffffff", "", None).unwrap_err().status, 404);

    // a panel that connects mid-alert
    assert!(r.alerts.active_for_panel(&pid(1)).iter().any(|m| m["type"] == "alert" && m["id"] == json!(alert_id)));

    // acknowledging
    assert_eq!(r.alerts.ack(&json!(alert_id), Some(&pid(2)), None, None).unwrap_err().status, 403);
    assert_eq!(r.alerts.ack(&json!(alert_id), None, Some("Lobby"), None).unwrap_err().status, 403);
    let ok = r.alerts.ack(&json!(alert_id), None, Some("BOOTH tv"), None).unwrap();
    assert_eq!(ok, json!({"ok": true, "state": "seen", "seen_on": "Booth TV", "reply": ""}));
    assert_eq!(r.env.take(&pid(1)), vec![json!({"type": "alert_end", "id": alert_id, "why": "seen"})]);
    assert_eq!(drain(&mut screen)[0]["why"], "seen");
    let st = row(drain(&mut sender).last().unwrap(), "FOH booth").clone();
    assert_eq!((st["state"].clone(), st["seen_on"].clone()), (json!("seen"), json!("Booth TV")));
    assert_eq!(r.alerts.ack(&json!(alert_id), Some(&pid(1)), None, None).unwrap()["seen_on"], "Booth TV", "a second tap changes nothing");
    assert_eq!(r.alerts.ack(&json!("x"), None, None, None).unwrap_err().status, 400);

    // a panel sends; the first tap of a group stops all
    let state = r.alerts.press(stage["id"].as_str().unwrap(), "Booth", None).unwrap();
    assert_eq!(row(&state, "Everyone on stage")["from"], "Booth");
    let w = r.env.take(&pid(2));
    let stage_id = w[0]["id"].as_str().unwrap().to_owned();
    r.alerts.ack(&json!(stage_id), Some(&pid(2)), None, None).unwrap();
    assert_eq!(row(&r.alerts.state(), "Everyone on stage")["seen_on"], "Wedge L");
    assert_eq!(r.env.take(&pid(2)).last().unwrap()["why"], "seen");

    // history: the seen alert was recorded with where and how long
    let rows = r.history.0.lock().unwrap();
    let seen = rows.iter().find(|h| h.name == "FOH booth").unwrap();
    assert_eq!((seen.outcome.as_str(), seen.seen_on.as_str(), seen.sender.as_str()), ("seen", "Booth TV", "Drums"));
    assert_eq!(seen.seen_after_s, Some(0));
}

#[test]
fn cancel_double_tap_and_auto_stop() {
    let r = rig();
    let (foh, _) = saved(&r);
    let id = foh["id"].as_str().unwrap();
    r.clock.advance(5.0);
    r.alerts.press(id, "Keys", None).unwrap();
    r.clock.advance(0.3);
    assert_eq!(row(&r.alerts.press(id, "Keys", None).unwrap(), "FOH booth")["state"], "on", "a double tap is one press");
    r.clock.advance(2.0);
    assert_eq!(row(&r.alerts.press(id, "Keys", None).unwrap(), "FOH booth")["state"], "cancelled");
    assert_eq!(r.env.take(&pid(1)).last().unwrap()["why"], "cancelled");
    r.alerts.press(id, "Keys", None).unwrap();
    assert_eq!(row(&r.alerts.cancel(id).unwrap(), "FOH booth")["state"], "cancelled");

    r.env.take(&pid(1));
    let mut sender = r.alerts.subscribe_sender().unwrap();
    drain(&mut sender);
    r.alerts.press(id, "Bass", None).unwrap();
    r.clock.advance(59.0);
    r.alerts.tick();
    assert_eq!(row(&r.alerts.state(), "FOH booth")["state"], "on", "still on at 59 s");
    r.clock.advance(1.0);
    r.alerts.tick();
    assert_eq!(row(drain(&mut sender).last().unwrap(), "FOH booth")["state"], "missed");
    assert_eq!(r.env.take(&pid(1)).last().unwrap()["why"], "missed");
    r.clock.advance(OUTCOME_KEEP_S);
    r.alerts.tick();
    assert_eq!(row(&r.alerts.state(), "FOH booth")["state"], "idle", "the outcome is forgotten after a while");

    // removing a button stops its alert
    r.alerts.press(id, "Bass", None).unwrap();
    r.env.take(&pid(1));
    r.alerts.save(&json!({"auto_stop_s": 60, "buttons": [{"name": "Other", "panels": [pid(3)]}]})).unwrap();
    assert_eq!(r.env.take(&pid(1)).last().unwrap()["why"], "cancelled");
}

#[test]
fn levels_replies_and_places() {
    let r = rig();
    r.alerts
        .save(&json!({"auto_stop_s": 60, "replies": ["On my way", "Can't right now"], "buttons": [
            {"name": "Calm", "panels": [pid(1)], "level": "info"},
            {"name": "Room", "screens": ["place:relay:3", "Lobby TV"]}]}))
        .unwrap();
    r.env.places.lock().unwrap().insert(3, vec![("Foyer TV".into(), String::new()), ("Hall panel".into(), pid(3))]);
    let calm = button(&r, "Calm");
    let room = button(&r, "Room");
    r.alerts.press(calm["id"].as_str().unwrap(), "x", None).unwrap();
    let m = r.env.take(&pid(1));
    assert_eq!((m[0]["level"].clone(), m[0]["hz"].clone()), (json!("info"), json!(0)), "info is steady");
    assert_eq!(m[0]["replies"], json!(["On my way", "Can't right now"]));
    assert_eq!(r.alerts.press("zz", "", None).unwrap_err().key, "no_button");
    assert_eq!(r.alerts.press(calm["id"].as_str().unwrap(), "", Some(&json!("loud"))).unwrap_err().key, "bad_level");
    assert_eq!(r.alerts.targets_of(&room), (vec![pid(3)], vec!["Foyer TV".to_owned(), "Lobby TV".to_owned()]), "a place stands for its screens");
    r.alerts.press(room["id"].as_str().unwrap(), "Pastor", Some(&json!("attention"))).unwrap();
    let m = r.env.take(&pid(3));
    assert_eq!((m[0]["level"].clone(), m[0]["hz"].clone()), (json!("attention"), json!(1)));
    let id = m[0]["id"].clone();
    assert_eq!(r.alerts.ack(&id, Some(&pid(3)), None, Some(&json!("Nope"))).unwrap_err().key, "bad_reply");
    let ok = r.alerts.ack(&id, Some(&pid(3)), None, Some(&json!("on my WAY"))).unwrap();
    assert_eq!((ok["state"].clone(), ok["reply"].clone(), ok["seen_on"].clone()), (json!("seen"), json!("On my way"), json!("Wedge R")));
}

#[test]
fn raise_named_never_cancels() {
    let r = rig();
    r.alerts.save(&json!({"auto_stop_s": 60, "buttons": [{"name": "Stage", "panels": [pid(1)], "stage": true}]})).unwrap();
    let stages = Arc::new(std::sync::Mutex::new(Vec::<(String, Option<String>)>::new()));
    let s2 = std::sync::Arc::clone(&stages);
    r.alerts.set_on_stage(Some(Box::new(move |id, text| s2.lock().unwrap().push((id.to_owned(), text.map(str::to_owned))))));
    assert_eq!(r.alerts.raise_named("  stage ", "NDI").unwrap(), "Alert Stage raised.");
    r.clock.advance(5.0);
    assert_eq!(r.alerts.raise_named("STAGE", "NDI").unwrap(), "The Stage alert is already on.");
    assert_eq!(r.alerts.raise_named("Nobody", "NDI").unwrap_err().key, "no_button_named");
    let id = button(&r, "Stage")["id"].as_str().unwrap().to_owned();
    assert!(r.alerts.is_on(&id));
    {
        let s = stages.lock().unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].1.as_deref(), Some("Stage (from NDI)"));
    }
    r.alerts.cancel(&id).unwrap();
    assert_eq!(stages.lock().unwrap().last().unwrap().1, None, "any end clears the stage display");
}

#[test]
fn events_out_and_a_listener_that_is_removed() {
    let r = rig();
    r.alerts.save(&json!({"auto_stop_s": 60, "buttons": [{"name": "A", "panels": [pid(1)]}]})).unwrap();
    let got = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let g = std::sync::Arc::clone(&got);
    r.alerts.add_listener("t", Box::new(move |e| g.lock().unwrap().push(e.clone())));
    let id = button(&r, "A")["id"].as_str().unwrap().to_owned();
    r.alerts.press(&id, "Pat", None).unwrap();
    let a = r.env.take(&pid(1))[0]["id"].clone();
    r.alerts.ack(&a, Some(&pid(1)), None, None).unwrap();
    let events: Vec<Value> = got.lock().unwrap().iter().map(|e| e["event"].clone()).collect();
    assert_eq!(events, vec![json!("alert.sent"), json!("alert.acknowledged")]);
    r.alerts.remove_listener("t");
    r.clock.advance(2.0);
    r.alerts.press(&id, "Pat", None).unwrap();
    assert_eq!(got.lock().unwrap().len(), 2);
}

#[test]
fn stage_messages() {
    let r = rig();
    r.alerts
        .save(&json!({"auto_stop_s": 60, "buttons": [{"name": "A", "panels": [pid(1)]}], "messages": {
            "presets": [{"id": "0a0a0a0a", "text": "Wrap up", "panels": [pid(1)], "level": "attention"},
                        {"text": "Welcome", "banner": true, "screens": ["Lobby"]}],
            "free": {"panels": [pid(2)]}, "message_s": 10, "banner_s": 60}}))
        .unwrap();
    let ms = r.alerts.message_state();
    assert_eq!(ms["free"], true);
    assert_eq!(ms["presets"].as_array().unwrap().len(), 2);
    let mut feed = r.alerts.subscribe_messages().unwrap();
    assert_eq!(drain(&mut feed)[0]["type"], "messages");
    let shown = r.alerts.send_message("Pat", Some(&json!("0a0a0a0a")), None, None, None).unwrap();
    assert_eq!(shown["live"][0]["text"], "Wrap up");
    let w = r.env.take(&pid(1));
    assert_eq!((w[0]["type"].clone(), w[0]["level"].clone(), w[0]["hz"].clone(), w[0]["ends_in_s"].clone()), (json!("message"), json!("attention"), json!(1), json!(10)));
    assert_eq!(drain(&mut feed).last().unwrap()["live"][0]["from"], "Pat");
    // the same preset again replaces what is showing
    r.alerts.send_message("Pat", Some(&json!("0a0a0a0a")), None, None, None).unwrap();
    assert_eq!(r.alerts.message_state()["live"].as_array().unwrap().len(), 1);
    assert!(r.env.take(&pid(1)).iter().any(|m| m["type"] == "message_end"));
    // typed words go where the operator chose, and a bad request is refused with a fixed sentence
    assert_eq!(r.alerts.send_message("x", None, Some(&json!("  ")), None, None).unwrap_err().key, "no_words");
    assert_eq!(r.alerts.send_message("x", Some(&json!("nope")), None, None, None).unwrap_err().key, "no_preset");
    assert_eq!(r.alerts.send_message("x", None, Some(&json!("hi")), None, Some(&json!("loud"))).unwrap_err().key, "bad_level");
    r.alerts.send_message("x", None, Some(&json!("Hello\nthere")), Some(&json!(true)), None).unwrap();
    let w = r.env.take(&pid(2));
    assert_eq!((w[0]["text"].clone(), w[0]["banner"].clone(), w[0]["ends_in_s"].clone()), (json!("Hello there"), json!(true), json!(60)));
    // it ends on its own time
    r.clock.advance(11.0);
    r.alerts.tick();
    let live: Vec<Value> = r.alerts.message_state()["live"].as_array().unwrap().clone();
    assert_eq!(live.len(), 1, "the banner (60 s) is still up, the 10 s message is gone");
    r.alerts.clear_messages(None);
    assert_eq!(r.alerts.message_state()["live"], json!([]));
    // history rows for what was shown
    assert_eq!(r.history.0.lock().unwrap().iter().filter(|h| h.kind == "message").count(), 3);
}

#[test]
fn test_message_and_streams_are_bounded() {
    let r = rig();
    r.alerts.save(&json!({"auto_stop_s": 60, "buttons": [{"name": "A", "panels": [pid(1)]}]})).unwrap();
    assert_eq!(r.alerts.test(Some(&json!(pid(1))), None).unwrap(), 1);
    assert_eq!(r.env.take(&pid(1))[0]["text"], "Test from Relay");
    assert_eq!(r.alerts.test(None, Some(&json!("Nowhere TV"))).unwrap(), 0);
    assert_eq!(r.alerts.test(None, None).unwrap_err().key, "no_test_target");
    // no more than 32 screen names, and each name takes at most 16 readers
    let mut keep = Vec::new();
    for n in 0..32 {
        keep.push(r.alerts.subscribe_screen(&format!("tv {n}")).unwrap());
    }
    assert_eq!(r.alerts.subscribe_screen("one too many").unwrap_err().status, 429);
    let same: Vec<_> = (0..15).map(|_| r.alerts.subscribe_screen("tv 0").unwrap()).collect();
    assert_eq!(r.alerts.subscribe_screen("tv 0").unwrap_err().key, "too_many_same_screen", "the newest is refused, none is dropped");
    let mut oldest = keep.remove(0);
    drain(&mut oldest);
    assert!(matches!(oldest.try_recv(), Err(tokio::sync::mpsc::error::TryRecvError::Empty)), "the first is still listening");
    // one that stops reading is closed once its queue is full, so it reconnects and is told what is on
    for _ in 0..80 {
        r.alerts.test(None, Some(&json!("tv 0"))).unwrap();
    }
    while oldest.try_recv().is_ok() {}
    assert!(matches!(oldest.try_recv(), Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)));
    drop(same);
    // a reader that stops reading is cut: its frames end instead of piling up
    let mut slow = r.alerts.subscribe_sender().unwrap();
    for n in 0..40 {
        r.clock.advance(1.0);
        let id = button(&r, "A")["id"].as_str().unwrap().to_owned();
        r.alerts.press(&id, &format!("s{n}"), None).unwrap();
    }
    let mut got = 0;
    while slow.try_recv().is_ok() {
        got += 1;
    }
    assert!(got <= 17, "a stalled reader holds at most its queue: {got}");
}

/// #1215: past the limit the new page is refused and the open ones stay open; one that leaves makes room at once.
#[test]
fn one_page_too_many_is_refused_and_closes_no_other() {
    type Open = fn(&Alerts) -> Result<tokio::sync::mpsc::Receiver<bytes::Bytes>, Refused>;
    let streams: [Open; 2] = [Alerts::subscribe_sender, Alerts::subscribe_messages];
    for open in streams {
        let r = rig();
        r.alerts.save(&json!({"auto_stop_s": 60, "buttons": [{"name": "A", "panels": [pid(1)]}], "messages": {"free": {"panels": [pid(1)]}}})).unwrap();
        let mut pages: Vec<_> = (0..MAX_PAGE_STREAMS).map(|_| open(&r.alerts).unwrap()).collect();
        for _ in 0..3 {
            let refused = open(&r.alerts).unwrap_err();
            assert_eq!((refused.status, refused.key), (429, "too_many_pages"));
        }
        for page in &mut pages {
            assert_eq!(drain(page).len(), 1, "opened with the state");
        }
        r.alerts.press(button(&r, "A")["id"].as_str().unwrap(), "Pat", None).unwrap();
        r.alerts.send_message("Pat", None, Some(&json!("Hello")), None, None).unwrap();
        assert!(pages.iter_mut().all(|p| !drain(p).is_empty()), "every page that was open still hears what happens");
        // Nothing is sent in between: the page that left is noticed when the next one asks.
        drop(pages.swap_remove(0));
        pages.push(open(&r.alerts).unwrap());
        assert!(open(&r.alerts).is_err());
    }
}

#[test]
fn targets_changed_while_flashing_are_told() {
    let r = rig();
    r.alerts.save(&json!({"auto_stop_s": 60, "buttons": [{"name": "A", "panels": [pid(1)], "screens": ["Old TV"]}]})).unwrap();
    let mut old = r.alerts.subscribe_screen("Old TV").unwrap();
    let mut new = r.alerts.subscribe_screen("New TV").unwrap();
    let id = button(&r, "A")["id"].as_str().unwrap().to_owned();
    r.alerts.press(&id, "Pat", None).unwrap();
    drain(&mut old);
    drain(&mut new);
    r.env.take(&pid(1));
    r.alerts.save(&json!({"auto_stop_s": 60, "buttons": [{"id": id, "name": "A", "panels": [pid(2)], "screens": ["New TV"]}]})).unwrap();
    assert_eq!(drain(&mut old)[0]["type"], "alert_end");
    assert_eq!(drain(&mut new)[0]["type"], "alert");
    assert_eq!(r.env.take(&pid(1))[0]["type"], "alert_end");
    assert_eq!(r.env.take(&pid(2))[0]["type"], "alert");
    // a screen that comes back is told what is on, first as a list
    let mut again = r.alerts.subscribe_screen("new tv").unwrap();
    let got = drain(&mut again);
    assert_eq!((got[0]["type"].clone(), got[0]["alerts"].clone()), (json!("screen_sync"), json!([got[1]["id"].clone()])));
}

#[test]
fn an_expiry_found_by_a_read_is_told_to_every_reader() {
    let r = rig();
    r.alerts.save(&json!({"auto_stop_s": 60, "buttons": [{"name": "A", "panels": [pid(1)]}]})).unwrap();
    let mut sender = r.alerts.subscribe_sender().unwrap();
    r.alerts.press(button(&r, "A")["id"].as_str().unwrap(),"Pat", None).unwrap();
    drain(&mut sender);
    r.clock.advance(60.0);
    r.alerts.state();
    assert_eq!(row(drain(&mut sender).last().unwrap(), "A")["state"], "missed");
}

#[test]
fn a_place_takes_messages_and_tests_and_is_forgotten_when_deleted() {
    let r = rig();
    r.env.places.lock().unwrap().insert(3, vec![("Foyer TV".into(), String::new())]);
    r.alerts
        .save(&json!({"auto_stop_s": 60, "buttons": [{"name": "A", "panels": [pid(1)], "screens": ["place:relay:3"]}],
            "messages": {"presets": [{"text": "Doors", "screens": ["place:relay:3"]}]}}))
        .unwrap();
    let mut tv = r.alerts.subscribe_screen("Foyer TV").unwrap();
    drain(&mut tv);
    let preset = r.alerts.settings()["messages"]["presets"][0]["id"].clone();
    let shown = r.alerts.send_message("Pat", Some(&preset), None, None, None).unwrap();
    assert_eq!(shown["reached"], 1);
    assert_eq!(drain(&mut tv)[0]["type"], "message");
    assert_eq!(r.alerts.test(None, Some(&json!("place:relay:3"))).unwrap(), 1);
    r.alerts.forget_place("place:relay:3");
    assert_eq!(button(&r, "A")["screens"], json!([]));
    assert_eq!(r.alerts.settings()["messages"]["presets"][0]["screens"], json!([]), "it stays, to be given somewhere");
}

#[test]
fn text_cleaners_follow_python() {
    use relay_show::text::*;
    assert_eq!(one_line("  Drums\n\x07 \u{200b}kit  ", 32), "Drums kit");
    assert_eq!(one_line(&"é".repeat(40), 32).chars().count(), 32);
    assert_eq!(py_int(&json!(" 42 ")), Some(42));
    assert_eq!(py_int(&json!(7.9)), Some(7));
    assert_eq!(py_int(&json!("x")), None);
    assert!(same_name("  Foo  Bar", "foo bar"));
    assert!(!same_name("", ""));
    assert_eq!(relay_show::stamp_of(1_700_000_000.0), "2023-11-14T22:13:20Z");
}

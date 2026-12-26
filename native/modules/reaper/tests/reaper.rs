//! The REAPER module against a fake REAPER OSC surface on localhost (`tests/test_reaper.py` ported): OSC encoding, following REAPER's state, track slots,
//! record and stop, named markers, auto-record with the stream, Start and schedule windows, the checks and alarms, the recording hook, the slide tag, song and
//! stage-message markers, board widgets and the admin routes. The fake is a real UDP socket. No real REAPER.

mod fake;

use axum::http::{Method, StatusCode};
use fake::{quick, rig, rig_with, until};
use relay_core::caps::{GearFeed, RecordingCap, TagAction, GEAR_REAPER, MESSAGE_SENT, PRESENTATION_UP, RECORDING, TAG_ACTION};
use relay_core::caps::AlertButtons as _;
use relay_core::{HealthState, SettingsStore};
use relay_module_reaper::client::{wall, Track, A_MARKER, A_REFRESH};
use relay_module_reaper::osc::{self, Arg};
use relay_module_reaper::settings::clean_settings;
use serde_json::json;
use std::sync::atomic::Ordering;

const A: &str = "/api/admin/reaper";

fn f(v: f32) -> Vec<Arg> {
    vec![Arg::Float(v)]
}

#[test]
fn osc_messages_round_trip_and_rubbish_is_dropped() {
    let m = osc::message("/x", &[Arg::from("hi"), Arg::Int(3), Arg::Float(1.5)]);
    assert_eq!(osc::parse(&m), [("/x".to_owned(), vec![Arg::from("hi"), Arg::Int(3), Arg::Float(1.5)])], "a message round trips");
    assert_eq!(osc::parse(&osc::message("/record", &[])), [("/record".to_owned(), vec![])], "no arguments");
    let mut b = b"#bundle\0".to_vec();
    b.extend_from_slice(&[0; 8]);
    for part in [osc::message("/a", &[Arg::Float(1.0)]), osc::message("/b", &[Arg::from("x")])] {
        b.extend_from_slice(&i32::try_from(part.len()).unwrap().to_be_bytes());
        b.extend_from_slice(&part);
    }
    assert_eq!(osc::parse(&b).iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["/a", "/b"], "a bundle is opened");
    assert!(osc::parse(b"\xff\x00garbage").is_empty(), "rubbish is dropped");
    let cut = osc::message("/x", &[Arg::Float(1.0)]);
    assert!(osc::parse(&cut[..cut.len() - 2]).is_empty(), "a cut message is dropped");
    let mut deep = osc::message("/deep", &[]);
    for _ in 0..6 {
        let mut next = b"#bundle\0".to_vec();
        next.extend_from_slice(&[0; 8]);
        next.extend_from_slice(&i32::try_from(deep.len()).unwrap().to_be_bytes());
        next.extend_from_slice(&deep);
        deep = next;
    }
    assert!(osc::parse(&deep).is_empty(), "bundles nested too deep are dropped");
}

#[test]
fn settings_are_cleaned_as_python_cleaned_them() {
    let s = clean_settings(&json!({"machines": [{"host": "127.0.0.1"}, {"host": "bad host!", "listen_port": 9001}, {"silent_s": 2, "expect": ["Pastor", "pastor", "Band"]}, {}, {}]}));
    let m = s["machines"].as_array().unwrap();
    assert_eq!(m.len(), 4, "four at most");
    assert_eq!((m[0]["port"].clone(), m[0]["listen_port"].clone(), m[0]["stop_delay"].clone(), m[0]["song_markers"].clone(), m[0]["check_armed"].clone()), (json!(8000), json!(9001), json!(60), json!(true), json!(true)), "defaults");
    assert_eq!(m[1]["host"], json!(""), "a bad address is dropped");
    let mut ports: Vec<i64> = m.iter().map(|x| x["listen_port"].as_i64().unwrap()).collect();
    ports.dedup();
    assert_eq!(ports.len(), 4, "each gets its own listen port: {ports:?}");
    assert_eq!(m[2]["silent_s"], json!(5), "silence is at least 5 s");
    assert_eq!(m[2]["expect"], json!(["Pastor", "Band"]), "expected tracks without repeats");
    assert_eq!((m[0]["follow_stream"].clone(), m[0]["follow_schedule"].clone(), m[0]["follow_start"].clone()), (json!(false), json!(false), json!(false)), "auto-record is off until chosen");
    assert_eq!(m[0]["name"], json!("REAPER"));
    let odd = clean_settings(&json!({"machines": ["no", {"id": "A B", "port": "8000", "tracks": 99, "stop_delay": true, "alert_error": "bad id!", "name": "  Record\n   PC "}]}));
    let o = &odd["machines"][0];
    assert_eq!((o["port"].clone(), o["tracks"].clone(), o["stop_delay"].clone(), o["alert_error"].clone(), o["name"].clone()), (json!(8000), json!(16), json!(60), json!(""), json!("Record PC")), "types and ranges, and a name is made one line");
    assert_eq!(odd["machines"].as_array().unwrap().len(), 1, "a non-object is skipped");
    assert_eq!(clean_settings(&json!(null)), json!({"machines": []}));
}

#[test]
fn an_empty_slot_is_not_a_track() {
    let t = |name: &str, armed: bool, db: f64, width: &str| Track { n: 4, name: name.to_owned(), armed, volume_db: db, width: width.to_owned(), ..Track::default() };
    assert!(!t("Track 4", false, -150.0, "0W").real(), "an empty slot is not a track");
    assert!(t("Pastor", false, -150.0, "0W").real(), "a named track is");
    assert!(t("Track 4", true, -150.0, "0W").real(), "an armed slot is");
    assert!(t("Track 4", false, 0.0, "100W").real(), "an unnamed track at unity is");
}

#[tokio::test]
async fn follows_reaper_and_records_marks_and_arms() {
    let r = rig().await;
    r.configure(json!({}));
    r.start().await;
    let m = r.machine();
    assert!(until(6.0, || m.link.state().record_heard).await, "REAPER answers the refresh: {}", m.error());
    assert!(r.fake.got("/device/track/count", &[Arg::Int(16)]), "the bank is raised");
    let gear = r.host.using::<GearFeed>(GEAR_REAPER).expect("offered while on");
    assert_eq!((gear.0)().unwrap()["devices"][0]["name"], json!("Record PC"));
    assert!(until(4.0, || m.tracks().len() == 3).await);
    assert_eq!(m.tracks().iter().map(|t| t["name"].clone()).collect::<Vec<_>>(), [json!("Pastor"), json!("Band"), json!("Room")], "only real tracks are listed");
    assert_eq!(m.tracks().iter().map(|t| t["armed"].clone()).collect::<Vec<_>>(), [json!(true), json!(false), json!(false)]);
    assert_eq!(m.health().0, "idle", "idle while connected");

    let s = r.service();
    assert_eq!(s.record(""), ["Record PC"]);
    assert!(until(4.0, || m.link.state().recording).await, "REAPER says it is recording");
    assert!(m.link.state().record_since.is_some(), "the take's start is known");
    assert_eq!((s.record(""), r.fake.sent("/record")), (vec!["Record PC".to_owned()], 1), "a second record is not sent");
    assert_eq!(s.marker("Sermon", "").await, ["Record PC"]);
    assert!(until(4.0, || r.fake.last_marker().as_deref() == Some("Sermon")).await, "REAPER named it: {:?}", r.fake.lock().markers);
    assert!(until(4.0, || m.link.state().marker_name == "Sermon").await, "the page sees the marker");
    assert!(r.fake.got("/action", &[Arg::Int(A_MARKER)]));
    assert_eq!(s.action(40001, ""), ["Record PC"]);
    assert!(until(4.0, || r.fake.got("/action", &[Arg::Int(40001)])).await, "the action reached REAPER");
    assert_eq!(m.health().0, "ok");
    assert!(m.health().1.starts_with("Recording, "), "{:?}", m.health());
    assert_eq!(relay_core::Module::health(&*r.module).state, HealthState::Ok);
    s.tick(wall()).await;
    assert!(r.board.recording.lock().unwrap().is_some(), "the status view is told it is recording");
    assert_eq!(s.stop_recording(""), ["Record PC"]);
    assert!(until(4.0, || !m.link.state().recording).await, "stopped");
    s.tick(wall()).await;
    assert!(r.board.recording.lock().unwrap().is_none(), "and that it stopped");

    assert!(m.link.arm(2, true));
    assert!(until(4.0, || m.link.state().tracks[&2].armed).await, "Band armed");
    assert!(m.link.arm(2, false));
    assert!(until(4.0, || !m.link.state().tracks[&2].armed).await, "Band disarmed");
    r.stop().await;
}

#[tokio::test]
async fn the_checks_name_what_is_wrong() {
    let r = rig().await;
    r.configure(json!({}));
    r.start().await;
    let m = r.machine();
    assert!(until(6.0, || m.reached() && m.tracks().len() == 3).await);
    let texts = |now: f64| m.problems(now).into_iter().map(|p| p.1).collect::<Vec<_>>();

    r.fake.lock().tracks.get_mut(&1).unwrap().1 = 0.0;
    m.link.refresh();
    assert!(until(4.0, || !m.link.state().tracks[&1].armed).await);
    let probs = texts(wall());
    assert!(probs.contains(&"No track is armed to record.".to_owned()), "no track armed is a warning: {probs:?}");
    assert!(probs.contains(&"Pastor is not armed.".to_owned()), "an expected track not armed is a warning: {probs:?}");
    m.with_cfg(|c| c.expect = vec!["Organ".to_owned()]);
    assert!(texts(wall()).contains(&"There is no track called Organ.".to_owned()), "a missing track is named");
    m.with_cfg(|c| c.expect = vec!["pastor".to_owned()]);
    r.fake.lock().tracks.get_mut(&1).unwrap().1 = 1.0;
    m.link.refresh();
    assert!(until(4.0, || m.link.state().tracks[&1].armed).await);
    assert!(texts(wall()).is_empty(), "a name is matched in any case: {:?}", texts(wall()));

    {
        let mut st = m.link.state();
        st.recording = true;
        st.record_since = Some(wall() - 60.0);
        st.tracks.get_mut(&1).unwrap().loud_at = wall() - 30.0;
    }
    assert!(texts(wall()).iter().any(|t| t.starts_with("Pastor has been silent for ")), "a silent armed track while recording is a warning: {:?}", texts(wall()));
    m.link.state().tracks.get_mut(&1).unwrap().loud_at = wall();
    assert!(texts(wall()).is_empty(), "a loud one is not");
    {
        let mut st = m.link.state();
        st.recording = false;
        st.record_since = None;
    }
    m.with_cfg(|c| c.silent_s = 0.0);
    m.link.state().heard_at = wall() - 100.0;
    assert_eq!(m.health().0, "error", "REAPER silent after it answered is an error: {:?}", m.health());
    assert!(m.health().1.contains("stopped answering"));
    r.stop().await;
}

#[tokio::test]
async fn a_computer_that_never_answers_is_waiting_not_failing() {
    let r = rig().await;
    r.fake.lock().silent = true;
    r.configure(json!({}));
    r.start().await;
    let m = r.machine();
    assert!(until(4.0, || r.fake.sent("/action") > 0).await, "it asked");
    assert_eq!(m.health().0, "idle", "{:?}", m.health());
    assert!(m.health().1.starts_with("Waiting for REAPER"));
    assert_eq!(relay_core::Module::health(&*r.module).state, HealthState::Idle);
    r.stop().await;

    let r = rig().await;
    r.store.replace("reaper", &json!({"machines": [{"id": "rec1", "name": "No Address"}]})).unwrap();
    r.start().await;
    assert_eq!((r.machine().health().0, r.machine().health().1.as_str()), ("error", "Set REAPER's address."));
    assert_eq!(relay_core::Module::health(&*r.module).state, HealthState::Error);
    r.stop().await;
}

#[tokio::test]
async fn heartbeat_asks_for_the_whole_state_only_when_reaper_is_quiet() {
    let mut t = quick();
    t.heartbeat = std::time::Duration::from_millis(30);
    t.quiet = 0.1;
    let r = rig_with(t).await;
    r.configure(json!({}));
    r.start().await;
    assert!(until(6.0, || r.fake.refreshes() >= 3).await, "it kept asking while REAPER was quiet: {}", r.fake.refreshes());
    assert!(r.fake.got("/action", &[Arg::Int(A_REFRESH)]));
    r.stop().await;
}

#[tokio::test]
async fn heartbeat_leaves_a_busy_reaper_alone() {
    let mut t = quick();
    t.heartbeat = std::time::Duration::from_millis(20);
    t.quiet = 30.0;
    let r = rig_with(t).await;
    r.configure(json!({}));
    r.start().await;
    assert!(until(6.0, || r.machine().reached()).await);
    assert_eq!(r.fake.refreshes(), 1, "the one when it opened");
    assert!(!until(0.3, || r.fake.refreshes() > 1).await, "REAPER spoke a moment ago, so a refresh would only delay its live answers");
    r.stop().await;
}

#[tokio::test]
async fn auto_record_follows_the_stream_start_and_schedule_windows() {
    let r = rig().await;
    r.configure(json!({"follow_stream": true}));
    r.start().await;
    let m = r.machine();
    let s = r.service();
    assert!(until(6.0, || m.link.state().record_heard).await);

    s.tick(wall()).await;
    assert!(!until(0.2, || r.fake.lock().recording).await, "nothing while off air");
    r.board.on_air.store(true, Ordering::SeqCst);
    s.tick(wall()).await;
    assert!(until(4.0, || m.link.state().recording).await, "on air starts it");
    assert!(m.run().ours && m.run().wanted, "started by Relay");
    assert!(r.audit_actions().contains(&"reaper.record".to_owned()));
    assert!(r.board.audit.lock().unwrap().iter().any(|a| a.1 == "REAPER (Record PC): started recording because the stream is on air" && a.2 == "rec1"));
    r.board.on_air.store(false, Ordering::SeqCst);
    s.tick(wall()).await;
    assert!(until(4.0, || !m.link.state().recording).await, "off air stops it (no delay)");
    assert_eq!(m.run().unexpected_at, 0.0, "not an unexpected stop");
    assert!(r.audit_actions().contains(&"reaper.stop".to_owned()));

    // Start.
    m.with_cfg(|c| {
        c.follow_stream = false;
        c.follow_start = true;
    });
    s.tick(wall()).await;
    assert!(!until(0.2, || r.fake.lock().recording).await, "nothing before Start is pressed");
    r.board.started.store(true, Ordering::SeqCst);
    s.tick(wall()).await;
    assert!(until(4.0, || m.link.state().recording).await, "Start starts it");
    assert!(m.run().ours && m.run().wanted);
    assert!(r.board.audit.lock().unwrap().iter().any(|a| a.1.ends_with("because Start was pressed")));
    r.board.started.store(false, Ordering::SeqCst);
    s.tick(wall()).await;
    assert!(until(4.0, || !m.link.state().recording).await, "Stop stops it");

    // A schedule window.
    m.with_cfg(|c| {
        c.follow_start = false;
        c.follow_schedule = true;
    });
    r.board.window.store(true, Ordering::SeqCst);
    s.tick(wall()).await;
    assert!(until(4.0, || m.link.state().recording).await, "a window starts it");
    r.board.window.store(false, Ordering::SeqCst);
    s.tick(wall()).await;
    assert!(until(4.0, || !m.link.state().recording).await, "its end stops it");
    r.stop().await;
}

#[tokio::test]
async fn losing_sight_of_the_stream_does_not_stop_the_recording() {
    let r = rig().await;
    r.configure(json!({"follow_stream": true, "stop_delay": 3}));
    r.start().await;
    let m = r.machine();
    let s = r.service();
    assert!(until(6.0, || m.link.state().record_heard).await);
    r.board.on_air.store(true, Ordering::SeqCst);
    s.tick(wall()).await;
    assert!(until(4.0, || m.link.state().recording).await);
    r.board.air_unknown.store(true, Ordering::SeqCst);
    s.tick(wall()).await;
    s.tick(wall() + 60.0).await;
    assert!(!until(0.2, || !m.link.state().recording).await, "unknown is not off air");
    // Seen again, and off: the stop delay runs as ever.
    r.board.on_air.store(false, Ordering::SeqCst);
    r.board.air_unknown.store(false, Ordering::SeqCst);
    s.tick(wall()).await;
    s.tick(wall() + 4.0).await;
    assert!(until(4.0, || !m.link.state().recording).await, "stopped once it is known to be off");
    r.stop().await;
}

#[tokio::test]
async fn a_stop_delay_holds_the_recording_open() {
    let r = rig().await;
    r.configure(json!({"follow_stream": true, "stop_delay": 3}));
    r.start().await;
    let m = r.machine();
    let s = r.service();
    assert!(until(6.0, || m.link.state().record_heard).await);
    r.board.on_air.store(true, Ordering::SeqCst);
    s.tick(wall()).await;
    assert!(until(4.0, || m.link.state().recording).await);
    r.board.on_air.store(false, Ordering::SeqCst);
    s.tick(wall()).await;
    s.tick(wall() + 1.0).await;
    assert!(!until(0.2, || !m.link.state().recording).await, "still recording inside the delay");
    s.tick(wall() + 4.0).await;
    assert!(until(4.0, || !m.link.state().recording).await, "stopped once the delay is over");
    r.stop().await;
}

#[tokio::test]
async fn someone_stops_it_while_the_service_is_live() {
    let r = rig().await;
    r.configure(json!({"follow_stream": true}));
    r.start().await;
    let m = r.machine();
    let s = r.service();
    assert!(until(6.0, || m.link.state().record_heard).await);
    r.board.on_air.store(true, Ordering::SeqCst);
    s.tick(wall()).await;
    assert!(until(4.0, || m.link.state().recording).await);
    r.fake.lock().recording = false;
    r.fake.say(&[("/record", f(0.0))]); // stopped in REAPER by hand
    assert!(until(4.0, || !m.link.state().recording).await);
    assert_eq!(m.health().0, "error", "it is an error");
    assert!(m.health().1.contains("not recording while the service is live"), "and says why: {:?}", m.health());
    assert!(r.audit_actions().contains(&"reaper.stopped".to_owned()));
    s.tick(wall()).await;
    assert!(!until(0.2, || r.fake.sent("/record") > 1).await, "it is not started again behind their back");
    r.board.on_air.store(false, Ordering::SeqCst);
    s.tick(wall()).await;
    assert_ne!(m.health().0, "error", "the error ends with the service: {:?}", m.health());
    r.stop().await;
}

#[tokio::test]
async fn reaper_that_does_not_start_is_an_error_and_record_is_not_pressed_again() {
    let r = rig().await;
    r.configure(json!({"follow_stream": true}));
    r.start().await;
    let m = r.machine();
    let s = r.service();
    assert!(until(6.0, || m.link.state().record_heard).await);
    r.fake.lock().ignore_record = true;
    r.board.on_air.store(true, Ordering::SeqCst);
    s.tick(wall()).await;
    assert!(until(4.0, || r.fake.sent("/record") == 1).await);
    let later = wall() + 16.0;
    s.tick(later).await;
    assert_eq!(m.health_at(later).0, "error", "an error, once it had time");
    s.tick(later + 2.0).await;
    assert!(!until(0.2, || r.fake.sent("/record") > 1).await, "record is not pressed again and again");
    r.fake.lock().ignore_record = false;
    r.board.on_air.store(false, Ordering::SeqCst);
    s.tick(wall()).await;
    r.stop().await;
}

#[tokio::test]
async fn an_alert_button_is_raised_once_and_cleared_when_fixed() {
    let r = rig().await;
    r.configure(json!({"alert_warn": "booth", "alert_error": "nosuch"}));
    r.start().await;
    let m = r.machine();
    let s = r.service();
    assert!(until(6.0, || m.reached() && m.tracks().len() == 3).await);
    r.fake.lock().tracks.get_mut(&1).unwrap().1 = 0.0;
    m.link.refresh();
    assert!(until(4.0, || !m.link.state().tracks[&1].armed).await);
    s.tick(wall()).await;
    s.tick(wall()).await;
    assert_eq!(r.board.alerts.presses(), [("booth".to_owned(), "REAPER (Record PC)".to_owned())], "raised once");
    assert!(r.board.alerts.flashing("booth"), "and stays up while the problem lasts");
    r.fake.lock().tracks.get_mut(&1).unwrap().1 = 1.0;
    m.link.refresh();
    assert!(until(4.0, || m.link.state().tracks[&1].armed).await);
    s.tick(wall()).await;
    assert_eq!(m.run().alerted, "", "cleared when fixed");

    // An error with a button that does not exist raises nothing; one that is flashing already is not pressed again.
    m.link.state().heard_at = wall() - 100.0;
    s.tick(wall()).await;
    assert_eq!(r.board.alerts.presses().len(), 1, "no such button");
    m.with_cfg(|c| c.alert_error = "bad".to_owned());
    assert!(r.board.alerts.press("bad", "somebody else"));
    m.run().alerted = "";
    s.tick(wall()).await;
    assert_eq!(r.board.alerts.presses().len(), 2, "it is flashing already: a second press would end it");
    assert!(r.board.alerts.flashing("bad"));
    r.stop().await;
}

#[tokio::test]
async fn the_recording_hook_and_the_slide_tag() {
    let r = rig().await;
    r.configure(json!({}));
    r.start().await;
    let m = r.machine();
    assert!(until(6.0, || m.link.state().record_heard).await);
    let hook = r.host.using::<RecordingCap>(RECORDING).expect("offered while on");
    let tag = r.host.using::<TagAction>(&format!("{TAG_ACTION}reaper")).expect("offered while on");

    let done = (hook.0)("record".into(), String::new(), "a test".into()).await;
    assert_eq!(done, Ok(vec!["Record PC".to_owned()]));
    assert!(until(4.0, || m.link.state().recording).await);
    assert!(r.board.audit.lock().unwrap().iter().any(|a| a.0 == "reaper.record" && a.1 == "REAPER (Record PC): started recording (from a test)" && a.2 == "record"), "{:?}", r.board.audit.lock().unwrap());
    assert_eq!((tag.0)(Some("marker=Sermon".into())).await, Ok("REAPER marker added.".to_owned()), "the tag adds a named marker");
    assert!(until(4.0, || r.fake.last_marker().as_deref() == Some("Sermon")).await, "named");
    assert_eq!((tag.0)(Some("action=40001".into())).await, Ok("REAPER action sent.".to_owned()));
    assert!(until(4.0, || r.fake.got("/action", &[Arg::Int(40001)])).await);
    assert_eq!((tag.0)(Some("  STOP ".into())).await, Ok("REAPER stopped recording.".to_owned()), "stop through the tag, in any case");
    assert!(until(4.0, || !m.link.state().recording).await);
    for bad in ["", "dance", "action=abc"] {
        assert!((tag.0)(Some(bad.into())).await.is_err(), "tag {bad:?} refused");
    }
    assert!((tag.0)(None).await.is_err());
    assert_eq!((hook.0)("dance".into(), String::new(), String::new()).await, Err("REAPER can record, stop, marker or action.".to_owned()));
    assert_eq!((hook.0)("action".into(), "0".into(), String::new()).await, Err("Give REAPER's action number, like action=40157.".to_owned()));
    r.stop().await;

    let r = rig().await;
    r.store.replace("reaper", &json!({"machines": []})).unwrap();
    r.start().await;
    let hook = r.host.using::<RecordingCap>(RECORDING).unwrap();
    assert_eq!((hook.0)("record".into(), String::new(), String::new()).await, Err("No REAPER computer is set up.".to_owned()));
    r.stop().await;

    let r = rig().await;
    r.fake.lock().silent = true;
    r.configure(json!({}));
    r.start().await;
    let hook = r.host.using::<RecordingCap>(RECORDING).unwrap();
    assert_eq!((hook.0)("record".into(), String::new(), String::new()).await, Err("No REAPER computer answered.".to_owned()), "a computer that has not answered is not asked");
    r.stop().await;
}

#[tokio::test]
async fn song_and_stage_message_markers() {
    let r = rig().await;
    r.configure(json!({}));
    r.start().await;
    let m = r.machine();
    let s = r.service();
    assert!(until(6.0, || m.link.state().record_heard).await);
    r.host.announce(PRESENTATION_UP, "Before");
    assert!(!until(0.2, || !r.fake.lock().markers.is_empty()).await, "no marker while not recording");
    s.record("");
    assert!(until(4.0, || m.link.state().recording).await);
    let n = r.fake.lock().markers.len();
    r.host.announce(PRESENTATION_UP, "Amazing Grace");
    assert!(until(4.0, || r.fake.lock().markers.len() == n + 1 && r.fake.last_marker().as_deref() == Some("Amazing Grace")).await, "a marker for the new presentation");
    r.host.announce(PRESENTATION_UP, "Amazing Grace");
    assert!(!until(0.2, || r.fake.lock().markers.len() > n + 1).await, "the same one again adds none");
    r.host.announce(MESSAGE_SENT, "Wrap up");
    assert!(!until(0.2, || r.fake.lock().markers.len() > n + 1).await, "stage messages are off by default");
    m.with_cfg(|c| c.message_markers = true);
    r.host.announce(MESSAGE_SENT, "Wrap up");
    assert!(until(4.0, || r.fake.last_marker().as_deref() == Some("Message: Wrap up")).await, "a marker for a stage message: {:?}", r.fake.lock().markers);
    m.with_cfg(|c| c.song_markers = false);
    r.host.announce(PRESENTATION_UP, "How Great");
    assert!(!until(0.2, || r.fake.last_marker().as_deref() == Some("How Great")).await, "a computer that does not want song markers gets none");
    r.stop().await;
}

#[tokio::test]
async fn board_widgets_show_and_press() {
    let r = rig().await;
    r.configure(json!({}));
    r.start().await;
    let m = r.machine();
    let s = r.service();
    assert!(until(6.0, || m.reached() && m.tracks().len() == 3).await);
    let widgets = r.host.using::<relay_core::caps::BoardWidgets>("board.widgets.reaper").expect("offered while on");
    let defs = (widgets.definitions)();
    let types: Vec<&str> = defs.iter().filter_map(|w| w["type"].as_str()).collect();
    assert_eq!(types, ["reaper.record", "reaper.stop", "reaper.marker", "reaper.action", "reaper.status", "reaper.meters"]);
    let items = vec![json!({"id": "a", "type": "reaper.record"}), json!({"id": "b", "type": "reaper.status"}), json!({"id": "c", "type": "reaper.meters"})];
    let d = (widgets.data)(&items);
    assert_eq!(d["a"], json!({"lit": false}), "record lit while stopped");
    assert_eq!(d["b"]["lines"], json!(["Stopped", "Armed 1 of 3"]));
    assert!(d["c"]["lines"][0].as_str().unwrap().starts_with("Pastor"), "{d}");
    assert_eq!(d["c"]["lines"][0], json!("Pastor         ▮▮▮▮▮▯▯▯▯▯"), "half a meter, in 14 columns");
    assert!(!d.to_string().contains("127.0.0.1"), "no address on a board");

    assert!(s.board_press("reaper.marker", &json!({"name": "Offering"}), None).await.is_ok(), "a board marker");
    assert!(until(4.0, || r.fake.last_marker().as_deref() == Some("Offering")).await);
    assert!(s.board_press("reaper.action", &json!({}), None).await.is_err(), "an action button with no number");
    assert!(s.board_press("reaper.nothing", &json!({}), None).await.is_err());
    assert!(s.board_press("reaper.record", &json!({}), None).await.is_ok(), "a board record");
    assert!(until(4.0, || m.link.state().recording).await);
    assert_eq!((widgets.data)(&items[..1])["a"], json!({"lit": true}), "lit while recording");
    assert!(until(4.0, || (widgets.data)(&items[1..2])["b"]["lines"][0].as_str().is_some_and(|l| l.starts_with("● REC 0:0"))).await, "{}", (widgets.data)(&items[1..2]));
    assert!(s.board_press("reaper.stop", &json!({}), None).await.is_ok());
    assert!(until(4.0, || !m.link.state().recording).await);
    assert!(r.audit_actions().contains(&"reaper.marker".to_owned()) && r.audit_actions().contains(&"reaper.stop".to_owned()));
    r.stop().await;
}

#[tokio::test]
async fn the_network_map_lists_the_computers_it_records_on() {
    let r = rig().await;
    r.store.replace("reaper", &json!({"machines": [{"id": "a", "name": "Record PC", "host": "127.0.0.1"}, {"id": "b", "name": "Named", "host": "studio.local", "listen_port": 9002}, {"id": "c", "name": "No address"}]})).unwrap();
    // (Not started: a name that is not an address would be looked up, and a lookup cannot be cut short.)
    assert!(r.host.using::<GearFeed>(GEAR_REAPER).is_none(), "not offered until the module is on");
    assert_eq!(r.service().gear_list(), json!({"devices": [
        {"ip": "127.0.0.1", "name": "Record PC", "kind": "computer", "tags": ["REAPER"], "offline": false},
        {"host": "studio.local", "name": "Named", "kind": "computer", "tags": ["REAPER"], "offline": false},
    ]}));
}

#[tokio::test]
async fn switched_off_it_offers_nothing_and_hears_nothing() {
    let r = rig().await;
    r.configure(json!({}));
    r.start().await;
    let m = r.machine();
    assert!(until(6.0, || m.link.state().record_heard).await);
    r.service().record("");
    assert!(until(4.0, || m.link.state().recording).await);
    r.stop().await;
    assert!(!m.link.is_open(), "the socket is closed");
    assert!(r.host.using::<RecordingCap>(RECORDING).is_none(), "the hook is cleared");
    assert!(r.host.using::<TagAction>(&format!("{TAG_ACTION}reaper")).is_none());
    assert!(r.host.using::<GearFeed>(GEAR_REAPER).is_none());
    assert!(r.host.using::<relay_core::caps::BoardWidgets>("board.widgets.reaper").is_none());
    assert!(r.service().machines().is_empty(), "no computer is held");
    assert_eq!(relay_core::Module::health(&*r.module).detail, "Add a REAPER computer");
    let before = r.fake.lock().markers.len();
    r.host.announce(PRESENTATION_UP, "Late");
    assert!(!until(0.2, || r.fake.lock().markers.len() > before).await, "no listener is left");
    let n = r.fake.lock().got.len();
    r.fake.say(&[("/record", f(1.0))]);
    assert!(!until(0.2, || r.fake.lock().got.len() > n).await, "nothing is sent");
}

#[tokio::test]
async fn a_taken_listen_port_is_tried_again() {
    let r = rig().await;
    let hold = std::net::UdpSocket::bind(("127.0.0.1", r.relay_port)).unwrap();
    r.configure(json!({}));
    r.start().await;
    let m = r.machine();
    assert!(until(4.0, || m.error().contains("UDP port")).await, "says the port is taken: {:?}", m.error());
    assert_eq!(m.health().0, "error");
    drop(hold);
    assert!(until(4.0, || m.error().is_empty() && m.link.is_open()).await, "opens once it is free");
    assert!(until(6.0, || m.link.state().record_heard).await, "and then follows REAPER");
    r.stop().await;
}

#[tokio::test]
async fn the_settings_route() {
    let r = rig().await;
    r.store.replace("reaper", &json!({"machines": []})).unwrap();
    r.start().await;
    let (status, body) = r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"machines": [{"name": "Record PC"}]}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mid = body["machines"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(r.store.0.lock().unwrap()["reaper"]["machines"][0]["id"], json!(mid), "saved");
    assert!(r.board.notes.lock().unwrap().iter().any(|n| n.0 == "reaper.settings"));
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"machines": [{"host": "not a host!"}]}))).await.0, StatusCode::BAD_REQUEST, "a bad address is refused");
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"machines": [{}, {}, {}, {}, {}]}))).await.0, StatusCode::BAD_REQUEST, "five computers are refused");
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"machines": [{"listen_port": 9001}, {"listen_port": 9001}]}))).await.0, StatusCode::BAD_REQUEST, "two on one listen port are refused");
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"nope": 1}))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), None).await.0, StatusCode::UNPROCESSABLE_ENTITY, "a body that is not an object");
    let (_, body) = r.send(Method::GET, A, None).await;
    let st = &body["machines"][0]["state"];
    assert_eq!((st["health"].clone(), st["detail"].clone()), (json!("error"), json!("Set REAPER's address.")), "no address: says so");
    assert!(body["alert_buttons"].is_array() && body["alert_buttons"].as_array().unwrap().len() == 2, "the page gets the alert buttons to choose from");
    assert_eq!(body["tracks_max"], json!(64));
    r.board.refuse.lock().unwrap().extend(["reaper.manage"]);
    assert_eq!(r.send(Method::PUT, &format!("{A}/settings"), Some(json!({"machines": []}))).await.0, StatusCode::FORBIDDEN, "a viewer cannot change it");
    assert_eq!(r.send(Method::GET, A, None).await.0, StatusCode::OK, "a viewer can read it");
    assert_eq!(r.send(Method::POST, &format!("{A}/test"), Some(json!({}))).await.0, StatusCode::FORBIDDEN);
    r.stop().await;
}

#[tokio::test]
async fn the_operator_routes() {
    let r = rig().await;
    r.store.replace("reaper", &json!({"machines": []})).unwrap();
    r.start().await;
    assert_eq!(r.send(Method::POST, &format!("{A}/record"), Some(json!({}))).await.0, StatusCode::BAD_GATEWAY, "no computer answers");
    r.stop().await;

    let r = rig().await;
    r.configure(json!({}));
    r.start().await;
    let m = r.machine();
    assert!(until(6.0, || m.reached() && m.tracks().len() == 3).await);
    r.board.refuse.lock().unwrap().push("reaper.control");
    assert_eq!(r.send(Method::POST, &format!("{A}/record"), Some(json!({}))).await.0, StatusCode::FORBIDDEN, "a viewer cannot record");
    r.board.refuse.lock().unwrap().clear();

    let (status, body) = r.send(Method::POST, &format!("{A}/record"), Some(json!({"machine": "rec1"}))).await;
    assert_eq!((status, body), (StatusCode::OK, json!({"ok": true, "done": ["Record PC"]})), "record");
    assert!(until(4.0, || r.fake.sent("/record") == 1).await, "sent once");
    assert!(r.board.notes.lock().unwrap().contains(&("reaper.record".to_owned(), "REAPER (Record PC): started recording".to_owned())));
    assert_eq!(r.send(Method::POST, &format!("{A}/record"), Some(json!({"machine": "zz"}))).await.0, StatusCode::NOT_FOUND, "no such computer");
    assert_eq!(r.send(Method::POST, &format!("{A}/record"), Some(json!({"machine": 5}))).await.0, StatusCode::NOT_FOUND);
    assert!(until(4.0, || m.link.state().recording).await);

    let (status, _) = r.send(Method::POST, &format!("{A}/marker"), Some(json!({"name": "  Sermon\n"}))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(until(4.0, || r.fake.last_marker().as_deref() == Some("Sermon")).await, "marker inserted then named");
    assert!(r.board.notes.lock().unwrap().contains(&("reaper.marker".to_owned(), "REAPER (Record PC): marker Sermon".to_owned())));
    r.send(Method::POST, &format!("{A}/marker"), Some(json!({}))).await;
    assert!(r.board.notes.lock().unwrap().contains(&("reaper.marker".to_owned(), "REAPER (Record PC): marker".to_owned())), "an unnamed marker's note has no trailing space");

    assert_eq!(r.send(Method::POST, &format!("{A}/action"), Some(json!({"action": "x"}))).await.0, StatusCode::BAD_REQUEST, "an action needs a number");
    assert_eq!(r.send(Method::POST, &format!("{A}/action"), Some(json!({"action": 40001.5}))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(r.send(Method::POST, &format!("{A}/action"), Some(json!({"action": "0"}))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(r.send(Method::POST, &format!("{A}/action"), Some(json!({"action": "40001"}))).await.0, StatusCode::OK);
    assert_eq!(r.send(Method::POST, &format!("{A}/action"), Some(json!({"action": 40002}))).await.0, StatusCode::OK);
    assert!(until(4.0, || r.fake.got("/action", &[Arg::Int(40001)]) && r.fake.got("/action", &[Arg::Int(40002)])).await, "action");

    let track = |body: serde_json::Value| async { r.send(Method::POST, &format!("{A}/track"), Some(body)).await };
    assert_eq!(track(json!({"machine": "rec1", "track": 2, "arm": true})).await.0, StatusCode::OK);
    assert!(until(4.0, || r.fake.got("/track/2/recarm", &f(1.0))).await, "arm");
    assert!(until(4.0, || r.fake.lock().tracks[&2].1 == 1.0).await);
    assert_eq!(track(json!({"machine": "rec1", "track": 2, "mute": false})).await.0, StatusCode::OK);
    assert!(until(4.0, || r.fake.got("/track/2/mute", &f(0.0))).await, "unmute");
    assert!(r.board.notes.lock().unwrap().iter().any(|n| n.0 == "reaper.track" && n.1 == "REAPER (Record PC): armed Band"));
    assert!(r.board.notes.lock().unwrap().iter().any(|n| n.1 == "REAPER (Record PC): unmuted Band"));
    assert_eq!(track(json!({"machine": "rec1", "track": 2})).await.0, StatusCode::BAD_REQUEST, "arm needs yes or no");
    assert_eq!(track(json!({"machine": "rec1", "track": 999, "arm": true})).await.0, StatusCode::BAD_REQUEST, "track out of range");
    assert_eq!(track(json!({"machine": "zz", "track": 1, "arm": true})).await.0, StatusCode::NOT_FOUND);

    let (status, body) = r.send(Method::POST, &format!("{A}/stop"), Some(json!({}))).await;
    assert_eq!((status, body), (StatusCode::OK, json!({"ok": true, "done": ["Record PC"]})), "stop");
    assert!(until(4.0, || !r.fake.lock().recording).await);

    // An unconfirmed stop points at REAPER's save prompt, and REAPER's answer clears it.
    m.link.state().recording = true;
    m.run().stop_sent_at = wall() - 31.0;
    assert_eq!(m.health().0, "warn");
    assert!(m.health().1.contains("prompt to save"), "{:?}", m.health());
    m.apply(&[("/record".to_owned(), f(0.0))], wall()).await;
    assert_eq!(m.run().stop_sent_at, 0.0, "REAPER's answer clears it");

    r.stop().await;
}

#[tokio::test]
async fn the_test_button() {
    let r = rig().await;
    r.configure(json!({}));
    r.start().await;
    let m = r.machine();
    assert!(until(6.0, || m.link.state().record_heard).await);
    let (_, body) = r.send(Method::POST, &format!("{A}/test"), Some(json!({"machine": "rec1"}))).await;
    assert_eq!(body, json!({"ok": true, "detail": "Record PC: REAPER answered: 3 tracks, 1 armed, not recording."}), "{body}");
    assert_eq!(r.send(Method::POST, &format!("{A}/test"), Some(json!({"machine": "zz"}))).await.1, json!({"ok": false, "detail": "Save this REAPER computer first."}));
    r.fake.lock().silent = true;
    let (_, body) = r.send(Method::POST, &format!("{A}/test"), Some(json!({"machine": "rec1"}))).await;
    assert_eq!(body["ok"], json!(false));
    let detail = body["detail"].as_str().unwrap();
    assert!(detail.contains("did not answer") && detail.contains(&format!("device port to {}", r.relay_port)), "{detail}");
    r.stop().await;

    let r = rig().await;
    r.store.replace("reaper", &json!({"machines": [{"id": "rec1", "name": "No Address"}]})).unwrap();
    r.start().await;
    let (_, body) = r.send(Method::POST, &format!("{A}/test"), Some(json!({"machine": "rec1"}))).await;
    assert_eq!(body, json!({"ok": false, "detail": "No Address: Set REAPER's address."}));
    r.stop().await;
}

#[test]
fn a_computers_saved_settings_are_what_the_machine_follows() {
    use relay_module_reaper::machine::{clock, Cfg};
    let s = clean_settings(&json!({"machines": [{"id": "a", "name": "Booth", "host": "10.0.0.7", "port": 8001, "listen_port": 9005, "tracks": 8, "follow_stream": true, "follow_start": true,
        "follow_schedule": true, "stop_delay": 90, "song_markers": false, "message_markers": true, "check_armed": false, "expect": ["Pastor", "Band"], "silent_s": 45,
        "alert_error": "bad", "alert_warn": "meh"}, {}]}));
    let c = Cfg::from_json(&s["machines"][0]);
    assert_eq!((c.id.as_str(), c.name.as_str(), c.host.as_str(), c.port, c.listen_port, c.tracks), ("a", "Booth", "10.0.0.7", 8001, 9005, 8));
    assert_eq!((c.follow_stream, c.follow_start, c.follow_schedule, c.song_markers, c.message_markers, c.check_armed), (true, true, true, false, true, false));
    assert_eq!((c.stop_delay, c.silent_s, c.expect, c.alert_error.as_str(), c.alert_warn.as_str()), (90.0, 45.0, vec!["Pastor".to_owned(), "Band".to_owned()], "bad", "meh"));
    let d = Cfg::from_json(&s["machines"][1]);
    assert_eq!((d.follow_stream, d.follow_start, d.follow_schedule, d.song_markers, d.message_markers, d.check_armed), (false, false, false, true, false, true), "a computer saved with nothing records with nothing");
    assert_eq!((d.port, d.listen_port, d.tracks, d.stop_delay, d.silent_s), (8000, 9001, 16, 60.0, 30.0));

    assert_eq!((clock(0.0), clock(59.0), clock(60.0), clock(3599.0), clock(3600.0), clock(3725.0), clock(-5.0)), ("0:00".to_owned(), "0:59".to_owned(), "1:00".to_owned(), "59:59".to_owned(), "1:00:00".to_owned(), "1:02:05".to_owned(), "0:00".to_owned()));
}

#[tokio::test]
async fn health_pills_the_connection_test_and_a_changed_port() {
    use relay_core::Module;
    let r = rig().await;
    r.configure(json!({}));
    r.start().await;
    let m = r.machine();
    assert!(until(6.0, || m.link.state().record_heard).await);
    assert!(r.module.pills().is_empty());
    assert_eq!(r.module.test().await["ok"], json!(true));
    assert_eq!(r.service().health().1, m.health().1, "one computer is not named");
    r.service().record("");
    assert!(until(4.0, || m.link.state().recording).await);
    assert_eq!(r.module.pills(), vec![json!({"id": "reaper", "text": "REC", "href": "#reaper"})]);
    let refreshes = r.fake.refreshes();
    r.module.network_changed();
    assert!(until(6.0, || r.fake.refreshes() > refreshes).await, "it connects again");
    r.stop().await;

    r.store.replace("reaper", &json!({"machines": [
        {"id": "rec1", "name": "Record PC", "host": "127.0.0.1", "port": r.fake.port, "listen_port": r.relay_port},
        {"id": "rec2", "name": "Spare", "host": "127.0.0.1", "port": 1, "listen_port": fake::free_udp_port(), "silent_s": 5}]})).unwrap();
    r.start().await;
    assert!(until(6.0, || r.machine().reached()).await);
    let spare = r.service().machine("rec2").unwrap();
    let (level, detail) = r.service().health();
    assert!(detail.starts_with("Record PC: ") && detail.contains(" Spare: "), "{detail}");
    let rank = |h: &str| ["idle", "ok", "warn", "error"].iter().position(|x| *x == h).unwrap();
    assert_eq!(rank(level), rank(spare.health().0).max(rank(r.machine().health().0)), "the worst level");
    assert_eq!(r.module.test().await["ok"], json!(false), "one that does not answer fails the test");
    r.stop().await;
}

#[tokio::test]
async fn a_rolling_reaper_is_not_told_to_record_before_it_says_it_is_recording() {
    let r = rig().await;
    r.fake.lock().silent = true;
    r.configure(json!({"follow_stream": true}));
    r.start().await;
    let m = r.machine();
    let s = r.service();
    assert!(until(4.0, || r.fake.sent("/action") > 0).await);
    r.board.on_air.store(true, Ordering::SeqCst);
    r.fake.say(&[("/time", f(12.0))]);
    assert!(until(4.0, || m.reached()).await);
    s.tick(wall()).await;
    assert_eq!(s.record(""), Vec::<String>::new(), "nor by hand");
    assert!(!until(0.2, || r.fake.sent("/record") > 0).await);
    r.fake.say(&[("/record", f(1.0))]);
    assert!(until(4.0, || m.link.state().record_heard).await);
    s.tick(wall()).await;
    assert!(!until(0.2, || r.fake.sent("/record") > 0).await);
    r.stop().await;
}

#[tokio::test]
async fn a_second_record_is_not_sent_while_the_first_waits() {
    let r = rig().await;
    r.configure(json!({}));
    r.start().await;
    let m = r.machine();
    let s = r.service();
    assert!(until(6.0, || m.link.state().record_heard).await);
    r.fake.lock().ignore_record = true;
    assert_eq!((s.record(""), s.record("")), (vec!["Record PC".to_owned()], vec!["Record PC".to_owned()]));
    assert!(until(4.0, || r.fake.sent("/record") == 1).await);
    assert!(!until(0.2, || r.fake.sent("/record") > 1).await);
    r.stop().await;
}

#[tokio::test]
async fn an_automatic_recording_still_stops_after_a_settings_save_and_after_a_relay_restart() {
    for relay_restarted in [false, true] {
        let r = rig().await;
        r.configure(json!({"follow_stream": true}));
        r.start().await;
        let s = r.service();
        assert!(until(6.0, || r.machine().link.state().record_heard).await);
        r.board.on_air.store(true, Ordering::SeqCst);
        s.tick(wall()).await;
        assert!(until(4.0, || r.machine().recording()).await);
        s.tick(wall()).await;
        if relay_restarted {
            r.stop().await;
            r.start().await;
        } else {
            s.restart().await;
        }
        assert!(until(6.0, || r.machine().recording()).await);
        r.board.on_air.store(false, Ordering::SeqCst);
        s.tick(wall()).await;
        s.tick(wall()).await;
        assert!(until(4.0, || !r.fake.lock().recording).await, "stopped (relay restarted: {relay_restarted})");
        r.stop().await;
    }
}

#[tokio::test]
async fn a_recording_begun_by_hand_and_stopped_in_reaper_is_not_started_again() {
    let r = rig().await;
    r.configure(json!({"follow_stream": true}));
    r.start().await;
    let m = r.machine();
    let s = r.service();
    assert!(until(6.0, || m.link.state().record_heard).await);
    r.fake.lock().recording = true;
    r.fake.say(&[("/record", f(1.0))]);
    assert!(until(4.0, || m.recording()).await);
    r.board.on_air.store(true, Ordering::SeqCst);
    s.tick(wall()).await;
    r.fake.lock().recording = false;
    r.fake.say(&[("/record", f(0.0))]);
    assert!(until(4.0, || !m.recording()).await);
    s.tick(wall()).await;
    assert!(!until(0.2, || r.fake.sent("/record") > 0).await);
    assert_eq!(m.health().0, "error");
    r.stop().await;
}

#[tokio::test]
async fn never_answering_during_a_service_is_an_error_and_one_alert() {
    let r = rig().await;
    r.fake.lock().silent = true;
    r.configure(json!({"follow_stream": true, "alert_error": "booth"}));
    r.start().await;
    let m = r.machine();
    let s = r.service();
    r.board.on_air.store(true, Ordering::SeqCst);
    let now = wall();
    s.tick(now).await;
    assert_eq!(m.health_at(now).0, "idle", "it has a moment to answer");
    s.tick(now + 16.0).await;
    s.tick(now + 17.0).await;
    assert_eq!(m.health_at(now + 17.0).0, "error");
    assert_eq!(r.board.alerts.presses().len(), 1);
    r.stop().await;
}

#[tokio::test]
async fn a_reaper_that_stopped_answering_does_not_look_like_it_records() {
    let r = rig().await;
    r.configure(json!({}));
    r.start().await;
    let m = r.machine();
    let s = r.service();
    assert!(until(6.0, || m.link.state().record_heard).await);
    s.record("");
    assert!(until(4.0, || m.recording()).await);
    m.link.state().heard_at = wall() - 100.0;
    s.tick(wall()).await;
    assert!(r.board.recording.lock().unwrap().is_none(), "no status");
    assert!(relay_core::Module::pills(&*r.module).is_empty(), "no pill");
    let widgets = r.host.using::<relay_core::caps::BoardWidgets>("board.widgets.reaper").unwrap();
    assert_eq!((widgets.data)(&[json!({"id": "a", "type": "reaper.record"})])["a"], json!({"lit": false}));
    r.stop().await;
}

#[tokio::test]
async fn stop_is_sent_once_while_reaper_finishes_its_files() {
    let r = rig().await;
    r.configure(json!({"follow_stream": true}));
    r.start().await;
    let m = r.machine();
    let s = r.service();
    assert!(until(6.0, || m.link.state().record_heard).await);
    r.board.on_air.store(true, Ordering::SeqCst);
    s.tick(wall()).await;
    assert!(until(4.0, || m.recording()).await);
    r.fake.lock().silent = true; // it hears the stop and has not confirmed yet
    r.board.on_air.store(false, Ordering::SeqCst);
    let now = wall();
    s.tick(now).await;
    s.tick(now + 1.0).await;
    s.tick(now + 2.0).await;
    assert!(until(4.0, || r.fake.sent("/stop") == 1).await);
    assert!(!until(0.2, || r.fake.sent("/stop") > 1).await);
    assert_eq!(m.run().stop_sent_at, now, "so the unconfirmed-stop warning comes on time");
    let said = m.problems(now + 31.0);
    assert!(said.iter().any(|(level, text)| *level == "warn" && text.starts_with("REAPER has not confirmed the stop.")), "{said:?}");
    r.stop().await;
}

/// TEST-05: a save the store refused is never answered as saved, and changes nothing.
#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let r = rig().await;
    for uri in ["/api/admin/reaper/settings", "/api/admin/reaper/projects/settings"] {
        let before = r.store.all();
        r.store.refuse_next_write();
        let (code, said) = r.send(axum::http::Method::PUT, uri, Some(serde_json::json!({"machines": []}))).await;
        r.store.assert_refused(&before, code, &said);
    }
}

/// Audit test 24 (DESK-31): the computers and the project settings are saved by two routes into one block.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_saves_at_once_both_stick() {
    let r = rig().await;
    for days in 10..13 {
        r.store.put("reaper", serde_json::json!({}));
        let answers = r
            .store
            .at_once(
                relay_core::Module::routes(&*r.module),
                ("PUT", "/api/admin/reaper/settings".to_owned(), serde_json::json!({"machines": [{"name": "Booth", "host": "127.0.0.1"}]})),
                ("PUT", "/api/admin/reaper/projects/settings".to_owned(), serde_json::json!({"auto": true, "days": days})),
            )
            .await;
        assert_eq!(answers, [200, 200]);
        let saved = r.store.get("reaper");
        assert_eq!((saved["machines"][0]["name"].as_str(), saved["projects"]["days"].as_i64()), (Some("Booth"), Some(days)), "{saved}");
    }
}

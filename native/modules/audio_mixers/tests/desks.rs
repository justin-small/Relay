#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Audio Mixers against fake desks on localhost (`test_audio_mixers.py`'s live part): each driver following its desk and sending commands, the desks as core
//! channels, a rename from the Network page reaching the desk, sends as core routes, the watchdog's notification, the Planning Center name push, board widgets
//! and a desk that goes away. The fakes speak what the published protocols say, over real sockets; no real desk.

mod common;

use common::fakes::{self, lock, wait_for, Osc};
use common::rig::{desk, rig, rig_with, tuning};
use relay_core::caps::{GearFeed, GearRename, PatchList, RundownNow, GEAR_AUDIO_MIXERS, GEAR_RENAME_PREFIX, PATCH_PREFIX, RUNDOWN_NOW};
use relay_core::routes::WantedSource;
use axum::http::HeaderMap;
use http_body_util::BodyExt;
use relay_core::{HealthState, Module};
use relay_module_audio_mixers::panel;
use relay_module_audio_mixers::ah::{self, Ah};
use relay_module_audio_mixers::board;
use relay_module_audio_mixers::drivers::{Tuning, NOT_CONNECTED, NO_NAMES};
use relay_module_audio_mixers::mirror::Mirror;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use relay_module_audio_mixers::models::{model, OFF_DB};
use relay_module_audio_mixers::osc::Arg;
use relay_module_audio_mixers::yamaha;
use serde_json::{json, Value};

#[tokio::test(flavor = "multi_thread")]
async fn allen_heath_follows_the_desk() {
    let fah = fakes::avantis().await;
    let r = rig(json!({"desks": [desk("av", "FOH", "avantis", fah.port)]}));
    r.start().await;
    let s = r.service();
    let av = s.desk("av").expect("desk");
    wait_for("it connects", || av.driver.connected()).await;
    wait_for("names are asked for and read", || av.mirror.strip("in1").is_some_and(|x| x.name.as_deref() == Some("Pastor"))).await;
    assert_eq!(av.mirror.strip("in1").unwrap().muted, None, "an unknown mute stays unknown");
    fah.push(&[0x90, 0x01, 0x7F, 0x90, 0x01, 0x00]);
    wait_for("a mute on the desk", || av.mirror.strip("in2").unwrap().muted == Some(true)).await;
    fah.push(&[0xB0, 0x63, 0x00, 0xB0, 0x62, 0x17, 0xB0, 0x06, 0x57]);
    wait_for("a fader on the desk", || av.mirror.strip("in1").unwrap().db == Some(-10.0)).await;
    fah.push(&[0xB0, 0x00, 0x00, 0xC0, 0x04]);
    wait_for("a scene on the desk", || av.mirror.scene() == Some(5)).await;
    assert_eq!(s.control("av", "mute", Some("in3"), &json!(true)), "", "Relay mutes");
    wait_for("the desk got the note", || fah.has(&[0x90, 0x02, 0x7F, 0x90, 0x02, 0x00])).await;
    assert_eq!(av.mirror.strip("in3").unwrap().muted, Some(true), "the mirror shows it (A&H does not echo)");
    assert_eq!(s.control("av", "scene", None, &json!(9999)), "No such scene on this desk.");
}

#[tokio::test(flavor = "multi_thread")]
async fn yamaha_follows_the_desk() {
    let fya = fakes::yamaha_cl().await;
    let r = rig(json!({"desks": [desk("cl", "Monitors", "cl5", fya.wire.port)]}));
    r.start().await;
    let s = r.service();
    let cl = s.desk("cl").expect("desk");
    wait_for("it connects and reads", || cl.mirror.strip("in1").is_some_and(|x| x.name.as_deref() == Some("Pastor"))).await;
    assert_eq!(cl.mirror.strip("in1").unwrap().db, Some(-10.0), "its level");
    assert_eq!(cl.mirror.strip("in1").unwrap().muted, Some(false), "on is unmuted");
    wait_for("its scene and title", || cl.mirror.scene() == Some(3) && cl.mirror.scene_name() == "Scene 3").await;
    fya.notify("NOTIFY set MIXER:Current/InCh/Fader/On 1 0 0 \"OFF\"");
    wait_for("a mute on the desk", || cl.mirror.strip("in2").unwrap().muted == Some(true)).await;
    assert_eq!(s.control("cl", "level", Some("in2"), &json!(-5)), "", "Relay sets a level");
    wait_for("the desk answers it", || cl.mirror.strip("in2").unwrap().db == Some(-5.0)).await;
    assert_eq!(s.control("cl", "scene", None, &json!(7)), "", "Relay recalls");
    wait_for("the scene follows", || cl.mirror.scene() == Some(7)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sq_answers_get_requests() {
    let fsq = fakes::sq().await;
    let r = rig(json!({"desks": [desk("sq", "Youth", "sq5", fsq.wire.port)]}));
    r.start().await;
    let s = r.service();
    let sqd = s.desk("sq").expect("desk");
    wait_for("it connects", || sqd.driver.connected()).await;
    wait_for("input 1 is muted, at -5 dB", || sqd.mirror.strip("in1").is_some_and(|x| x.muted == Some(true) && x.db == Some(-5.0))).await;
    assert_eq!(s.control("sq", "name", Some("in1"), &json!("Vox")), NO_NAMES, "no names on an SQ");
    assert_eq!(s.control("sq", "mute", Some("mix1"), &json!(true)), "");
    let want = ah::Sq::new(model("sq5").unwrap(), 1).mute("mix", 1, true);
    wait_for("it goes out as an NRPN", || fsq.wire.has(&want)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_x32_follows_the_desk() {
    let fx = Osc::start(false).await;
    for (a, v) in [
        ("/ch/01/config/name", Arg::from("Lead")),
        ("/ch/01/mix/on", Arg::Int(1)),
        ("/ch/01/mix/fader", Arg::Float(0.75)),
        ("/ch/01/mix/02/on", Arg::Int(1)),
        ("/ch/01/mix/02/level", Arg::Float(0.5)),
        ("/-show/prepos/current", Arg::Int(4)),
        ("/-show/showfile/scene/004/name", Arg::from("Sermon")),
        ("/ch/05/config/name", Arg::from("Old")),
    ] {
        fx.set(a, v);
    }
    let r = rig(json!({"desks": [desk("x", "Chapel", "x32", fx.port)]}));
    r.start().await;
    let s = r.service();
    let x = s.desk("x").expect("desk");
    wait_for("it answers", || x.mirror.strip("in1").is_some_and(|i| i.name.as_deref() == Some("Lead"))).await;
    assert!(fx.heard("/xremote", &[]), "keeps the subscription");
    assert_eq!(x.mirror.strip("in1").unwrap().db, Some(0.0), "its fader");
    assert_eq!(x.mirror.strip("in1").unwrap().muted, Some(false), "on is unmuted");
    wait_for("a send", || x.mirror.strip("in1").is_some_and(|i| i.sends.get(&2) == Some(&(Some(true), Some(-10.0))))).await;
    wait_for("the scene, counted from 1", || x.mirror.scene() == Some(5) && x.mirror.scene_name() == "Sermon").await;
    wait_for("meters", || x.mirror.strip("in1").unwrap().meter.is_some()).await;
    assert_eq!(x.mirror.strip("in1").unwrap().meter.map(f64::round), Some(-6.0), "input 1 at -6 dBFS");
    fx.say("/ch/02/mix/on", &[Arg::Int(0)]).await;
    wait_for("a mute on the desk", || x.mirror.strip("in2").unwrap().muted == Some(true)).await;
    assert_eq!(s.control("x", "name", Some("in3"), &json!("Bass Guitar DI 2")), "", "Relay renames");
    wait_for("cut to twelve characters", || fx.value("/ch/03/config/name") == Some(Arg::from("Bass Guitar"))).await;
    wait_for("and read back", || x.mirror.strip("in3").unwrap().name.as_deref() == Some("Bass Guitar")).await;
}

/// A real M32 lost some answers in the burst at the start: other names arrived, so nothing asked again and those channels stayed blank.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_udp_desk_left_unanswered_is_asked_again() {
    for (wing, kind, name, fader) in [(false, "m32", "/ch/08/config/name", "/ch/08/mix/fader"), (true, "wing", "/ch/8/name", "/ch/8/fdr")] {
        let fake = Osc::start(wing).await;
        let answered = if wing { "/ch/1/name" } else { "/ch/01/config/name" };
        // What Relay asks each to see that it is there.
        fake.set(if wing { "/$ctl/lib/$actidx" } else { "/-show/prepos/current" }, Arg::Int(2));
        fake.set(answered, Arg::from("Kick"));
        fake.set(name, Arg::from("Tom 2"));
        fake.set(fader, Arg::Float(0.75));
        lock(&fake.loses).extend([(name.to_owned(), 2), (fader.to_owned(), 1)]);
        let r = rig(json!({"desks": [desk("d", "Hall", kind, fake.port)]}));
        r.start().await;
        let d = r.service().desk("d").expect("desk");
        wait_for("the lost name and fader", || d.mirror.strip("in8").is_some_and(|i| i.name.as_deref() == Some("Tom 2") && i.db.is_some())).await;
        assert_eq!(fake.times_heard(name), 3, "asked until it answered");
        assert_eq!(fake.times_heard(answered), 1, "what was answered is not asked again");
        // This fake holds no channel 9, as a desk may lack something its model has: Relay stops asking.
        let missing = if wing { "/ch/9/name" } else { "/ch/09/config/name" };
        wait_for("every try", || fake.times_heard(missing) == 6).await;
        let beats = fake.times_heard(if wing { "/*S" } else { "/xremote" });
        wait_for("two more keepalives", || fake.times_heard(if wing { "/*S" } else { "/xremote" }) >= beats + 2).await;
        assert_eq!(fake.times_heard(missing), 6, "and then no more");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_wing_follows_the_desk() {
    let fw = Osc::start(true).await;
    fw.set("/ch/1/name", Arg::from("Choir"));
    fw.set("/ch/1/mute", Arg::Int(1));
    fw.set("/ch/1/fdr", Arg::Float(-10.0));
    fw.set("/$ctl/lib/$actidx", Arg::Int(2));
    let r = rig(json!({"desks": [desk("w", "Hall", "wing", fw.port)]}));
    r.start().await;
    let s = r.service();
    let w = s.desk("w").expect("desk");
    wait_for("it answers", || w.mirror.strip("in1").is_some_and(|i| i.name.as_deref() == Some("Choir"))).await;
    assert!(fw.heard("/*S", &[]), "subscribes");
    assert_eq!(w.mirror.strip("in1").unwrap().db, Some(-10.0), "its fader from ,sff");
    assert_eq!(w.mirror.strip("in1").unwrap().muted, Some(true), "mute 1 is muted");
    assert_eq!(s.control("w", "scene", None, &json!(3)), "", "Relay recalls");
    wait_for("by index, then GO", || fw.heard("/$ctl/lib/$action", &[Arg::from("GO")]) && fw.value("/$ctl/lib/$actionidx") == Some(Arg::Int(3))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_wings_meters_are_read() {
    let fw = Osc::start(true).await;
    fw.set("/$ctl/lib/$actidx", Arg::Int(2));
    let fm = fw.meters.as_ref().unwrap();
    // Channel 1 with its fader down, channel 40 louder on the right, and bus 16, whose output is what counts.
    fm.set((0xA0, 0), [-12.5, -40.0, -128.0, -128.0]);
    fm.set((0xA0, 39), [-30.0, -20.0, 0.0, 0.0]);
    fm.set((0xA2, 15), [0.0, 0.0, -6.0, -9.0]);
    // A report ends sooner than this test, and Relay keeps it alive far more often than that.
    fm.lasts(Duration::from_millis(600));
    let waits = Tuning { wing_meters_port: fm.port, wing_meters_renew: Duration::from_millis(150), ..tuning() };
    let r = rig_with(json!({"desks": [desk("w", "Hall", "wing", fw.port)]}), waits);
    r.start().await;
    let w = r.service().desk("w").expect("desk");
    let meter = |key: &str| w.mirror.strip(key).unwrap().meter;
    wait_for("meters", || meter("in1").is_some()).await;
    assert_eq!((meter("in1"), meter("in40"), meter("mix16")), (Some(-12.5), Some(-20.0), Some(-6.0)));
    assert_eq!((meter("in2"), meter("mix1")), (Some(-90.0), Some(-90.0)), "silence");
    assert_eq!((meter("main1"), meter("dca1")), (None, None), "not asked for");
    let shown = r.service().snapshot(true);
    assert_eq!((&shown["desks"][0]["meters"], &shown["desks"][0]["strips"][0]["meter"]), (&json!(true), &json!(-12.5)), "as the page is told");

    wait_for("they are kept alive for twice as long as a report lasts", || fm.named.load(Ordering::SeqCst) >= 9).await;
    fm.set((0xA0, 0), [-3.0; 4]);
    wait_for("a new level", || meter("in1") == Some(-3.0)).await;
    assert_eq!(fm.connections.load(Ordering::SeqCst), 1, "all over one connection");

    fm.mute.store(true, Ordering::SeqCst);
    wait_for("meters that stop are not left standing", || meter("in1").is_none() && meter("mix16").is_none()).await;
    assert!(w.driver.connected(), "the desk is still there");
    fm.mute.store(false, Ordering::SeqCst);
    wait_for("they are asked for again", || meter("in1") == Some(-3.0)).await;

    // The desk is gone, though its meters still come: none is shown for it.
    w.mirror.link(false);
    w.mirror.set_meters([("in1", Some(-3.0))]);
    assert_eq!(meter("in1"), None);
    r.module.stop().await;
    wait_for("switched off, its connection closes", || fm.open.load(Ordering::SeqCst) == 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wing_without_meters_still_works() {
    let fw = Osc::start(true).await;
    fw.set("/$ctl/lib/$actidx", Arg::Int(2));
    fw.set("/ch/1/name", Arg::from("Choir"));
    let r = rig(json!({"desks": [desk("w", "Hall", "wing", fw.port)]}));
    r.start().await;
    let w = r.service().desk("w").expect("desk");
    wait_for("it is read", || w.mirror.strip("in1").is_some_and(|i| i.name.as_deref() == Some("Choir"))).await;
    assert_eq!((w.driver.connected(), w.driver.error()), (true, String::new()), "no meters is not a lost desk");
    assert_eq!(w.mirror.strip("in1").unwrap().meter, None);
}

/// Four desks at once, the way an install runs them, for what the rest of Relay asks of the module.
struct Five {
    fah: fakes::Wire,
    fya: fakes::Cl,
    fsq: fakes::Sq,
    fx: Osc,
    r: common::rig::Rig,
}

async fn five() -> Five {
    let (fah, fya, fsq) = (fakes::avantis().await, fakes::yamaha_cl().await, fakes::sq().await);
    let fx = Osc::start(false).await;
    for (a, v) in [("/ch/01/config/name", Arg::from("Lead")), ("/ch/01/mix/on", Arg::Int(1)), ("/ch/01/mix/fader", Arg::Float(0.75)), ("/-show/prepos/current", Arg::Int(4)), ("/ch/05/config/name", Arg::from("Old"))] {
        fx.set(a, v);
    }
    let r = rig(json!({"desks": [desk("av", "FOH", "avantis", fah.port), desk("cl", "Monitors", "cl5", fya.wire.port), desk("sq", "Youth", "sq5", fsq.wire.port), desk("x", "Chapel", "x32", fx.port)]}));
    r.start().await;
    let s = std::sync::Arc::clone(r.service());
    for id in ["av", "cl", "sq", "x"] {
        let d = s.desk(id).expect("desk");
        wait_for("every desk connects", || d.driver.connected()).await;
    }
    wait_for("names read", || s.desk("x").unwrap().mirror.strip("in1").is_some_and(|i| i.name.as_deref() == Some("Lead")) && s.desk("av").unwrap().mirror.strip("in1").is_some_and(|i| i.name.is_some())).await;
    // What core would record from the feed.
    let channels: Vec<Value> = s.gear_list()["channels"].as_array().unwrap().iter().flat_map(|g| g["items"].as_array().cloned().unwrap_or_default()).collect();
    *lock(&r.routes.reported) = channels;
    Five { fah, fya, fsq, fx, r }
}

#[tokio::test(flavor = "multi_thread")]
async fn desks_are_gear_and_channels() {
    let f = five().await;
    let reported = lock(&f.r.routes.reported).clone();
    let name = |k: &str| reported.iter().find(|c| c["key"] == json!(k)).map(|c| c["gear_name"].clone());
    assert_eq!(name("x:in1"), Some(json!("Lead")), "an input");
    assert!(reported.iter().any(|c| c["key"] == json!("x:mix2") && c["direction"] == json!("destination")), "a mix is a destination");
    assert_eq!(name("x:in4"), Some(json!("Input 4")), "an unnamed input shows its number");
    let desks: std::collections::BTreeSet<&str> = reported.iter().filter_map(|c| c["key"].as_str()?.split(':').next()).collect();
    assert_eq!(desks.len(), 4, "every desk's channels are reported");
    // The same, as the network map's feed.
    let feed = f.r.host.using::<GearFeed>(GEAR_AUDIO_MIXERS).expect("the feed is offered");
    let got = (feed.0)().expect("a feed");
    assert_eq!(got["devices"].as_array().unwrap().len(), 4);
    assert_eq!(got["devices"][3], json!({"ip": "127.0.0.1", "name": "Chapel", "kind": "mixer", "model": "Behringer X32", "tags": ["Audio mixer"], "offline": false}));
    let x = got["channels"].as_array().unwrap().iter().find(|c| c["within"] == json!("x:")).expect("the X32's channels");
    assert!(x["items"].as_array().unwrap().iter().any(|i| i["key"] == json!("x:in1") && i["direction"] == json!("source") && i["number"] == json!(1) && i["gear_name"] == json!("Lead")));
    // The group names the desk's own gear; four desks at one address are not one box, so none claims the address.
    assert_eq!((&x["key"], &x["name"], &x["kind"], &x["model"]), (&json!("mixer:x"), &json!("Chapel"), &json!("mixer"), &json!("Behringer X32")));
    assert!(x.get("device").is_none());
    f.fah.close();
    f.fya.wire.close();
    f.fsq.wire.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rename_on_the_network_page_reaches_the_desk() {
    let f = five().await;
    let rename = f.r.host.using::<GearRename>(&format!("{GEAR_RENAME_PREFIX}audio_mixers")).expect("offered");
    assert!((rename.can)("x:in1"));
    assert!(!(rename.can)("sq:in1"), "an SQ cannot take it");
    assert!(!(rename.can)("nope:in1"));
    assert_eq!((rename.rename)("x:in1", "Pastor Mic"), Ok(()));
    wait_for("the X32 got it", || f.fx.value("/ch/01/config/name") == Some(Arg::from("Pastor Mic"))).await;
    assert_eq!((rename.rename)("sq:in1", "Vox"), Err(NO_NAMES.to_owned()));
    assert_eq!((rename.rename)("x:in1", "日本語"), Err("Write a name the desk can show (plain letters and numbers).".to_owned()));
    assert_eq!((rename.rename)("nope:in1", "x"), Err("The desk is not connected, so its channel name was not changed.".to_owned()));
}

#[tokio::test(flavor = "multi_thread")]
async fn sends_are_routes() {
    let f = five().await;
    let provider = f.r.routes.provider("audio_mixers");
    assert!(!provider.exclusive() && provider.gain());
    assert_eq!(provider.permission().as_deref(), Some("audio_mixers.control"));
    let cl = f.r.service().desk("cl").unwrap();
    wait_for("the CL's sends are read", || cl.mirror.strip("in72").is_some_and(|i| i.sends.get(&2).is_some_and(|x| x.0.is_some()))).await;
    let from = |key: &str, db: f64| WantedSource { ends: vec![json!({"provider": "audio_mixers", "key": key})], gain_db: Some(db) };
    let end = json!({"provider": "audio_mixers", "key": "cl:mix2"});
    assert_eq!(provider.apply(&end, &[from("cl:in1", -6.0)]).await, "", "no problem");
    wait_for("the send is on", || f.fya.param(yamaha::SEND_ON, 0, 1).as_deref() == Some("1")).await;
    assert_eq!(f.fya.param(yamaha::SEND_LEVEL, 0, 1).as_deref(), Some("-600"), "at -6 dB");
    assert!(f.fya.param(yamaha::SEND_ON, 1, 1).is_none(), "an input already off is left alone");
    wait_for("the gear says the same", || cl.mirror.strip("in1").is_some_and(|i| i.sends.get(&2) == Some(&(Some(true), Some(-6.0))))).await;
    let read = provider.read(&end).await.expect("the Yamaha says what it does");
    assert_eq!(read.iter().map(|s| (s.key.as_str(), s.gain_db)).collect::<Vec<_>>(), [("cl:in1", Some(-6.0))]);
    let av_end = json!({"provider": "audio_mixers", "key": "av:mix1"});
    assert_eq!(provider.apply(&av_end, &[from("av:in1", 0.0)]).await, "");
    let sent = Ah::new(model("avantis").unwrap(), 1).send(1, 1, Some(0.0)).expect("a send");
    wait_for("Avantis gets SysEx 0D", || f.fah.has(&sent)).await;
    assert!(provider.read(&av_end).await.is_none(), "Avantis cannot say");
    assert_eq!(provider.apply(&json!({"key": "nope:mix1"}), &[]).await, "That mix is not on a desk Relay knows.");
    assert_eq!(provider.apply(&json!({"key": "cl:in1"}), &[]).await, "Only a mix takes sends.");
    assert_eq!(provider.apply(&json!({"key": "sq:in1"}), &[]).await, "Only a mix takes sends.");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_watchdog_notifies_once_per_difference() {
    let f = five().await;
    let (s, x) = (std::sync::Arc::clone(f.r.service()), f.r.service().desk("x").unwrap());
    f.r.crew_on();
    s.save(&json!({"watchdog": {"on": true, "user_id": 7, "names": true, "scene": true, "mutes": ["x:main1"]}})).expect("saved");
    f.fx.set("/main/st/mix/on", Arg::Int(1));
    x.driver.osc("/main/st/mix/on", &[]);
    wait_for("main is unmuted", || x.mirror.strip("main1").unwrap().muted == Some(false)).await;
    // `five` waits for the first name only. A baseline saved before this one is read would not miss its change.
    wait_for("input 5 is named", || x.mirror.strip("in5").is_some_and(|i| i.name.as_deref() == Some("Old"))).await;
    let b = s.save_baseline("x").expect("a baseline");
    assert_eq!(b["scene"], json!(5), "baseline saved");
    assert!(s.differences(&x).is_empty(), "nothing differs");
    // A desk pushes over UDP, where a datagram may be lost (a loaded Windows runner drops them): it says it again until heard.
    let heard = || x.mirror.strip("main1").unwrap().muted == Some(true) && x.mirror.strip("in5").unwrap().name.as_deref() == Some("Changed");
    for _ in 0..25 {
        f.fx.say("/ch/05/config/name", &[Arg::from("Changed")]).await;
        f.fx.say("/main/st/mix/on", &[Arg::Int(0)]).await;
        if tokio::time::timeout(std::time::Duration::from_millis(200),wait_for("a first hearing", heard)).await.is_ok() {
            break;
        }
    }
    wait_for("both changes", heard).await;
    assert_eq!(s.differences(&x).len(), 2, "two differences");
    s.watch().await;
    let sent = lock(&f.r.notified).clone();
    // One message, or two when the module's own pass came between the two pushes: either way each difference is told once.
    assert!(sent.iter().all(|n| n.1 == [7]), "to the chosen person: {sent:?}");
    for what in ["named “Changed”", "Main is muted"] {
        assert_eq!(sent.iter().map(|n| n.0.matches(what).count()).sum::<usize>(), 1, "names what changed, once: {sent:?}");
    }
    s.watch().await;
    assert_eq!(lock(&f.r.notified).len(), sent.len(), "not sent twice");
    assert_eq!(s.control("x", "mute", Some("main1"), &json!(false)), "");
    wait_for("main is unmuted again", || x.mirror.strip("main1").unwrap().muted == Some(false)).await;
    let ids: Vec<Value> = s.differences(&x).iter().map(|d| d["id"].clone()).collect();
    assert_eq!(ids, [json!("name:in5:Changed")], "Relay's own change is expected");
    assert_eq!(s.control("x", "scene", None, &json!(9)), "", "a recall from Relay is expected");
    assert_eq!(s.baseline("x").unwrap()["scene"], json!(9), "and the baseline follows the scene");
    // Everything above sent to the one person; with the crew off nobody is told and nothing breaks.
    f.r.host.withdraw_all("crew");
    f.fx.say("/ch/05/config/name", &[Arg::from("Again")]).await;
    wait_for("the new name", || x.mirror.strip("in5").unwrap().name.as_deref() == Some("Again")).await;
    assert!(s.watch().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn mic_names_come_from_planning_center() {
    let f = five().await;
    let s = std::sync::Arc::clone(f.r.service());
    assert_eq!(s.name_preview().await["problem"], json!("Turn on Planning Center to name channels from the plan."), "off without Planning Center");
    let in2 = f.r.routes.channel_ref("x:in2").expect("a channel");
    f.r.host.provide("planning_center", RUNDOWN_NOW, std::sync::Arc::new(RundownNow(Box::new(move |_t: &str, _w: &str| {
        json!({"plan": {"title": "Sunday"}, "mics": [
            {"mic": "2", "position": "Vocals", "channel_ref": in2, "person": {"name": "Anna Smith"}},
            {"mic": "9", "position": "Keys", "channel_ref": "", "person": {"name": "Ben"}}]})
    }))));
    let got = s.name_preview().await;
    let rows: Vec<(Value, Value)> = got["rows"].as_array().unwrap().iter().map(|r| (r["key"].clone(), r["proposed"].clone())).collect();
    assert_eq!(rows, [(json!("x:in2"), json!("Anna"))], "one row on a desk");
    assert_eq!(got["plan"], json!("Sunday"));
    assert!(f.fx.value("/ch/02/config/name").is_none(), "nothing sent by the preview");
    assert_eq!(s.push_names(&[json!({"key": "x:in2", "name": "Anna"})]), json!({"sent": 1, "problems": []}));
    wait_for("the desk has it", || f.fx.value("/ch/02/config/name") == Some(Arg::from("Anna"))).await;
    assert_eq!(s.push_names(&[json!({"key": "sq:in1", "name": "Vox"}), json!({"key": "sq:in2", "name": "Vox"}), json!(7)]), json!({"sent": 0, "problems": [NO_NAMES]}), "a problem is said once");
}

#[tokio::test(flavor = "multi_thread")]
async fn boards_show_the_desk() {
    let f = five().await;
    let s = std::sync::Arc::clone(f.r.service());
    let x = s.desk("x").unwrap();
    assert_eq!(s.control("x", "name", Some("in1"), &json!("Pastor Mic")), "");
    wait_for("the name", || x.mirror.strip("in1").unwrap().name.as_deref() == Some("Pastor Mic")).await;
    assert_eq!(s.control("x", "scene", None, &json!(9)), "");
    wait_for("the scene", || x.mirror.scene() == Some(9)).await;
    assert_eq!(s.control("x", "mute", Some("in2"), &json!(true)), "");
    wait_for("the mute", || x.mirror.strip("in2").unwrap().muted == Some(true)).await;
    let items = [
        json!({"id": "f", "type": "audio_mixers.faders", "props": {"desk": "x", "strips": "main1, in1-2"}}),
        json!({"id": "m", "type": "audio_mixers.mute", "props": {"desk": "x", "strip": "in2"}}),
        json!({"id": "s", "type": "audio_mixers.scene", "props": {"desk": "x", "scene": "9"}}),
        json!({"id": "wl", "type": "audio_mixers.wall", "props": {"desk": "x", "strips": "in1-2"}}),
        json!({"id": "mt", "type": "audio_mixers.meters", "props": {"desk": "x", "strips": "in1"}}),
        json!({"id": "mc", "type": "audio_mixers.mics", "props": {}}),
    ];
    wait_for("meters", || x.mirror.strip("in1").unwrap().meter.is_some()).await;
    let data = board::data(&s, &items);
    let ids: Vec<&str> = data["f"]["strips"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["main1", "in1", "in2"], "three strips");
    assert_eq!(data["f"]["strips"][1]["pos"], json!(0.75), "its position");
    assert_eq!(data["m"], json!({"lit": true}), "a muted button is lit");
    assert_eq!(data["s"], json!({"lit": true}), "the current scene is lit");
    assert!(data["wl"]["rows"][0]["text"].as_str().unwrap().contains("Pastor Mic"), "the wall lists channels: {}", data["wl"]);
    assert!(data["mt"]["rows"][0]["text"].as_str().unwrap().contains('▮'), "meters: {}", data["mt"]);
    assert!(s.mic_lines().iter().any(|l| l.contains("Pastor Mic")) && !data["mc"]["rows"].as_array().unwrap().is_empty(), "mic states");
    let gone = board::data(&s, &[json!({"id": "z", "type": "audio_mixers.faders", "props": {"desk": "nope", "strips": "in1"}})]);
    assert_eq!(gone["z"], json!({"lines": ["That desk is gone"], "rows": [{"text": "That desk is gone"}], "strips": []}), "a bank on a desk that is gone never shows another desk's");
    let gone_press = board::press(&s, &json!({"id": "z", "type": "audio_mixers.mute", "props": {"desk": "nope", "strip": "in2"}}), &Value::Null);
    assert!(gone_press.is_err(), "nor does a press reach another desk");
    let defs = board::definitions(&s);
    assert_eq!(defs.len(), 6);
    assert_eq!(defs[0]["fields"][0]["options"][0], json!(["av", "FOH"]), "the desk choice lists the desks");
    assert_eq!(s.wall_lines("x", &["main"])[0], "? Main              ?");

    // presses
    let press = |t: &str, props: Value, body: Value| board::press(&s, &json!({"id": "p", "type": t, "props": props}), &body);
    let (action, said) = press("audio_mixers.mute", json!({"desk": "x", "strip": "in2"}), Value::Null).unwrap();
    assert!(action == "audio_mixers.mute" && said.ends_with("(from a board)") && said.contains("unmuted"), "{said}");
    wait_for("the unmute", || x.mirror.strip("in2").unwrap().muted == Some(false)).await;
    assert_eq!(press("audio_mixers.scene", json!({"desk": "x", "scene": "4"}), Value::Null).unwrap().0, "audio_mixers.scene");
    wait_for("the recall", || x.mirror.scene() == Some(4)).await;
    let bank = json!({"desk": "x", "strips": "in1-2"});
    assert!(press("audio_mixers.faders", bank.clone(), json!({"strip": "in2", "mute": true})).is_ok());
    assert!(press("audio_mixers.faders", bank.clone(), json!({"strip": "in1", "pos": 0.0})).unwrap().1.contains("set "));
    assert_eq!(press("audio_mixers.faders", bank.clone(), json!({"strip": "in9", "pos": 0.5})), Err("That fader is not on this bank.".to_owned()));
    assert_eq!(press("audio_mixers.faders", bank, json!({"strip": "in1"})), Err("Move the fader or press its mute.".to_owned()));
    assert_eq!(press("audio_mixers.mute", json!({"desk": "x", "strip": "zz"}), Value::Null), Err("Set which channel this button mutes.".to_owned()));
    assert_eq!(press("audio_mixers.scene", json!({"desk": "x", "scene": "one"}), Value::Null), Err("Set the scene number for this button.".to_owned()));
    assert_eq!(press("audio_mixers.wall", json!({"desk": "x"}), Value::Null), Err("That button does nothing.".to_owned()));
    let _ = (&f.fah, &f.fya, &f.fsq);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_desk_that_goes_away() {
    let f = five().await;
    let s = std::sync::Arc::clone(f.r.service());
    let av = s.desk("av").unwrap();
    f.fah.close();
    wait_for("it says so", || !av.driver.connected()).await;
    assert_eq!(s.control("av", "mute", Some("in1"), &json!(true)), NOT_CONNECTED, "control refuses");
    let h = s.health();
    assert!(h.state == HealthState::Warn && h.detail.contains("FOH"), "health names it: {} {}", h.state as u8, h.detail);
    assert!(av.driver.error().contains("127.0.0.1"), "and says where: {}", av.driver.error());
    let _ = (&f.fya, &f.fsq, OFF_DB);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tcp_desk_switched_on_after_relay_is_read() {
    let (fah, fya, fsq) = (fakes::avantis().await, fakes::yamaha_cl().await, fakes::sq().await);
    for wire in [&fah, &fya.wire, &fsq.wire] {
        wire.switch_off().await;
    }
    let r = rig(json!({"desks": [desk("av", "FOH", "avantis", fah.port), desk("cl", "Monitors", "cl5", fya.wire.port), desk("sq", "Youth", "sq5", fsq.wire.port)]}));
    r.start().await;
    let s = r.service();
    let (av, cl, sq) = (s.desk("av").expect("desk"), s.desk("cl").expect("desk"), s.desk("sq").expect("desk"));
    wait_for("none is reached", || [&av, &cl, &sq].iter().all(|d| !d.driver.connected() && !d.driver.error().is_empty())).await;
    for wire in [&fah, &fya.wire, &fsq.wire] {
        wire.switch_on().await;
    }
    wait_for("the Avantis is read", || av.driver.connected() && av.mirror.strip("in1").is_some_and(|x| x.name.as_deref() == Some("Pastor"))).await;
    wait_for("the CL is read", || cl.mirror.strip("in1").is_some_and(|x| x.name.as_deref() == Some("Pastor") && x.db == Some(-10.0)) && cl.mirror.scene() == Some(3)).await;
    wait_for("the SQ is read", || sq.mirror.strip("in1").is_some_and(|x| x.muted == Some(true) && x.db.is_some())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tcp_desk_comes_back_on_the_same_port() {
    let names = fakes::avantis_names();
    let (fah, fya, fsq) = (fakes::avantis_desk(Arc::default(), Arc::clone(&names)).await, fakes::yamaha_cl().await, fakes::sq().await);
    let r = rig(json!({"desks": [desk("av", "FOH", "avantis", fah.port), desk("cl", "Monitors", "cl5", fya.wire.port), desk("sq", "Youth", "sq5", fsq.wire.port)]}));
    r.start().await;
    let s = r.service();
    let (av, cl, sq) = (s.desk("av").expect("desk"), s.desk("cl").expect("desk"), s.desk("sq").expect("desk"));
    wait_for("all are read", || {
        av.mirror.strip("in1").is_some_and(|x| x.name.is_some()) && cl.mirror.strip("in1").is_some_and(|x| x.db == Some(-10.0)) && sq.mirror.strip("in1").is_some_and(|x| x.muted == Some(true))
    })
    .await;
    for wire in [&fah, &fya.wire, &fsq.wire] {
        wire.switch_off().await;
    }
    wait_for("all are missed", || [&av, &cl, &sq].iter().all(|d| !d.driver.connected())).await;
    // Each is changed while it is away.
    lock(&names).insert((0, 0), b"Guest".to_vec());
    lock(&fya.state).params.insert(("MIXER:Current/InCh/Fader/Level".to_owned(), 0, 0), "-500".to_owned());
    lock(&fsq.values).insert((0, 0), (0, 0));
    for wire in [&fah, &fya.wire, &fsq.wire] {
        wire.switch_on().await;
    }
    wait_for("the Avantis is back and read again", || av.driver.connected() && av.mirror.strip("in1").is_some_and(|x| x.name.as_deref() == Some("Guest"))).await;
    wait_for("the CL is back and read again", || cl.driver.connected() && cl.mirror.strip("in1").is_some_and(|x| x.db == Some(-5.0))).await;
    wait_for("the SQ is back and read again", || sq.driver.connected() && sq.mirror.strip("in1").is_some_and(|x| x.muted == Some(false))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_silent_yamaha_or_udp_desk_is_missed_and_read_again() {
    let fya = fakes::yamaha_cl().await;
    let (fx, fw) = (Osc::start(false).await, Osc::start(true).await);
    fx.set("/ch/01/config/name", Arg::from("Lead"));
    // What Relay asks a WING to see that it is there.
    fw.set("/$ctl/lib/$actidx", Arg::Int(2));
    fw.set("/ch/1/name", Arg::from("Choir"));
    let waits = Tuning { keepalive: Duration::from_millis(100), lost: Duration::from_secs(1), ..tuning() };
    let r = rig_with(json!({"desks": [desk("cl", "Monitors", "cl5", fya.wire.port), desk("x", "Chapel", "x32", fx.port), desk("w", "Hall", "wing", fw.port)]}), waits);
    r.start().await;
    let s = r.service();
    let (cl, x, w) = (s.desk("cl").expect("desk"), s.desk("x").expect("desk"), s.desk("w").expect("desk"));
    let named = |d: &relay_module_audio_mixers::service::Desk, name: &str| d.mirror.strip("in1").is_some_and(|i| i.name.as_deref() == Some(name));
    wait_for("the CL is read", || named(&cl, "Pastor")).await;
    wait_for("the X32 is read", || named(&x, "Lead")).await;
    wait_for("the WING is read", || named(&w, "Choir")).await;
    // An X32 forgets who asked after about ten seconds, so the ask is repeated.
    wait_for("the X32's subscription is renewed", || fx.times_heard("/xremote") >= 3).await;
    fya.wire.go_silent();
    fx.power(false);
    fw.power(false);
    wait_for("the CL is missed", || !cl.driver.connected()).await;
    wait_for("the X32 and the WING are missed", || !x.driver.connected() && !w.driver.connected()).await;
    for desk in ["cl", "x", "w"] {
        assert_eq!(s.control(desk, "mute", Some("in1"), &json!(true)), NOT_CONNECTED, "{desk}: a mute does not look done");
    }
    // Back on the same port, with something changed meanwhile.
    fya.wire.switch_off().await;
    lock(&fya.state).params.insert(("MIXER:Current/InCh/Label/Name".to_owned(), 0, 0), "\"Guest\"".to_owned());
    fya.wire.switch_on().await;
    fx.set("/ch/01/config/name", Arg::from("Alto"));
    fw.set("/ch/1/name", Arg::from("Band"));
    fx.power(true);
    fw.power(true);
    wait_for("the CL is read again", || cl.driver.connected() && named(&cl, "Guest")).await;
    wait_for("the X32 and the WING are read again", || x.driver.connected() && w.driver.connected() && named(&x, "Alto") && named(&w, "Band")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_udp_desk_keeps_telling_relay_only_while_relay_keeps_asking() {
    let fx = Osc::start(false).await;
    let fw = Osc::start(true).await;
    fw.set("/$ctl/lib/$actidx", Arg::Int(2));
    for (address, value) in [("/ch/1/name", Arg::from("Choir")), ("/ch/1/mute", Arg::Int(0))] {
        fw.set(address, value);
    }
    fx.set("/ch/01/config/name", Arg::from("Lead"));
    // Both desks forget in well under the time this test takes, and Relay asks far more often than that.
    let forgets = Duration::from_millis(600);
    fx.forgets_after(forgets);
    fw.forgets_after(forgets);
    let waits = Tuning { keepalive: Duration::from_millis(100), ..tuning() };
    let r = rig_with(json!({"desks": [desk("x", "Chapel", "x32", fx.port), desk("w", "Hall", "wing", fw.port)]}), waits);
    r.start().await;
    let s = r.service();
    let (x, w) = (s.desk("x").expect("desk"), s.desk("w").expect("desk"));
    let muted = |d: &relay_module_audio_mixers::service::Desk, muted: bool| d.mirror.strip("in1").is_some_and(|i| i.muted == Some(muted));
    wait_for("both are read", || x.driver.connected() && w.driver.connected()).await;
    // A dozen asks, 100 ms apart, are twice as long as a desk remembers one.
    wait_for("both have been asked a dozen times", || fx.times_heard("/xremote") >= 12 && fw.times_heard("/*S") >= 12).await;
    assert!(fx.subscribed().is_some() && fw.subscribed().is_some(), "renewed, so not forgotten");
    // A datagram may be lost (a loaded Windows runner drops them): the desks say it again until it is heard.
    let heard = || muted(&x, true) && muted(&w, true);
    for _ in 0..25 {
        fx.say("/ch/01/mix/on", &[Arg::Int(0)]).await;
        fw.say("/ch/1/mute", &[Arg::Int(1)]).await;
        if tokio::time::timeout(std::time::Duration::from_millis(200), wait_for("a first hearing", heard)).await.is_ok() {
            break;
        }
    }
    wait_for("a change the desks push arrives", heard).await;
    // Relay stops asking: the desks forget it and have nobody to tell.
    r.module.stop().await;
    wait_for("both forget Relay", || fx.subscribed().is_none() && fw.subscribed().is_none()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_off_leaves_nothing_running() {
    let f = five().await;
    assert_eq!(f.fah.connections(), 1);
    assert!(f.r.host.using::<GearFeed>(GEAR_AUDIO_MIXERS).is_some());
    assert!(f.r.host.using::<PatchList>(&format!("{PATCH_PREFIX}audio_mixers")).is_some());
    use relay_core::Module;
    assert!(f.r.host.using::<relay_core::caps::TraceSource>("trace.audio_mixers").is_some(), "the signal path's hops");
    // Only `stop`: the switch never calls `detach`.
    f.r.module.stop().await;
    assert!(f.r.host.using::<relay_core::caps::TraceSource>("trace.audio_mixers").is_none(), "go when it is off");
    wait_for("the desk's connection closes", || f.fah.connections() == 0 && f.fya.wire.connections() == 0 && f.fsq.wire.connections() == 0).await;
    assert!(f.r.host.using::<GearFeed>(GEAR_AUDIO_MIXERS).is_none(), "its feed is withdrawn");
    assert!(f.r.host.using::<PatchList>(&format!("{PATCH_PREFIX}audio_mixers")).is_none());
    assert!(f.r.routes.providers.lock().unwrap().is_empty(), "and its routes");
    assert!(f.r.service().desks().is_empty(), "no desk is held");
    assert_eq!(f.r.module.health().state, HealthState::Idle);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_touch_panel_sees_the_wall_the_mics_and_the_status_list() {
    let fah = fakes::avantis().await;
    let r = rig(json!({"desks": [desk("av", "FOH", "avantis", fah.port)]}));
    r.start().await;
    let s = r.service();
    let av = s.desk("av").expect("desk");
    wait_for("names are asked for and read", || av.mirror.strip("in1").is_some_and(|x| x.name.as_deref() == Some("Pastor"))).await;

    let offered = panel::offers(s);
    assert_eq!(offered["desks"][0]["name"], json!("FOH"));
    let id = offered["desks"][0]["ref"].as_str().unwrap().to_owned();
    assert_eq!(id.len(), 16);
    assert_eq!(offered["desks"][0]["pages"], json!(4), "64 inputs, sixteen a page");
    assert_eq!(offered["status"]["mics"][0], json!({"name": "Pastor", "muted": null}), "a mute not heard is unknown");

    let wall = panel::wall(s, &id, 9, panel::Fit::Panel);
    assert_eq!((wall["page"].clone(), wall["pages"].clone()), (json!(4), json!(4)), "a page past the end is the last");
    assert_eq!(wall["strips"].as_array().map(Vec::len), Some(16));
    assert_eq!(panel::wall(s, &id, 1, panel::Fit::Panel)["strips"][0]["name"], json!("Pastor"));
    assert_eq!(panel::wall(s, "0000000000000000", 1, panel::Fit::Panel)["gone"], json!(true));
    let whole = panel::wall(s, &id, 1, panel::Fit::Whole);
    assert_eq!((whole["pages"].clone(), whole["strips"].as_array().map(Vec::len)), (json!(1), Some(64)), "the signage app scrolls through every input");

    let tiles = panel::micboard(s, panel::Fit::Panel).await;
    assert_eq!(tiles["tiles"][0]["who"], json!("Pastor"), "with no plan, the desk's names");

    let query = [("view", "wall"), ("desk", id.as_str())].map(|(k, v)| (k.to_owned(), v.to_owned())).into_iter().collect();
    let stream = r.module.stream("desk", &query, &HeaderMap::default()).expect("the stream");
    let frame = stream.into_body().frame().await.expect("open").expect("frame").into_data().expect("data");
    assert!(String::from_utf8_lossy(&frame).starts_with("data: {\"type\":\"desk\",\"view\":\"wall\""));
    assert!(r.module.stream("other", &query, &HeaderMap::default()).is_none());
    let mut remote = HeaderMap::default();
    remote.insert("cf-connecting-ip", "203.0.113.9".parse().expect("a header"));
    assert_eq!(r.module.stream("desk", &query, &remote).expect("a refusal").status().as_u16(), 403, "not through remote access");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_udp_desk_switched_on_after_relay_is_read() {
    // Ports nothing is on yet: the desks' own, once they are switched on.
    let ports: Vec<u16> = {
        let held = (Osc::start(false).await, Osc::start(true).await);
        vec![held.0.port, held.1.port]
    };
    let r = rig(json!({"desks": [desk("x", "Chapel", "x32", ports[0]), desk("w", "Hall", "wing", ports[1])]}));
    r.start().await;
    let s = r.service();
    let (x, w) = (s.desk("x").expect("desk"), s.desk("w").expect("desk"));
    wait_for("nothing answers", || x.driver.error().contains("No answer")).await;
    let fx = Osc::start_on(ports[0], false).await;
    fx.set("/ch/01/config/name", Arg::from("Lead"));
    fx.set("/ch/01/mix/on", Arg::Int(0));
    let fw = Osc::start_on(ports[1], true).await;
    fw.set("/$ctl/lib/$actidx", Arg::Int(2));
    fw.set("/ch/1/name", Arg::from("Choir"));
    wait_for("the X32's strips fill", || x.mirror.strip("in1").is_some_and(|i| i.name.as_deref() == Some("Lead") && i.muted == Some(true))).await;
    wait_for("and the WING's", || w.mirror.strip("in1").is_some_and(|i| i.name.as_deref() == Some("Choir"))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tcp_desk_that_stops_answering_is_not_connected() {
    let (fah, fsq) = (fakes::avantis().await, fakes::sq().await);
    let waits = Tuning { keepalive: Duration::from_millis(100), lost: Duration::from_secs(1), ..tuning() };
    let r = rig_with(json!({"desks": [desk("av", "FOH", "avantis", fah.port), desk("sq", "Youth", "sq5", fsq.wire.port)]}), waits);
    r.start().await;
    let s = r.service();
    let (av, sq) = (s.desk("av").expect("desk"), s.desk("sq").expect("desk"));
    wait_for("both are read", || av.mirror.strip("in1").is_some_and(|x| x.name.is_some()) && sq.mirror.strip("in1").is_some_and(|x| x.muted == Some(true))).await;
    fah.go_silent();
    fsq.wire.go_silent();
    wait_for("the Avantis is missed", || !av.driver.connected()).await;
    wait_for("the SQ is missed", || !sq.driver.connected()).await;
    assert_eq!(s.control("sq", "mute", Some("in1"), &json!(false)), NOT_CONNECTED, "a mute does not look done");
}

/// One thread for Relay and the desks, so that blocking it holds up everything, as a computer too busy to run Relay does (#1211).
#[tokio::test]
async fn a_desk_is_not_called_lost_because_relay_was_held_up() {
    let (fah, fya, fsq) = (fakes::avantis().await, fakes::yamaha_cl().await, fakes::sq().await);
    let (fx, fw) = (Osc::start(false).await, Osc::start(true).await);
    fx.set("/ch/01/config/name", Arg::from("Lead"));
    fw.set("/$ctl/lib/$actidx", Arg::Int(2));
    fw.set("/ch/1/name", Arg::from("Choir"));
    let waits = Tuning { keepalive: Duration::from_millis(100), lost: Duration::from_secs(1), ..tuning() };
    let r = rig_with(
        json!({"desks": [desk("av", "FOH", "avantis", fah.port), desk("cl", "Monitors", "cl5", fya.wire.port), desk("sq", "Youth", "sq5", fsq.wire.port),
            desk("x", "Chapel", "x32", fx.port), desk("w", "Hall", "wing", fw.port)]}),
        waits,
    );
    r.start().await;
    let desks: Vec<_> = ["av", "cl", "sq", "x", "w"].into_iter().map(|id| (id, r.service().desk(id).expect("desk"))).collect();
    wait_for("every desk is read", || desks.iter().all(|(_, d)| d.driver.connected() && d.mirror.strip("in1").is_some_and(|i| i.name.is_some() || i.muted.is_some()))).await;
    // Twice, so that the second finds asks already counted.
    for _ in 0..2 {
        std::thread::sleep(Duration::from_millis(1500)); // allow-sleep: holds up the one thread, longer than a silent desk is given
        let heard = (fah.heard().len(), fya.wire.heard().len(), fsq.wire.heard().len(), fx.times_heard("/xremote"), fw.times_heard("/*S"));
        wait_for("every desk is asked again", || {
            for (id, d) in &desks {
                assert!(d.driver.connected(), "{id} is not lost: Relay had not asked it anything");
            }
            fah.heard().len() > heard.0 && fya.wire.heard().len() > heard.1 && fsq.wire.heard().len() > heard.2 && fx.times_heard("/xremote") > heard.3 + 2 && fw.times_heard("/*S") > heard.4 + 2
        })
        .await;
        // What was missed meanwhile is read: a UDP desk is asked for everything again after a gap.
        fx.set("/ch/01/config/name", Arg::from("Alto"));
        std::thread::sleep(Duration::from_millis(400)); // allow-sleep: a gap longer than two asks
        wait_for("the X32 is read again", || desks[3].1.mirror.strip("in1").is_some_and(|i| i.name.as_deref() == Some("Alto"))).await;
        fx.set("/ch/01/config/name", Arg::from("Lead"));
    }
}

#[test]
fn what_a_desk_said_before_an_outage_is_unknown_after_it() {
    let m = Mirror::new(model("avantis").unwrap());
    m.link(true);
    m.set_name("in1", "Pastor");
    m.set_muted("in1", false);
    m.set_db("in1", -10.0);
    m.set_send("in1", 1, Some(true), Some(0.0));
    m.set_scene(Some(5), None);
    m.link(false);
    m.link(true);
    let s = m.strip("in1").unwrap();
    assert_eq!((s.muted, s.db, s.sends.len(), m.scene()), (None, None, 0, None));
    assert_eq!(s.name.as_deref(), Some("Pastor"), "names are asked for again and kept meanwhile");
}

#[tokio::test(flavor = "multi_thread")]
async fn mic_states_are_not_shown_for_a_desk_that_is_gone() {
    let fah = fakes::avantis().await;
    let r = rig(json!({"desks": [desk("av", "FOH", "avantis", fah.port)]}));
    r.start().await;
    let s = r.service();
    let av = s.desk("av").expect("desk");
    wait_for("names are read", || av.mirror.strip("in1").is_some_and(|x| x.name.is_some())).await;
    av.mirror.set_muted("in1", false);
    assert!(s.mic_lines().iter().any(|l| l.contains("Pastor") && l.ends_with("live")));
    fah.close();
    wait_for("it is gone", || !av.driver.connected()).await;
    assert_eq!(s.mic_lines(), ["FOH: not connected"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_difference_nobody_was_told_is_told_later() {
    let fah = fakes::avantis().await;
    let r = rig(json!({"desks": [desk("av", "FOH", "avantis", fah.port)]}));
    r.start().await;
    let s = std::sync::Arc::clone(r.service());
    let av = s.desk("av").expect("desk");
    wait_for("names are read", || av.mirror.strip("in1").is_some_and(|x| x.name.is_some())).await;
    s.save_baseline("av").expect("a baseline");
    s.save(&json!({"watchdog": {"on": true, "user_id": 7, "names": true}})).expect("saved");
    av.mirror.set_name("in1", "Changed");
    assert!(s.watch().await.is_empty(), "the crew is off");
    r.crew_on();
    // The module's own pass may tell it first.
    s.watch().await;
    wait_for("it is told", || !lock(&r.notified).is_empty()).await;
    s.watch().await;
    assert_eq!(lock(&r.notified).len(), 1, "once");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recall_from_relay_takes_its_baseline_from_the_new_names() {
    let fah = fakes::avantis().await;
    let waits = Tuning { keepalive: Duration::from_millis(200), relay_grace: Duration::from_millis(1500), ..tuning() };
    let r = rig_with(json!({"desks": [desk("av", "FOH", "avantis", fah.port)]}), waits);
    r.start().await;
    r.crew_on();
    let s = std::sync::Arc::clone(r.service());
    let av = s.desk("av").expect("desk");
    wait_for("names are read", || av.mirror.strip("in1").is_some_and(|x| x.name.as_deref() == Some("Pastor"))).await;
    s.save_baseline("av").expect("a baseline");
    s.save(&json!({"watchdog": {"on": true, "user_id": 7, "names": true, "scene": true}})).expect("saved");
    assert_eq!(s.control("av", "scene", None, &json!(7)), "");
    wait_for("the new names are read and saved", || s.baseline("av").is_some_and(|b| b["names"]["in1"] == json!("Speaker"))).await;
    s.watch().await;
    assert!(lock(&r.notified).is_empty(), "nobody is paged about Relay's own recall");
}

#[tokio::test(flavor = "multi_thread")]
async fn automation_hears_a_scene_recall_but_not_where_the_desk_already_was() {
    let fah = fakes::avantis().await;
    let slow = Tuning { watch_settle: Duration::from_secs(60), ..tuning() };
    let r = rig_with(json!({"desks": [desk("av", "FOH", "avantis", fah.port)]}), slow);
    let heard = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&heard);
    r.host.listen("test", relay_core::automation::EVENT, Arc::new(move |said: &str| lock(&sink).push(said.to_owned())));
    r.start().await;
    let av = r.service().desk("av").expect("desk");
    wait_for("it connects", || av.driver.connected()).await;
    fah.push(&[0xB0, 0x00, 0x00, 0xC0, 0x04]);
    wait_for("the scene it was on", || av.mirror.scene() == Some(5)).await;
    fah.push(&[0xB0, 0x00, 0x00, 0xC0, 0x06]);
    wait_for("the recall is told", || !lock(&heard).is_empty()).await;
    let said: Vec<Value> = lock(&heard).iter().filter_map(|s| serde_json::from_str(s).ok()).collect();
    assert_eq!(said, [json!({"kind": "audio_mixers.scene", "value": "FOH=7"})]);
    let trigger = r.host.using::<relay_core::automation::Trigger>("automation.trigger.audio_mixers.scene").expect("offered while on");
    assert!((trigger.values)().contains(&"FOH=7".to_owned()));
}

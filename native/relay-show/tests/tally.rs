#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The shared tally (`tests/test_tally.py` ported): publishing from more than one source, merging, clearing, and the stream's message.

use quickcheck::quickcheck;
use relay_show::tally::{valid_source, Tally, MAX_CAMERAS, NAME_MAX};
use serde_json::{json, Value};

fn cam(n: i64, name: &str, program: bool, preview: bool) -> Value {
    json!({"n": n, "name": name, "program": program, "preview": preview})
}

fn shown(t: &Tally) -> Vec<(i64, String, bool, bool)> {
    t.cameras().iter().map(|c| (c["n"].as_i64().unwrap(), c["name"].as_str().unwrap().to_owned(), c["program"] == json!(true), c["preview"] == json!(true))).collect()
}

#[test]
fn publishing() {
    let t = Tally::new();
    assert_eq!((t.cameras(), t.payload(0.0)["active"].clone()), (vec![], json!(false)));
    t.publish("atem", &[cam(2, "Pastor", false, true), cam(1, "Wide", true, false)]);
    assert_eq!(t.cameras().iter().map(|c| c["n"].as_i64().unwrap()).collect::<Vec<_>>(), vec![1, 2], "sorted by number");
    let p = t.payload(12.5);
    assert_eq!((p["live"].clone(), p["next"].clone(), p["active"].clone(), p["type"].clone(), p["server_time"].clone()), (json!([1]), json!([2]), json!(true), json!("tally"), json!(12.5)));
    t.publish("x", &[cam(5, "", false, false)]);
    assert!(shown(&t).contains(&(5, "Camera 5".into(), false, false)), "an unnamed camera is named by its number");
    t.clear("x");
    t.publish("atem", &[cam(0, "", false, false), cam(1000, "", false, false), json!({"n": true}), json!({"n": "1"}), json!({"n": 1.5}), json!("junk"), json!(null), cam(3, "  A   B  ", false, false)]);
    assert_eq!(shown(&t), vec![(3, "A B".into(), false, false)], "unusable cameras are dropped and names tidied");
    t.publish("atem", &[cam(1, "Wide", true, false), cam(1, "Again", false, true)]);
    assert_eq!(shown(&t), vec![(1, "Wide".into(), true, false)], "the first of a repeated number wins");
    t.publish("Bad Id!", &[cam(9, "", false, false)]);
    assert_eq!(t.cameras().len(), 1, "a source that is not a module id is ignored");
    let many: Vec<Value> = (1..200).map(|n| cam(n, &format!("C{n}"), false, false)).collect();
    t.publish("atem", &many);
    assert_eq!(t.cameras().len(), MAX_CAMERAS);
    t.publish("atem", &[cam(1, &"x".repeat(100), false, false)]);
    assert_eq!(t.cameras()[0]["name"].as_str().unwrap().chars().count(), NAME_MAX, "a name is cut");
    t.publish("atem", &[json!({"n": 4, "name": 7, "program": 1, "preview": "yes"})]);
    assert_eq!(shown(&t), vec![(4, "Camera 4".into(), false, false)], "only true is on");
}

#[test]
fn two_sources() {
    let t = Tally::new();
    t.publish("atem", &[cam(1, "Wide", true, false), cam(2, "Pastor", false, false)]);
    t.publish("tally_arbiter", &[cam(1, "Other name", false, false), cam(2, "Pastor", false, true), cam(3, "Choir", false, true)]);
    assert_eq!(shown(&t), vec![(1, "Wide".into(), true, false), (2, "Pastor".into(), false, true), (3, "Choir".into(), false, true)], "merged, the first name wins");
    t.clear("atem");
    assert_eq!(shown(&t).iter().map(|c| (c.0, c.2)).collect::<Vec<_>>(), vec![(1, false), (2, false), (3, false)], "clearing one source leaves the other");
    let v = t.version();
    t.clear("atem");
    assert_eq!(t.version(), v, "clearing what is not there changes nothing");
    t.publish("tally_arbiter", &t.cameras());
    assert_eq!(t.version(), v, "publishing the same thing changes nothing");
    t.reset();
    assert!(t.version() > v);
    assert_eq!(t.cameras(), Vec::<Value>::new());
}

#[test]
fn source_ids() {
    assert!(valid_source("tally_arbiter") && valid_source("a") && valid_source(&format!("a{}", "b".repeat(31))));
    assert!(!valid_source("") && !valid_source("1a") && !valid_source("A") && !valid_source("a b") && !valid_source(&"a".repeat(33)));
}

quickcheck! {
    /// Whatever modules publish, what a screen reads is numbered, bounded and in order.
    fn what_screens_read_is_bounded(ns: Vec<i64>, names: Vec<String>) -> bool {
        let t = Tally::new();
        let cams: Vec<Value> = ns.iter().enumerate().map(|(i, n)| cam(*n, names.get(i).map_or("", String::as_str), i % 2 == 0, i % 3 == 0)).collect();
        t.publish("atem", &cams);
        let out = t.cameras();
        let numbers: Vec<i64> = out.iter().map(|c| c["n"].as_i64().unwrap()).collect();
        out.len() <= MAX_CAMERAS && numbers.windows(2).all(|w| w[0] < w[1]) && numbers.iter().all(|n| (1..=999).contains(n))
            && out.iter().all(|c| { let l = c["name"].as_str().unwrap().chars().count(); (1..=NAME_MAX.max("Camera 999".len())).contains(&l) })
    }
}

#[test]
fn a_linked_camera_shows_its_channels_name() {
    let t = Tally::new();
    let linked = |link: Value| json!({"n": 1, "name": "SDI 1", "program": false, "preview": false, "channel": link});
    for bad in [json!("channel:relay:x"), json!("gear:relay:1"), json!(5), json!(null)] {
        t.publish("atem", &[linked(bad.clone())]);
        assert!(t.cameras()[0].get("channel").is_none() && !t.linked(), "{bad} is not a channel ref");
    }
    t.publish("atem", &[linked(json!("channel:relay:5"))]);
    assert!(t.linked());
    assert_eq!(shown(&t)[0].1, "SDI 1", "a channel nobody has named leaves the source's name");
    let names = |name: &str| std::collections::HashMap::from([("channel:relay:5".to_owned(), name.to_owned())]);
    let v = t.version();
    t.set_names(names("Booth"));
    assert!(t.version() > v, "a screen hears of a new name");
    assert_eq!((shown(&t)[0].1.as_str(), t.payload(0.0)["cameras"][0]["channel"].clone()), ("Booth", json!("channel:relay:5")));
    let v = t.version();
    t.set_names(names("Booth"));
    assert_eq!(t.version(), v, "the same names change nothing");
    t.set_names(names(&"x".repeat(100)));
    assert_eq!(shown(&t)[0].1.chars().count(), NAME_MAX);
    t.set_names(names(""));
    assert_eq!(shown(&t)[0].1, "SDI 1");
    // The first source names the number; the link comes from whichever source has one.
    t.set_names(names("Booth"));
    t.publish("a_first", &[cam(1, "Plain", true, false)]);
    assert_eq!(shown(&t), vec![(1, "Booth".into(), true, false)]);
    t.publish("a_first", &[json!({"n": 1, "channel": "channel:relay:9"})]);
    assert_eq!(t.cameras()[0]["channel"], json!("channel:relay:9"), "the first link wins");
}

quickcheck! {
    /// A camera keeps a link exactly when it is a channel ref.
    fn only_a_channel_ref_is_kept(link: String, id: u32) -> bool {
        let good = format!("channel:relay:{id}");
        [link, good].iter().all(|l| {
            let kept = relay_show::tally::clean_camera(&json!({"n": 1, "channel": l})).and_then(|c| c.get("channel").cloned());
            kept == relay_core::caps::channel_id(l).map(|_| json!(l))
        })
    }
}

#[test]
fn every_change_moves_the_version_on() {
    let t = Tally::new();
    let mut last = t.version();
    for step in 0..3 {
        t.publish("atem", &[cam(step + 1, "A", false, false)]);
        assert!(t.version() > last, "publish {step}");
        last = t.version();
        t.clear("atem");
        assert!(t.version() > last, "clear {step}");
        last = t.version();
    }
}

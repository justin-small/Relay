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

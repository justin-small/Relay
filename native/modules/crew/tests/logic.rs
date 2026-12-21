//! The pure parts of Crew, checked against what Python's `difflib`, `people.similarity`, `checkin` and `devices` answer for the same input.

use std::collections::BTreeSet;

use relay_module_crew::checkin::{distance_m, inside, is_lan};
use relay_module_crew::devices::{clean_hostname, clean_mac};
use relay_module_crew::people::{best_match, clean_role, similarity, Person};
use relay_module_crew::settings::{clean, clean_geofence, clean_hosts};
use relay_module_crew::similar::ratio;
use serde_json::{json, Value};

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn the_ratio_is_what_difflib_gives() {
    // Values from `difflib.SequenceMatcher(None, a, b).ratio()`.
    for (a, b, want) in [
        ("michael", "mike", 0.545_454_545_455),
        ("smith", "smyth", 0.8),
        ("jonathan", "johnathan", 0.941_176_470_588),
        ("abcd", "bcde", 0.75),
        ("kitten", "sitting", 0.615_384_615_385),
        ("o brien", "obrien", 0.923_076_923_077),
        ("anderson", "andersen", 0.875),
        ("garcia", "garcea", 0.833_333_333_333),
        ("xyz", "abc", 0.0),
        ("aaaa", "aa", 0.666_666_666_667),
    ] {
        assert!((ratio(a, b) - want).abs() < 1e-9, "{a} / {b}: {} is not {want}", ratio(a, b));
    }
    assert!(close(ratio("", ""), 1.0));
}

#[test]
fn a_name_scores_what_python_scored_it() {
    for (a, b, want) in [
        ("Mike Smith", "Michael Smith", 0.95),
        ("Jon Doe", "Jonathan Doe", 0.545_454_545_454_545_4),
        ("Sarah O'Brien", "Sara OBrien", 0.888_888_888_888_888_8),
        ("Madonna", "Madonna", 1.0),
        ("Ann Lee", "Anne Leigh", 0.5),
        ("José Núñez", "Jose Nunez", 1.0),
        ("Bob Jones", "Robert Jones", 0.95),
        ("Pat Kim", "Patrick Kim", 0.6),
    ] {
        assert!(close(similarity(a, b), want), "{a} / {b}: {} is not {want}", similarity(a, b));
    }
    assert_eq!(similarity("", "Anyone Here"), 0.0);
}

fn person(id: &str, name: &str) -> Person {
    Person { id: id.into(), name: name.into() }
}

#[test]
fn only_one_clear_untaken_person_is_a_match() {
    let people = vec![person("1", "Michael Smith"), person("2", "Dana Park")];
    assert_eq!(best_match("Mike Smith", &people, &BTreeSet::new()).map(|p| p.id.as_str()), Some("1"));
    assert!(best_match("Mike Smith", &people, &BTreeSet::from(["1".to_owned()])).is_none(), "a person another account holds is not matched again");
    assert!(best_match("Zed Quill", &people, &BTreeSet::new()).is_none(), "nobody is close");
    let twins = vec![person("1", "Michael Smith"), person("2", "Michael Smyth")];
    assert!(best_match("Michael Smith", &twins, &BTreeSet::new()).is_some(), "an exact name clearly beats a near one");
    assert_eq!(best_match("Michael Smit", &twins, &BTreeSet::new()).map(|p| p.id.as_str()), Some("1"), "0.889 against 0.667 is clear");
    let tied = vec![person("1", "Michael Smith"), person("2", "Michael Smitt")];
    assert!(best_match("Michael Smit", &tied, &BTreeSet::new()).is_none(), "two people as close as each other are not guessed between");
    let twice = vec![person("1", "Michael Smith"), person("1", "Mike Smith")];
    assert!(best_match("Michael Smith", &twice, &BTreeSet::new()).is_some(), "one person listed twice is one person");
}

#[test]
fn a_role_is_one_short_line() {
    assert_eq!(clean_role(None).unwrap(), "");
    assert_eq!(clean_role(Some("  Camera   1 ")).unwrap(), "Camera 1");
    assert_eq!(clean_role(Some("a\nb")).unwrap_err(), "A role is one line of text.");
    assert_eq!(clean_role(Some(&"x".repeat(41))).unwrap_err(), "A role is at most 40 characters.");
    assert!(clean_role(Some(&"x".repeat(40))).is_ok());
}

#[test]
fn settings_are_cleaned_as_python_cleans_them() {
    let c = clean(&json!({}));
    assert_eq!(c, json!({"name": "Relay crew", "show_plan": true, "geofence": null, "join_port": 8095, "remote_app": "off", "chat_words": [],
        "embed_hosts": ["youtube-nocookie.com", "youtube.com", "docs.google.com", "drive.google.com", "player.vimeo.com"]}));
    let c = clean(&json!({"name": "  Sunday   Crew  with a very long name indeed ", "show_plan": false, "join_port": "9000", "geofence": {"lat": 1.0, "lon": 200.0}}));
    assert_eq!(c["name"], "Sunday Crew with a very ", "squeezed and cut to 24 characters (it can end in a space, as in Python)");
    assert_eq!((c["show_plan"].clone(), c["join_port"].clone(), c["geofence"].clone()), (json!(false), json!(9000), Value::Null), "a hand edit that makes no sense is no geofence");
    assert_eq!(clean(&json!({"join_port": 80}))["join_port"], 8095, "a port below 1024 is the default");
    assert_eq!(clean(&json!({"join_port": 70000}))["join_port"], 8095);
    assert_eq!(clean(&json!({"join_port": true}))["join_port"], 8095);
    assert_eq!(clean(&json!({"show_plan": 0}))["show_plan"], true, "only false turns the plan off");
    assert_eq!(clean(&c)["name"], "Sunday Crew with a very", "a name cut mid-space loses it the second time, as in Python");
    let once = clean(&json!({"name": "Sunday Crew"}));
    assert_eq!(clean(&once), once, "a name that fits is not changed by cleaning again");
}

#[test]
fn the_embed_list_keeps_only_real_lowercase_hosts() {
    assert_eq!(clean_hosts(&json!(["YouTube.com.", "evil", "a b.com", "youtube.com", 5, "x.y", "ok-host.example.org"])), ["youtube.com", "ok-host.example.org"]);
    assert_eq!(clean_hosts(&json!("nope")).len(), 5, "not a list is the default list");
    assert!(clean_hosts(&json!([])).is_empty(), "an empty list allows nothing");
    let many: Vec<String> = (0..80).map(|i| format!("h{i}.example.com")).collect();
    assert_eq!(clean_hosts(&json!(many)).len(), 50);
}

#[test]
fn a_church_position_is_checked_before_it_is_kept() {
    assert_eq!(clean_geofence(&json!({"lat": 40.0, "lon": -75.0})).unwrap(), Some(json!({"lat": 40.0, "lon": -75.0, "radius_m": 150})));
    assert_eq!(clean_geofence(&json!(null)).unwrap(), None);
    assert_eq!(clean_geofence(&json!({})).unwrap(), None);
    assert_eq!(clean_geofence(&json!({"lat": null, "lon": null})).unwrap(), None);
    assert_eq!(clean_geofence(&json!("here")).unwrap_err(), "Give the church's latitude, longitude and radius.");
    assert_eq!(clean_geofence(&json!({"lat": 40.0})).unwrap_err(), "Latitude, longitude and radius are numbers.");
    assert_eq!(clean_geofence(&json!({"lat": true, "lon": 1})).unwrap_err(), "Latitude, longitude and radius are numbers.");
    assert_eq!(clean_geofence(&json!({"lat": 91, "lon": 1})).unwrap_err(), "That latitude or longitude is not on the map.");
    assert_eq!(clean_geofence(&json!({"lat": 1, "lon": 1, "radius_m": 10})).unwrap_err(), "The radius is 20 to 5000 metres.");
    assert_eq!(clean_geofence(&json!({"lat": 40.123_456_789, "lon": -75.0, "radius_m": 99.9})).unwrap().unwrap(), json!({"lat": 40.123_457, "lon": -75.0, "radius_m": 99}));
}

#[test]
fn only_a_private_address_is_the_church_network() {
    for yes in ["10.0.0.9", "192.168.1.20", "172.16.5.5", "169.254.1.1", "fd00::1", "fe80::1", "::ffff:192.168.1.5"] {
        assert!(is_lan(yes), "{yes}");
    }
    for no in ["127.0.0.1", "::1", "0.0.0.0", "8.8.8.8", "2001:db8::1", "", "not an address", "::ffff:127.0.0.1"] {
        assert!(!is_lan(no), "{no}");
    }
}

#[test]
fn a_position_counts_only_when_close_and_well_placed() {
    let fence = json!({"lat": 40.0, "lon": -75.0, "radius_m": 150});
    assert!((distance_m(40.0, -75.0, 40.001, -75.0) - 111.19).abs() < 0.1, "a thousandth of a degree north is about 111 m");
    assert!(inside(&fence, &json!(40.001), &json!(-75.0), &json!(20)));
    assert!(!inside(&fence, &json!(40.002), &json!(-75.0), &json!(20)), "222 m away is outside 150 m");
    assert!(!inside(&fence, &json!(40.0), &json!(-75.0), &json!(151)), "a phone that cannot place itself is not believed");
    assert!(inside(&fence, &json!(40.0), &json!(-75.0), &json!(150)));
    assert!(!inside(&fence, &json!(40.0), &json!(-75.0), &json!(-1)));
    assert!(!inside(&fence, &json!("40"), &json!(-75.0), &json!(5)), "text is not a position");
    assert!(!inside(&fence, &json!(true), &json!(-75.0), &json!(5)));
    assert!(!inside(&fence, &json!(91), &json!(0), &json!(5)));
    assert!(!inside(&json!(null), &json!(40.0), &json!(-75.0), &json!(5)), "no church position, no check-in from outside");
}

#[test]
fn a_device_is_a_mac_address_or_a_host_name() {
    assert_eq!(clean_mac(&json!("3C-22-FB-5E-90-40")), "3c:22:fb:5e:90:40");
    assert_eq!(clean_mac(&json!("3c22.fb5e.9040")), "3c:22:fb:5e:90:40");
    assert_eq!(clean_mac(&json!("3c:22:fb:5e:90")), "");
    assert_eq!(clean_mac(&json!(5)), "");
    assert_eq!(clean_hostname(&json!("  Justins-iPhone ")), "justins-iphone");
    assert_eq!(clean_hostname(&json!("-bad")), "");
    assert_eq!(clean_hostname(&json!("has space")), "");
    assert_eq!(clean_hostname(&json!("a".repeat(64))), "");
    assert_eq!(clean_hostname(&json!("a".repeat(63))).len(), 63);
}

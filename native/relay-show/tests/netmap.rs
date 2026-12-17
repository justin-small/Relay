#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The network map's pure rules: merging what the sources say, what an operator may type, and the properties of both.

use relay_show::netmap::{self, Source};
use serde_json::{json, Value};

fn source(id: &str, stale: Option<u64>, devices: Value) -> Source {
    Source { id: id.to_owned(), label: id.to_owned(), stale, devices: devices.as_array().unwrap().clone() }
}

#[test]
fn two_sources_that_see_one_machine_make_one_device() {
    let merged = netmap::merge(&[
        source("a", None, json!([{"name": "switch", "kind": "switch", "mac": "AA-BB-CC-00-00-01", "ips": ["10.0.0.2"]}])),
        source("b", None, json!([{"ips": ["10.0.0.2"], "model": "M1"}, {"name": "cam", "mac": "aa:bb:cc:00:00:02", "uplink_mac": "aa:bb:cc:00:00:01", "uplink_port": 3}])),
    ]);
    assert_eq!(merged.len(), 2, "{merged:?}");
    let switch = merged.iter().find(|d| d["name"] == "switch").unwrap();
    assert_eq!((&switch["mac"], &switch["model"]), (&json!("aa:bb:cc:00:00:01"), &json!("M1")));
    assert_eq!(switch["seen_by"], json!(["a", "b"]));
    let cam = merged.iter().find(|d| d["name"] == "cam").unwrap();
    assert_eq!(cam["parent"], switch["id"]);
    assert!(netmap::device_keys(switch).iter().any(|k| k == "mac:aa:bb:cc:00:00:01"));
}

#[test]
fn a_name_that_is_only_an_address_gives_way_to_a_real_one() {
    // A client list names a switch it has never heard of by its MAC; the source that knows it by name wins, in either order.
    let by_mac = json!([{"name": "28:a2:4b:82:90:47", "kind": "client", "mac": "28:a2:4b:82:90:47", "ips": ["10.0.0.77"]}]);
    let named = json!([{"name": "TKK-Switch.fac", "kind": "switch", "ips": ["10.0.0.77"], "mac": "28:a2:4b:82:90:47"}]);
    let merged = netmap::merge(&[source("clients", None, by_mac.clone()), source("snmp", None, named.clone())]);
    assert_eq!((merged.len(), &merged[0]["name"]), (1, &json!("TKK-Switch.fac")), "{merged:?}");
    let merged = netmap::merge(&[source("snmp", None, named), source("clients", None, by_mac)]);
    assert_eq!(merged[0]["name"], json!("TKK-Switch.fac"), "{merged:?}");
    let kept = netmap::merge(&[source("a", None, json!([{"name": "desk", "mac": "aa:bb:cc:00:00:01"}])), source("b", None, json!([{"name": "other", "mac": "aa:bb:cc:00:00:01"}]))]);
    assert_eq!(kept[0]["name"], json!("desk"), "a real name is not replaced: the first source still wins");
}

#[test]
fn ids_name_gear_and_back() {
    for id in ["aa:bb:cc:00:00:01", "10.0.0.2", "mac:aa:bb:cc:00:00:01"] {
        if netmap::valid_id(id) {
            let key = netmap::id_key(id).unwrap();
            assert!(!netmap::map_id(std::slice::from_ref(&key)).is_empty(), "{id} -> {key}");
        }
    }
    assert!(!netmap::valid_id(""));
}

#[test]
fn what_an_operator_types_is_cut_and_deduplicated() {
    let places = netmap::clean_places(&json!([{"name": "  Rack  one ", "gear": ["aa:bb:cc:00:00:01", "aa:bb:cc:00:00:01", ""]}, {"name": ""}, 4]));
    assert_eq!(places.len(), 1, "{places:?}");
    assert_eq!(places[0].name, "Rack one");
    assert_eq!(places[0].gear.len(), 1);
}

quickcheck::quickcheck! {
    fn merging_never_panics_and_never_makes_more_devices(rows: Vec<(String, String, String, String, Option<u32>)>) -> bool {
        let devices: Vec<Value> = rows.iter().map(|(name, mac, ip, up, port)| json!({"name": name, "mac": mac, "ips": [ip], "uplink_mac": up, "uplink_port": port, "host": name, "kind": ip})).collect();
        let mut merged = netmap::merge(&[Source { id: "a".into(), label: "A".into(), stale: None, devices: devices.clone() }]);
        netmap::assign_ports(&mut merged, &[("p".to_owned(), vec!["10.0.0.1/24".to_owned(), mac_like(&rows)])]);
        let _ = netmap::issues(&merged, &[]);
        merged.len() <= devices.len()
    }

    fn clean_labels_keeps_within_its_cap(pairs: Vec<(String, String)>, cap: u8) -> bool {
        let raw: serde_json::Map<String, Value> = pairs.into_iter().map(|(k, v)| (k, json!(v))).collect();
        let cap = usize::from(cap);
        netmap::clean_labels(&Value::Object(raw), cap, true).iter().all(|(k, v)| netmap::valid_id(k) && v.chars().count() <= cap)
    }
}

fn mac_like(rows: &[(String, String, String, String, Option<u32>)]) -> String {
    rows.first().map_or_default(|r| r.2.clone())
}

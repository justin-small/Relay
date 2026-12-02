//! Properties that hold for any input: what the settings are cleaned into, and what a frame is read as.

use std::collections::{BTreeMap, BTreeSet};

use quickcheck::quickcheck;
use relay_module_tally_arbiter::proto::{cameras_from, decode, encode_event, Frame, MAX_DEVICES};
use relay_module_tally_arbiter::settings::{clean_settings, host_ok, HOST_MAX};
use serde_json::json;

quickcheck! {
    /// Cleaning what was already cleaned changes nothing.
    fn cleaning_twice_is_cleaning_once(host: String, port: i64) -> bool {
        let once = clean_settings(&json!({"host": host, "port": port}));
        clean_settings(&once) == once
    }

    /// A cleaned setting is an address Relay may dial, or nothing, and a port in range.
    fn a_cleaned_setting_is_in_range(host: String, port: i64) -> bool {
        let s = clean_settings(&json!({"host": host, "port": port}));
        let (h, p) = (s["host"].as_str().unwrap(), s["port"].as_i64().unwrap());
        (h.is_empty() || (host_ok(h) && h.len() <= HOST_MAX)) && (1..=65535).contains(&p)
    }

    /// Whatever the server sends, reading it does not fail, and an event we wrote reads back as the same event.
    fn any_text_reads_and_an_event_round_trips(text: String, name: String, arg: String) -> bool {
        let _ = decode(&text);
        decode(&encode_event(&name, &[json!(arg.clone())])) == Frame::Event(name, vec![json!(arg)])
    }

    /// Cameras are numbered from one, never more than the limit, and in order.
    fn cameras_are_numbered_in_order(ids: Vec<String>, on: Vec<String>) -> bool {
        let devices: Vec<_> = ids.iter().map(|i| json!({"id": i, "name": i})).collect();
        let buses = vec![json!({"id": "pg", "type": "program"})];
        let mut states = BTreeMap::new();
        for id in &on {
            states.insert(id.clone(), BTreeSet::from(["pg".to_owned()]));
        }
        let cams = cameras_from(&devices, &buses, &states);
        let ns: Vec<u64> = cams.iter().map(|c| c["n"].as_u64().unwrap()).collect();
        cams.len() <= MAX_DEVICES && ns.windows(2).all(|w| w[0] < w[1]) && ns.first().is_none_or(|n| *n == 1)
    }
}

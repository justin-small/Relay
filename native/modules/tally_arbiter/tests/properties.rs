//! Properties that hold for any input: what the settings are cleaned into, and what a frame is read as.

use std::collections::{BTreeMap, BTreeSet};

use quickcheck::quickcheck;
use relay_module_tally_arbiter::proto::{cameras_from, decode, encode_event, pinned, Frame, MAX_DEVICES};
use relay_module_tally_arbiter::settings::{clean_settings, host_ok, pins_of, HOST_MAX};
use serde_json::{json, Value};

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

    /// Whatever the server lists and in whatever order, a pinned number shows its own device or nothing, and every other number is as if there were no pins.
    fn a_pinned_number_never_shows_another_device(ids: Vec<u8>, pins: Vec<(u8, u8)>) -> bool {
        // Every name is the same; the id is read back from the program bus only its own device is on.
        let devices: Vec<_> = ids.iter().map(|i| json!({"id": i.to_string(), "name": "Camera"})).collect();
        let raw: Vec<_> = pins.iter().map(|(n, d)| json!({"n": n, "device": d.to_string(), "name": ""})).collect();
        let pins = pins_of(&json!({"pins": raw}));
        let buses = vec![json!({"id": "pg", "type": "program"})];
        let plain = cameras_from(&devices, &buses, &BTreeMap::new());
        let others = pinned(plain.clone(), &devices, &pins);
        let free = |cams: &[Value]| cams.iter().filter(|c| !pins.iter().any(|p| c["n"] == p.n)).cloned().collect::<Vec<_>>();
        free(&plain) == free(&others) && pins.iter().all(|p| {
            let states = BTreeMap::from([(p.device.clone(), BTreeSet::from(["pg".to_owned()]))]);
            let cams = pinned(cameras_from(&devices, &buses, &states), &devices, &pins);
            let shown: Vec<_> = cams.iter().filter(|c| c["n"] == p.n).collect();
            let listed = devices.iter().take(MAX_DEVICES).any(|d| d["id"] == p.device);
            shown.len() == usize::from(listed) && shown.iter().all(|c| c["program"] == true)
        })
    }

    /// Cameras are numbered from one,never more than the limit, and in order.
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

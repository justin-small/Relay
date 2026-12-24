//! What the RF monitor watches and how. Everything a browser sends is cleaned here: names are trimmed text, frequencies
//! and times sit inside the ranges the tuner and the watch can use, and an id that points at nothing is repaired.

use serde_json::{json, Value};

pub const MOST_DEVICES: usize = 4;
pub const MOST_MICS: usize = 32;
pub const MOST_NOTIFY: usize = 16;
pub const MOST_IGNORED: usize = 64;
/// The R820T tuner's range, in MHz.
pub const LOW_MHZ: f64 = 24.0;
pub const HIGH_MHZ: f64 = 1766.0;
/// The widest band one sweep covers (a sweep of 138 MHz takes about ten seconds).
pub const WIDEST_BAND_MHZ: f64 = 700.0;

pub fn defaults() -> Value {
    json!({
        "devices": [],
        "mics": [],
        "band": {"start_mhz": 470.0, "stop_mhz": 608.0},
        "alerts_on": true,
        "dropout_s": 5,
        "margin_db": 10,
        "unknown_db": 20,
        "scan_min": 0,
        "button": "RF",
        "notify": [],
        "audio": {"ref": "", "name": ""},
        "ignore_mhz": [],
        "baseline": "",
    })
}

/// A name or address Relay can look up: letters, digits, dots and hyphens.
pub fn good_host(host: &str) -> bool {
    !host.is_empty() && host.len() <= 253 && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// An id that is safe to use in a path and a URL: lower-case letters, digits and underscores.
pub fn good_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 24 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn text(v: &Value, most: usize) -> String {
    v.as_str().map_or_else(String::new, |s| s.trim().chars().filter(|c| !c.is_control()).take(most).collect())
}

fn within(v: &Value, low: i64, high: i64, or: i64) -> i64 {
    v.as_i64().map_or(or, |n| n.clamp(low, high))
}

fn mhz(v: &Value) -> Option<f64> {
    v.as_f64().filter(|f| (LOW_MHZ..=HIGH_MHZ).contains(f)).map(|f| (f * 1e6).round() / 1e6)
}

/// An id the page chose if it is usable and not taken, else the first free `<prefix><n>`.
fn pick_id(wanted: &Value, prefix: &str, taken: &[String]) -> String {
    let wanted = text(wanted, 24);
    if good_id(&wanted) && !taken.contains(&wanted) {
        return wanted;
    }
    (1..=taken.len() + 1).map(|n| format!("{prefix}{n}")).find(|id| !taken.contains(id)).unwrap_or_default()
}

fn devices(raw: &Value) -> Vec<Value> {
    let mut ids: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for d in raw["devices"].as_array().into_iter().flatten().take(MOST_DEVICES) {
        let remote = d["source"].as_str() == Some("remote");
        let host = text(&d["host"], 253);
        if remote && !good_host(&host) {
            continue;
        }
        let id = pick_id(&d["id"], "d", &ids);
        ids.push(id.clone());
        let name = text(&d["name"], 40);
        let gain = d["gain"].as_i64().map(|g| g.clamp(0, 500));
        out.push(json!({
            "id": id,
            "name": if name.is_empty() { format!("SDR {}", out.len() + 1) } else { name },
            "source": if remote { "remote" } else { "local" },
            "serial": text(&d["serial"], 64),
            "host": if remote { host } else { String::new() },
            "port": d["port"].as_u64().filter(|p| (1..=65535).contains(p)).unwrap_or(1234),
            "gain": gain,
            "ppm": within(&d["ppm"], -200, 200, 0),
        }));
    }
    out
}

fn mics(raw: &Value, devices: &[Value]) -> Vec<Value> {
    let device_ids: Vec<&str> = devices.iter().filter_map(|d| d["id"].as_str()).collect();
    let mut ids: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for m in raw["mics"].as_array().into_iter().flatten().take(MOST_MICS) {
        let Some(freq) = mhz(&m["mhz"]) else { continue };
        let id = pick_id(&m["id"], "m", &ids);
        ids.push(id.clone());
        let name = text(&m["name"], 60);
        let device = m["device"].as_str().filter(|d| device_ids.contains(d)).or_else(|| device_ids.first().copied()).unwrap_or("");
        out.push(json!({
            "id": id,
            "name": if name.is_empty() { format!("{freq:.3} MHz") } else { name },
            "mhz": freq,
            "device": device,
            "position": text(&m["position"], 60),
            "expected_db": m["expected_db"].as_i64().map(|d| d.clamp(0, 80)),
        }));
    }
    out
}

fn band(raw: &Value) -> Value {
    let start = mhz(&raw["band"]["start_mhz"]).unwrap_or(470.0);
    let stop = mhz(&raw["band"]["stop_mhz"]).unwrap_or(608.0);
    let (start, stop) = if stop > start { (start, stop) } else { (470.0, 608.0) };
    json!({"start_mhz": start, "stop_mhz": stop.min(start + WIDEST_BAND_MHZ)})
}

fn numbers(v: &Value, most: usize, keep: impl Fn(f64) -> bool) -> Vec<f64> {
    v.as_array().into_iter().flatten().filter_map(Value::as_f64).filter(|f| keep(*f)).take(most).collect()
}

pub fn clean(raw: &Value) -> Value {
    let devices = devices(raw);
    let mics = mics(raw, &devices);
    let notify: Vec<i64> = raw["notify"].as_array().into_iter().flatten().filter_map(Value::as_i64).filter(|u| *u > 0).take(MOST_NOTIFY).collect();
    let baseline = text(&raw["baseline"], 24);
    json!({
        "devices": devices,
        "mics": mics,
        "band": band(raw),
        "alerts_on": raw["alerts_on"].as_bool().unwrap_or(true),
        "dropout_s": within(&raw["dropout_s"], 1, 120, 5),
        "margin_db": within(&raw["margin_db"], 3, 40, 10),
        "unknown_db": within(&raw["unknown_db"], 10, 60, 20),
        "scan_min": within(&raw["scan_min"], 0, 240, 0),
        "button": if raw["button"].is_string() { text(&raw["button"], 40) } else { "RF".to_owned() },
        "notify": notify,
        // The Crew team or position that looks after audio: a Planning Center ref, or a name that matches none.
        "audio": {"ref": text(&raw["audio"]["ref"], 120), "name": text(&raw["audio"]["name"], 80)},
        "ignore_mhz": numbers(&raw["ignore_mhz"], MOST_IGNORED, |f| (LOW_MHZ..=HIGH_MHZ).contains(&f)),
        "baseline": if good_id(&baseline) { baseline } else { String::new() },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_or_nonsense_settings_object_is_the_defaults() {
        assert_eq!(clean(&Value::Null), defaults());
        assert_eq!(clean(&json!({"devices": "x", "mics": 7, "band": []})), defaults());
    }

    #[test]
    fn a_mic_outside_the_tuners_range_is_dropped_and_one_without_a_name_is_named_by_its_frequency() {
        let s = clean(&json!({"devices": [{"id": "d1"}], "mics": [{"mhz": 5.0}, {"mhz": 518.425}, {"mhz": "x"}, {"mhz": 2000}]}));
        assert_eq!(s["mics"].as_array().map(Vec::len), Some(1));
        assert_eq!(s["mics"][0]["name"], "518.425 MHz");
        assert_eq!(s["mics"][0]["device"], "d1");
    }

    #[test]
    fn ids_are_unique_safe_and_a_mic_points_at_a_real_device() {
        let s = clean(&json!({
            "devices": [{"id": "../x"}, {"id": "a"}, {"id": "a"}],
            "mics": [{"id": "m1", "mhz": 520, "device": "nope"}, {"id": "m1", "mhz": 521, "device": "a"}],
        }));
        let ids: Vec<&str> = s["devices"].as_array().into_iter().flatten().filter_map(|d| d["id"].as_str()).collect();
        assert_eq!(ids, vec!["d1", "a", "d2"]);
        assert_eq!(s["mics"][0]["device"], "d1");
        assert_eq!(s["mics"][1]["device"], "a");
        assert_ne!(s["mics"][0]["id"], s["mics"][1]["id"]);
        assert!(good_id("m1") && !good_id("../x") && !good_id("") && !good_id("A"));
    }

    #[test]
    fn a_remote_device_needs_an_address_and_limits_hold() {
        let s = clean(&json!({
            "devices": [{"source": "remote", "host": "bad host!"}, {"source": "remote", "host": "pi.local", "port": 99999, "ppm": 900, "gain": 9000}],
            "dropout_s": 0, "margin_db": 99, "unknown_db": 1, "scan_min": 9999,
            "band": {"start_mhz": 100, "stop_mhz": 1700},
        }));
        assert_eq!(s["devices"].as_array().map(Vec::len), Some(1));
        assert_eq!(s["devices"][0]["port"], 1234);
        assert_eq!(s["devices"][0]["ppm"], 200);
        assert_eq!(s["devices"][0]["gain"], 500);
        assert_eq!((s["dropout_s"].as_i64(), s["margin_db"].as_i64(), s["unknown_db"].as_i64(), s["scan_min"].as_i64()), (Some(1), Some(40), Some(10), Some(240)));
        assert_eq!(s["band"]["stop_mhz"], 800.0);
    }

    #[test]
    fn a_backwards_band_and_odd_lists_are_repaired() {
        let s = clean(&json!({"band": {"start_mhz": 600, "stop_mhz": 500}, "notify": [3, -1, "x", 4], "ignore_mhz": [518.4, 5, "y"], "baseline": "../b"}));
        assert_eq!(s["band"], json!({"start_mhz": 470.0, "stop_mhz": 608.0}));
        assert_eq!(s["notify"], json!([3, 4]));
        assert_eq!(s["ignore_mhz"], json!([518.4]));
        assert_eq!(s["baseline"], "");
    }

    #[test]
    fn cleaning_twice_changes_nothing() {
        let once = clean(&json!({"devices": [{"name": " Roof "}], "mics": [{"mhz": 518.425, "name": " Pastor ", "expected_db": 200}], "notify": [2]}));
        assert_eq!(clean(&once), once);
        assert_eq!(once["mics"][0]["expected_db"], 80);
    }
}

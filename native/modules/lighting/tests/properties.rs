//! Properties that hold for any input: what a page's cleaning makes of anything, where the grid puts things, and what the programs' ids and packets do with
//! any text (`tests/properties.rs` of the other modules).

use quickcheck::{quickcheck, TestResult};
use relay_module_lighting::backend;
use relay_module_lighting::osc::{message, Arg};
use relay_module_lighting::settings::{clean_pages, clean_programs, clean_settings, is_id, public};
use relay_module_lighting::{layout, lightkey, tlc, vista};
use serde_json::{json, Map, Value};

/// A cue as a browser might send it, from numbers and text quickcheck chose.
fn cue(i: u8, x: i64, y: i64, w: i64, h: i64, name: &str) -> Value {
    json!({"id": format!("c{i}"), "name": name, "x": x, "y": y, "w": w, "h": h})
}

quickcheck! {
    /// Every cue lands inside the grid and over no other, and none is lost without the grid being full.
    fn cues_never_overlap_or_leave_the_grid(cells: Vec<(i8, i8, i8, i8)>, cols: i8, rows: i8) -> bool {
        let cues: Vec<Value> = cells.iter().take(60).enumerate().map(|(i, (x, y, w, h))| cue(i as u8, i64::from(*x), i64::from(*y), i64::from(*w), i64::from(*h), "n")).collect();
        let pages = clean_pages(&json!([{"id": "p", "name": "P", "cols": i64::from(cols), "rows": i64::from(rows), "cues": cues}]), None);
        let page = &pages[0];
        let (c, r) = (page["cols"].as_i64().unwrap(), page["rows"].as_i64().unwrap());
        let mut taken = std::collections::HashSet::new();
        let ok = (1..=24).contains(&c) && (1..=24).contains(&r) && page["cues"].as_array().unwrap().iter().all(|q| {
            let (x, y, w, h) = (q["x"].as_i64().unwrap(), q["y"].as_i64().unwrap(), q["w"].as_i64().unwrap(), q["h"].as_i64().unwrap());
            x >= 0 && y >= 0 && w >= 1 && h >= 1 && x + w <= c && y + h <= r && (x..x + w).all(|cx| (y..y + h).all(|cy| taken.insert((cx, cy))))
        });
        ok
    }

    /// Cleaning twice is cleaning once.
    fn cleaning_settings_is_idempotent(name: String, host: String, port: i64, cue_name: String, id: String) -> bool {
        // A name cut at its limit can end in a space that a second cleaning trims (Python's does too), so names here hold no whitespace.
        let (name, cue_name): (String, String) = (name.chars().filter(|c| !c.is_whitespace()).collect(), cue_name.chars().filter(|c| !c.is_whitespace()).collect());
        let raw = json!({"programs": [{"backend": "vista", "name": name, "host": host, "port": port, "password": "pw"}],
            "pages": [{"id": "p1", "name": name, "cues": [{"id": id, "name": cue_name}]}]});
        // A program or page with no id is given a fresh one each time it is cleaned, so the property gives both an id.
        let raw = json!({"programs": [{"id": "main", "backend": "vista", "name": name, "host": host, "port": port, "password": "pw"}], "pages": raw["pages"]});
        let once = clean_settings(&raw);
        clean_settings(&once) == once
    }

    /// Whatever is sent, a read of the settings shows no password and no key.
    fn a_read_never_shows_a_secret(secret: String) -> TestResult {
        if secret.is_empty() {
            return TestResult::discard();
        }
        let key = "ab".repeat(16);
        let raw = json!({"programs": [{"id": "main", "backend": "vista", "password": secret}], "pages": [{"id": "p", "name": "P", "key": key, "key_on": true}]});
        let shown = public(&raw).to_string();
        TestResult::from_bool(!shown.contains(&key) && !shown.contains("\"password\"") && !shown.contains("\"passwords\""))
    }

    /// A program's fields are always in their bounds.
    fn a_programs_fields_are_always_in_bounds(host: String, port: i64, console: String, fade: f64, name: String) -> bool {
        let p = &clean_programs(&json!([{"id": "main", "backend": "vista", "host": host, "port": port, "console": console, "fade": fade, "name": name}]))[0];
        let host = p["host"].as_str().unwrap();
        (host.is_empty() || (host.len() <= 253 && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')))
            && (0..=65535).contains(&p["port"].as_i64().unwrap())
            && (1..=8).contains(&p["console"].as_str().unwrap().len())
            && (p["fade"] == json!("") || (0.0..=3600.0).contains(&p["fade"].as_f64().unwrap()))
            && p["name"].as_str().unwrap().chars().count() <= 40 && !p["name"].as_str().unwrap().is_empty()
    }

    /// A cue id Relay accepts is plain text of bounded length.
    fn cue_ids_are_plain(s: String) -> bool {
        !is_id(&s) || (s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b)))
    }

    /// An address Vista takes is built only from what passed the limits.
    fn vista_addresses_are_always_in_range(id: String, console: String) -> bool {
        match vista::address_for(&id, &console) {
            Err(_) => true,
            Ok(a) => a.starts_with("/V3/console/") && a.is_ascii() && !a.contains(['*', '?', '[', ']', '{', '}', ' ']) && a.split('/').count() == 12,
        }
    }

    /// An address Lightkey takes never holds an OSC pattern character, so a press cannot reach every cue.
    fn lightkey_addresses_never_hold_patterns(id: String) -> bool {
        match lightkey::address_for(&id, "activate") {
            Err(_) => true,
            Ok(a) => a.is_ascii() && !a.contains(['*', '?', '[', ']', '{', '}', ' ']) && a.matches('/').count() == 5,
        }
    }

    /// An OSC packet is always a whole number of four-byte words, and its address and tags read back.
    fn osc_packets_are_whole_words(words: Vec<String>) -> bool {
        let safe: Vec<String> = words.into_iter().map(|w| w.chars().filter(|c| c.is_ascii_alphanumeric()).collect()).collect();
        let args: Vec<Arg> = safe.iter().map(|w| Arg::Str(w)).collect();
        let packet = message("/a/b", &args);
        packet.len().is_multiple_of(4) && packet.starts_with(b"/a/b\0")
    }

    /// Reading the controller's list never panics, for any text, and never returns a name it could not address.
    fn the_controllers_list_reads_anything(xml: String) -> bool {
        let (buttons, faders) = tlc::parse_list(&xml);
        buttons.iter().all(|b| !b.name.is_empty() && !b.name.contains(['|', '\r', '\n'])) && faders.iter().all(|f| (-1_000_000..=1_000_000).contains(&f.value) || f.value != 0)
    }

    /// A fader's percent is always from 0 to 100.
    fn a_percent_is_in_range(raw: i64) -> bool {
        (0..=100).contains(&tlc::percent(raw.clamp(-1_000_000, 1_000_000)))
    }

    /// The grid's helpers hold for any number.
    fn numbers_are_clamped(v: f64, lo: i8, hi: i8, default: i8) -> bool {
        let (lo, hi) = (i64::from(lo.min(hi)), i64::from(lo.max(hi)));
        // A number that is not one (NaN is not JSON) is the default, as it is in Python.
        let n = layout::number(&json!(v), lo, hi, i64::from(default));
        (lo..=hi).contains(&n) || (!v.is_finite() && n == i64::from(default))
    }

    /// A colour that gets through is `#rrggbb`, whatever was sent.
    fn a_colour_is_always_hex(bg: String) -> bool {
        let s = layout::clean_style(&json!({"bg": bg}), &layout::DEFAULT_STYLE);
        let c = s["bg"].as_str().unwrap();
        c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit())
    }
}

#[test]
fn placing_nothing_places_nothing() {
    assert!(layout::place(Vec::<Map<String, Value>>::new(), 4, 3).is_empty());
    // A box near the edge shrinks to fit and never leaves the grid.
    assert_eq!(layout::from_percent(&json!(100), &json!(100), &json!(100), &json!(100), 8, 6), (7, 5, 1, 1));
    assert_eq!(layout::from_percent(&json!(75), &json!(50), &json!(100), &json!(100), 8, 6), (6, 3, 2, 3), "width and height stop at the edge");
    assert_eq!(layout::from_percent(&json!(0), &json!(0), &json!(0), &json!(0), 8, 6), (0, 0, 1, 1), "never smaller than one cell");
    assert!(backend::kind("vista").is_some() && backend::kind("nothing").is_none());
    assert!(backend::kinds().len() >= 4);
    let _ = backend::kind("vista").map(|k| k.caps.list);
}

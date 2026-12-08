//! Properties that hold for any input: what the settings are cleaned into, and what a receiver's bytes are read as.

use quickcheck::{quickcheck, TestResult};
use relay_module_wireless_mics::settings::{clean_settings, validate};
use relay_module_wireless_mics::shure::{apply, audio_percent, parse, rf_percent, Chan};
use serde_json::{json, Value};

/// Found by the property below: the 40th character was the space between two words, which a second cleaning dropped.
#[test]
fn a_name_cut_after_a_space_is_cleaned_once() {
    let name = format!("{} b", "a".repeat(39));
    let s = clean_settings(&json!({"manual": [{"id": "a1", "name": name}]}));
    assert_eq!(s["manual"][0]["name"], "a".repeat(39));
    assert_eq!(clean_settings(&s), s);
}

quickcheck! {
    /// Whatever arrives is read without a panic, and what is read again from what is left gives nothing new.
    fn any_bytes_are_read_and_the_rest_is_unfinished(bytes: Vec<u8>) -> bool {
        let (msgs, rest) = parse(&bytes);
        msgs.iter().all(|m| !m.is_empty() && m.iter().all(|w| !w.is_empty() && !w.contains('>')))
            && (rest.is_empty() || (rest[0] == b'<' && !rest.contains(&b'>')))
            && parse(&rest).0.is_empty()
    }

    /// Cutting the stream anywhere and feeding it in two pieces gives the same messages as one piece.
    fn a_stream_cut_anywhere_gives_the_same_messages(bytes: Vec<u8>, at: usize) -> bool {
        let at = if bytes.is_empty() { 0 } else { at % (bytes.len() + 1) };
        let whole = parse(&bytes).0;
        let (mut first, rest) = parse(&bytes[..at]);
        let mut joined = rest;
        joined.extend_from_slice(&bytes[at..]);
        first.extend(parse(&joined).0);
        first == whole
    }

    /// No message makes a channel hold a reading outside what Shure's scales allow.
    fn readings_stay_within_their_scales(words: Vec<String>) -> bool {
        let mut chans = vec![Chan::default(); 2];
        apply(&mut chans, &words);
        chans.iter().all(|c| c.battery.is_none_or(|b| (0..=100).contains(&b)) && c.minutes.is_none_or(|m| (0..=65534).contains(&m))
            && c.rf_dbm.is_none_or(|r| (-128..=-13).contains(&r)) && c.audio.is_none_or(|a| (0..=50).contains(&a)) && c.name.chars().count() <= 31)
    }

    fn the_meters_scale_to_a_percent(rf: i64, audio: i64) -> bool {
        [rf_percent(Some(rf)), audio_percent(Some(audio))].iter().all(|p| p.is_some_and(|p| (0..=100).contains(&p)))
    }

    /// Any settings are cleaned within their limits, and cleaning twice is cleaning once.
    fn any_settings_are_cleaned_within_their_limits(host: String, id: String, name: String, channels: i64, low: i64) -> bool {
        let raw = json!({"receivers": [{"id": id, "host": host, "name": name, "channels": channels}], "manual": [{"id": id, "name": name}], "low_battery": low});
        let s = clean_settings(&raw);
        s["receivers"].as_array().unwrap().iter().all(|r| (1..=4).contains(&r["channels"].as_i64().unwrap()) && r["name"].as_str().unwrap().chars().count() <= 252)
            && s["manual"].as_array().unwrap().iter().all(|m| !m["name"].as_str().unwrap().is_empty() && m["name"].as_str().unwrap().chars().count() <= 40)
            && (1..=99).contains(&s["low_battery"].as_i64().unwrap())
            && clean_settings(&s) == s
    }

    /// What `validate` lets through is what cleaning keeps: a receiver it accepted is still there.
    fn a_receiver_validate_accepts_is_kept(host: String) -> TestResult {
        let raw = json!({"receivers": [{"id": "a1", "host": host}]});
        match validate(&raw, None) {
            Ok(s) => TestResult::from_bool(s["receivers"].as_array().unwrap().len() == 1),
            Err(_) => TestResult::from_bool(clean_settings(&raw)["receivers"] == Value::Array(vec![])),
        }
    }
}

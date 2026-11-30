//! Properties that hold for any input: what the settings are cleaned into, and what an OSC packet is made of.

use quickcheck::quickcheck;
use relay_module_alert_events::events::{clean_stored, osc_for, osc_message, slug, validate, Arg, HOST_MAX, URL_MAX};
use serde_json::json;

quickcheck! {
    /// Cleaning what was already cleaned changes nothing.
    fn cleaning_twice_is_cleaning_once(url: String, host: String, port: i64, hook_on: bool, osc_on: bool) -> bool {
        let once = clean_stored(&json!({"webhook": {"enabled": hook_on, "url": url}, "osc": {"enabled": osc_on, "host": host, "port": port}}));
        clean_stored(&once) == once
    }

    /// A cleaned setting is in range, and "on" always has somewhere to send.
    fn a_cleaned_setting_is_in_range(url: String, host: String, port: i64, hook_on: bool, osc_on: bool) -> bool {
        let s = clean_stored(&json!({"webhook": {"enabled": hook_on, "url": url}, "osc": {"enabled": osc_on, "host": host, "port": port}}));
        let (u, h, p) = (s["webhook"]["url"].as_str().unwrap(), s["osc"]["host"].as_str().unwrap(), s["osc"]["port"].as_i64().unwrap());
        u.chars().count() <= URL_MAX && h.chars().count() <= HOST_MAX && (1..=65535).contains(&p)
            && (s["webhook"]["enabled"] == json!(false) || relay_module_alert_events::events::url_ok(u))
            && (s["osc"]["enabled"] == json!(false) || !h.is_empty())
    }

    /// Whatever admin sends, what is accepted is already clean: saving it and reading it back loses nothing.
    fn what_validate_accepts_survives_cleaning(url: String, host: String, port: u16, hook_on: bool, osc_on: bool) -> bool {
        match validate(&json!({"webhook": {"enabled": hook_on, "url": url}, "osc": {"enabled": osc_on, "host": host, "port": port}})) {
            Ok(v) => clean_stored(&v) == v,
            Err(_) => true,
        }
    }

    /// An OSC packet is whole four-byte words, whatever the text in it.
    fn an_osc_packet_is_whole_words(address: String, a: String, b: String, i: i32) -> bool {
        let m = osc_message(&format!("/{address}"), &[Arg::Str(a), Arg::Int(i), Arg::Str(b)]);
        m.len().is_multiple_of(4)
    }

    fn an_event_always_makes_a_packet(event: String, text: String) -> bool {
        osc_for(&json!({"event": event, "button": text, "text": text})).len().is_multiple_of(4)
    }

    /// A slug is only lowercase letters, digits and single underscores, and is never empty.
    fn a_slug_is_safe(name: String) -> bool {
        let s = slug(&name);
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') && !s.contains("__") || s == "button"
    }
}

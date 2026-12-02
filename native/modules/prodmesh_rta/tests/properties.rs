//! Properties that hold for any input: what a message is read as, and what the settings are cleaned into.

use quickcheck::quickcheck;
use relay_module_prodmesh_rta::message::parse_message;
use relay_module_prodmesh_rta::settings::{clean_settings, url_ok, URL_MAX};
use serde_json::json;

quickcheck! {
    /// Whatever the analyser sends, reading it does not fail, and what is found is a level, bands of 31, or text of the allowed kind.
    fn any_text_reads(text: String) -> bool {
        match parse_message(&text) {
            None => true,
            Some(m) => m.signal.chars().count() <= 20 && m.signal.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-')) && m.reading.get("bands").is_none_or(|b| b.as_array().is_some_and(|b| b.len() == 31)),
        }
    }

    /// A level written under a name Relay knows is read back as that level, whatever else the message holds.
    fn a_level_round_trips(n: i32, other: String) -> bool {
        let spl = f64::from(n);
        parse_message(&json!({"spl": spl, "other": other}).to_string()).is_some_and(|m| m.reading["a_slow"].as_f64() == Some(spl))
    }

    /// Cleaning what was already cleaned changes nothing.
    fn cleaning_twice_is_cleaning_once(url: String, warn: f64, limit: f64) -> bool {
        let once = clean_settings(&json!({"url": url, "warn_db": warn, "limit_db": limit}));
        clean_settings(&once) == once
    }

    /// A cleaned setting is an address Relay may dial, or nothing, and a limit that never sits below the warning.
    fn a_cleaned_setting_is_in_range(url: String, warn: f64, limit: f64) -> bool {
        let s = clean_settings(&json!({"url": url, "warn_db": warn, "limit_db": limit}));
        let u = s["url"].as_str().unwrap();
        (u.is_empty() || (url_ok(u) && u.chars().count() <= URL_MAX)) && s["warn_db"].as_f64() <= s["limit_db"].as_f64()
    }
}

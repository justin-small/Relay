//! Properties that hold for any input: what the settings are cleaned into, and what the text ring keeps.

use quickcheck::quickcheck;
use relay_module_talkback::settings::{clean_settings, strip};
use serde_json::json;

quickcheck! {
    /// Cleaning what was already cleaned changes nothing but a space the first cut left at the end of a long backend (Python's `strip()[:40]` does the same).
    fn cleaning_twice_is_cleaning_once(lane: i64, backend: String, language: String) -> bool {
        let once = clean_settings(&json!({"lane": lane, "backend": backend, "source_language": language}));
        let twice = clean_settings(&once);
        twice["lane"] == once["lane"] && twice["source_language"] == once["source_language"] && twice["backend"].as_str() == Some(strip(once["backend"].as_str().unwrap()))
    }

    /// A cleaned setting is a lane from 0 to 32, a lower-case backend of at most 40 characters, and a language Relay hears or none.
    fn a_cleaned_setting_is_in_range(lane: i64, backend: String, language: String) -> bool {
        let s = clean_settings(&json!({"lane": lane, "backend": backend, "source_language": language}));
        let b = s["backend"].as_str().unwrap();
        (0..=32).contains(&s["lane"].as_i64().unwrap())
            && b.chars().count() <= 40
            && b == b.to_lowercase()
            && matches!(s["source_language"].as_str().unwrap(), "" | "ENGLISH")
    }

    /// Whatever is saved, nothing but the three keys comes out.
    fn only_its_own_keys_survive(key: String, value: String) -> bool {
        let s = clean_settings(&json!({key: value}));
        s.as_object().unwrap().len() == 3 && s.get("lane").is_some() && s.get("backend").is_some() && s.get("source_language").is_some()
    }
}

//! Properties that hold for any input: what the settings are cleaned into, and what the text ring keeps.

use quickcheck::quickcheck;
use relay_module_talkback::ring::Ring;
use relay_module_talkback::settings::clean_settings;
use serde_json::json;

fn ids(lines: &[serde_json::Value]) -> Vec<u64> {
    lines.iter().map(|l| l["id"].as_u64().expect("every line has an id")).collect()
}

#[test]
fn the_defaults_are_what_nothing_cleans_to_and_a_stored_config_loads_unchanged() {
    assert_eq!(relay_module_talkback::settings::defaults(), clean_settings(&serde_json::Value::Null));
    let stored = json!({"lane": 7, "backend": "scribe", "source_language": "ENGLISH"});
    assert_eq!(clean_settings(&stored), stored, "a config saved before this change loads with the same values");
}

quickcheck! {
    /// However many lines are said into a ring of any size, the ids it keeps go strictly up, and the newest is the count said.
    fn ids_strictly_increase(cap: u8, said: u8) -> bool {
        let mut ring = Ring::new(usize::from(cap));
        for i in 0..said {
            ring.push(f64::from(i), "x");
        }
        let kept = ids(&ring.recent(usize::MAX));
        kept.windows(2).all(|w| w[0] < w[1]) && ring.last() == u64::from(said)
    }

    /// A reconnect with `since` gets each line after it exactly once, in order, and what it did not get is counted as lost: held plus lost plus given is every line said.
    fn since_never_repeats_or_skips_silently(cap: u8, said: u8, since: u8) -> bool {
        let mut ring = Ring::new(usize::from(cap));
        for i in 0..said {
            ring.push(f64::from(i), "x");
        }
        let c = ring.since(u64::from(since), false);
        let got = ids(&c.lines);
        if u64::from(since) > ring.last() {
            return c.reset && c.lost == 0;
        }
        let in_order_once = got.windows(2).all(|w| w[0] < w[1]);
        let none_old = got.iter().all(|&id| id > u64::from(since));
        let whole = got.len() as u64 + c.lost == ring.last() - u64::from(since);
        !c.reset && in_order_once && none_old && whole
    }

    /// A client that comes back after the server restarted (a different epoch) is told to start over and given the whole ring.
    fn a_changed_epoch_resets(cap: u8, said: u8, since: u8) -> bool {
        let mut ring = Ring::new(usize::from(cap));
        for i in 0..said {
            ring.push(f64::from(i), "x");
        }
        let c = ring.since(u64::from(since), true);
        c.reset && c.lines == ring.recent(usize::MAX)
    }

    /// Cleaning what was already cleaned changes nothing, for any input: a cut that lands after a space is trimmed again.
    fn cleaning_twice_is_cleaning_once(lane: i64, backend: String, language: String) -> bool {
        let once = clean_settings(&json!({"lane": lane, "backend": backend, "source_language": language}));
        clean_settings(&once) == once
    }

    /// The same for a backend that is long and padded with spaces, which random strings seldom are: the cut at 40 can leave a space at the end.
    fn cleaning_a_padded_backend_is_idempotent(word: String, spaces: u8, tail: String) -> bool {
        let backend = format!("{word}{}{tail}", " ".repeat(usize::from(spaces) % 45));
        let once = clean_settings(&json!({"backend": backend}));
        let b = once["backend"].as_str().unwrap_or("x");
        clean_settings(&once) == once && b == b.trim()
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

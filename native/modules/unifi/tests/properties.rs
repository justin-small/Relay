//! Properties of what an admin types: cleaning is idempotent and only ever gives something the module can use.

use quickcheck::{quickcheck, TestResult};
use relay_module_unifi::presence::Presence;
use relay_module_unifi::settings::{clean, clean_fingerprint, clean_host, clean_mac, show_fingerprint};
use serde_json::{json, Value};

quickcheck! {
    fn a_host_is_empty_or_made_of_address_characters(raw: String) -> bool {
        let h = clean_host(&json!(raw));
        h.is_empty() || (h.len() <= 253 && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']')))
    }

    fn cleaning_a_host_twice_changes_nothing(raw: String) -> bool {
        let once = clean_host(&json!(raw));
        clean_host(&json!(once.clone())) == once
    }

    fn a_mac_is_empty_or_six_lowercase_pairs(raw: String) -> bool {
        let m = clean_mac(&json!(raw));
        m.is_empty() || (m.len() == 17 && m.split(':').count() == 6 && m.split(':').all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))))
    }

    fn a_mac_survives_being_cleaned_again(raw: String) -> bool {
        let once = clean_mac(&json!(raw));
        clean_mac(&json!(once.clone())) == once
    }

    fn a_fingerprint_is_shown_and_read_back(bytes: Vec<u8>) -> TestResult {
        if bytes.len() < 32 {
            return TestResult::discard();
        }
        let fp: String = bytes.iter().take(32).map(|b| format!("{b:02X}")).collect();
        TestResult::from_bool(clean_fingerprint(&json!(show_fingerprint(&fp))) == fp)
    }

    fn settings_are_cleaned_once_and_for_all(host: String, port: i64, site: String, poll: i64, away: i64) -> bool {
        let raw = json!({"host": host, "port": port, "site": site, "poll_s": poll, "away_s": away});
        let once = clean(&raw);
        clean(&once) == once && once["port"].as_i64().is_some_and(|p| (1..=65535).contains(&p)) && once["poll_s"].as_i64().is_some_and(|p| (10..=300).contains(&p)) && once["away_s"].as_i64().is_some_and(|p| (60..=3600).contains(&p)) && once["site"].as_str().is_some_and(|s| !s.is_empty())
    }

    fn the_first_poll_never_makes_events_and_a_client_is_listed_once(macs: Vec<u8>) -> bool {
        let found: Vec<Value> = macs.iter().map(|m| json!({"mac": format!("aa:bb:cc:00:00:{m:02x}"), "uplink": "x", "port": null})).collect();
        let mut p = Presence::new();
        let first = p.update(&found, 0.0, 300.0);
        let online = p.online();
        let mut seen: Vec<&str> = online.iter().filter_map(|c| c["mac"].as_str()).collect();
        let n = seen.len();
        seen.sort_unstable();
        seen.dedup();
        first.is_empty() && seen.len() == n
    }
}

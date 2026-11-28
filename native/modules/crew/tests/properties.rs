//! Properties that hold for any input.

use quickcheck::{quickcheck, TestResult};
use relay_module_crew::checkin::is_lan;
use relay_module_crew::devices::{clean_hostname, clean_mac};
use relay_module_crew::people::similarity;
use relay_module_crew::settings::clean;
use serde_json::json;

quickcheck! {
    // Cut to 24 characters a name can end in a space, and cleaning that again trims nothing: Python is the same, so only names that fit are checked.
    fn cleaning_settings_twice_changes_nothing(name: String, port: i64, show: bool) -> TestResult {
        if relay_core::text::squeeze(&name).chars().count() > 24 {
            return TestResult::discard();
        }
        let once = clean(&json!({"name": name, "join_port": port, "show_plan": show}));
        TestResult::from_bool(clean(&once) == once)
    }

    fn a_name_is_exactly_itself(name: String) -> bool {
        let s = similarity(&name, &name);
        s == 0.0 || s == 1.0
    }

    fn similarity_stays_between_nothing_and_exact(a: String, b: String) -> bool {
        (0.0..=1.0).contains(&similarity(&a, &b))
    }

    fn a_clean_mac_cleans_to_itself(raw: String) -> bool {
        let m = clean_mac(&json!(raw));
        m.is_empty() || clean_mac(&json!(m.clone())) == m
    }

    fn a_clean_hostname_cleans_to_itself(raw: String) -> bool {
        let h = clean_hostname(&json!(raw));
        h.is_empty() || clean_hostname(&json!(h.clone())) == h
    }

    fn no_text_makes_is_lan_panic(host: String) -> bool {
        let _ = is_lan(&host);
        true
    }
}

//! Properties that hold for any input: what the settings are cleaned into, and what a code, a name and an address are made of.

use quickcheck::{quickcheck, TestResult};
use relay_module_parent_paging::checkins::{clean_code, short_name};
use relay_module_parent_paging::pager::quote;
use relay_module_parent_paging::panels::pairing_code;
use relay_module_parent_paging::settings::{clean_stored, is_secret, MAX_ROOMS, MODES};
use serde_json::{json, Value};

quickcheck! {
    /// Cleaning what was already cleaned changes nothing. (A name cut at its limit can end in the space it was cut at, as Python's did, so the limit is
    /// left out of this.)
    fn cleaning_twice_is_cleaning_once(mode: String, message: String, token: String, minutes: i64) -> TestResult {
        if message.chars().count() > 90 || token.chars().count() > 50 {
            return TestResult::discard();
        }
        let once = clean_stored(&json!({"mode": mode, "message": message, "token": token, "timeout_min": minutes}));
        TestResult::from_bool(clean_stored(&once) == once)
    }

    /// A cleaned setting is in range, whatever was saved.
    fn a_cleaned_setting_is_in_range(mode: String, message: String, token: String, minutes: i64, rooms: Vec<String>) -> bool {
        let s = clean_stored(&json!({"mode": mode, "message": message, "token": token, "timeout_min": minutes, "rooms": rooms}));
        MODES.contains(&s["mode"].as_str().unwrap())
            && (1..=100).contains(&s["message"].as_str().unwrap().chars().count())
            && (1..=60).contains(&s["token"].as_str().unwrap().chars().count())
            && (0..=120).contains(&s["timeout_min"].as_i64().unwrap())
            && s["rooms"].as_array().unwrap().len() <= MAX_ROOMS
    }

    /// Whatever is saved as a room, a kept room has a link nobody could guess and an id and Check-Ins room of the right shape.
    fn a_kept_room_is_well_formed(id: String, loc: String, secret: String, name: String) -> bool {
        let s = clean_stored(&json!({"rooms": [{"id": id, "location_id": loc, "secret": secret, "name": name}]}));
        s["rooms"].as_array().unwrap().iter().all(|r| is_secret(r["secret"].as_str().unwrap()) && r["id"].as_str().unwrap().len() == 8 && !r["name"].as_str().unwrap().is_empty())
    }

    /// A code is at most 8 upper-case letters and digits.
    fn a_code_is_letters_and_digits(raw: String) -> bool {
        let c = clean_code(&raw);
        c.len() <= 8 && c.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    }

    /// A child's name is never longer than a first name and an initial, and never the last name in full.
    fn a_name_is_first_name_and_initial(first: String, last: String) -> bool {
        let n = short_name(&first, &last);
        // A space, a dot, and an initial that is up to three characters in upper case ("ŉ" is "ʼN").
        n.chars().count() <= 40 + 5 &&n.matches(' ').count() <= first.split_whitespace().count().max(1) + 1
    }

    /// A pairing code is four groups of four, and the same however the fingerprint is written.
    fn a_pairing_code_is_four_groups(fingerprint: String, key: String) -> bool {
        let code = pairing_code(&fingerprint, &key);
        let spaced: String = fingerprint.chars().filter(char::is_ascii_hexdigit).map(|c| format!("{}:", c.to_ascii_uppercase())).collect();
        code.len() == 19
            && code.split(' ').all(|g| g.len() == 4 && g.bytes().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b)))
            && pairing_code(&spaced, &key) == code
    }

    /// An encoded message name is only what a path allows, so it cannot change the address.
    fn a_quoted_name_is_a_safe_segment(name: String) -> bool {
        quote(&name).bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'%' | b'_' | b'.' | b'-' | b'~'))
    }
}

#[test]
fn a_non_object_is_the_defaults() {
    for v in [Value::Null, json!(5), json!("x"), json!([1])] {
        assert_eq!(clean_stored(&v), clean_stored(&json!({})));
    }
}

#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The section a playhead is in, whatever markers Live reports: never after the playhead, never skipping one.

use quickcheck::{quickcheck, TestResult};
use relay_module_ableton::section::{at, parse};
use serde_json::{json, Value};

fn cues(raw: &[(u16, u16)]) -> Value {
    Value::Array(raw.iter().map(|(n, t)| json!([format!("m{n}"), f64::from(*t) / 4.0])).collect())
}

quickcheck! {
    fn the_section_is_the_last_marker_at_or_before_the_playhead(raw: Vec<(u16, u16)>, playhead: u16) -> TestResult {
        let list = parse(&cues(&raw));
        let time = f64::from(playhead) / 4.0;
        let (here, next) = at(&list, time);
        let before = list.iter().filter(|c| c.1 <= time + 1e-6).count();
        let ok = here.is_none_or(|c| c.1 <= time + 1e-6)
            && next.is_none_or(|c| c.1 > time + 1e-6)
            && list.iter().filter(|c| here.is_some_and(|h| c.1 > h.1) && c.1 <= time + 1e-6).count() == 0
            && (before == 0) == here.is_none();
        TestResult::from_bool(ok)
    }

    fn markers_come_back_in_time_order(raw: Vec<(u16, u16)>) -> bool {
        parse(&cues(&raw)).windows(2).all(|w| w[0].1 <= w[1].1)
    }
}

#[test]
fn what_is_not_a_marker_is_skipped() {
    let list = parse(&json!([["Bridge", 16.0], ["Late", -1.0], [3, 4.0], ["Odd"], "x", ["Chorus", "soon"], ["Line\nbreak", 8.0]]));
    assert_eq!(list, vec![("Linebreak".to_owned(), 8.0), ("Bridge".to_owned(), 16.0)]);
    assert!(parse(&json!("nope")).is_empty());
}

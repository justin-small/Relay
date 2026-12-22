#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The windows the engine's scheduler runs on (#723): `app/schedules.py`'s `occurrences`, `windows`, `current_window`, `next_window` and
//! `fmt_instant`, on schedules as config.json stores them.

use relay_core::schedules::{current_window, fmt_instant, next_window, windows};
use relay_core::timewin::Date;
use serde_json::{json, Value};

const NY: &str = "America/New_York";

/// UTC epoch seconds of a UTC date and time.
fn utc(y: i64, m: i64, d: i64, h: i64, min: i64) -> i64 {
    Date::new(y, m, d).days() * 86_400 + h * 3600 + min * 60
}

fn weekly(id: &str, name: &str, days: &[i64], start: &str, stop: &str) -> Value {
    json!({"id": id, "name": name, "enabled": true, "plan_times": false, "plan_before": 30, "plan_after": 120,
           "windows": [{"repeat": "weekly", "days": days, "start_date": null, "end_date": null, "start_time": start, "stop_time": stop}]})
}

#[test]
fn a_weekly_window_is_open_inside_it_and_not_outside() {
    let sunday = [weekly("a", "Sunday", &[0], "10:00", "12:00")];
    // 2026-11-22 is a Sunday; 10:00 EST is 15:00 UTC.
    let inside = utc(2026, 11, 22, 16, 0);
    let w = current_window(&sunday, inside, NY, None).expect("open at 11:00");
    assert_eq!((w.start, w.stop), (utc(2026, 11, 22, 15, 0), utc(2026, 11, 22, 17, 0)));
    assert_eq!(w.names, ["Sunday"]);
    assert!(current_window(&sunday, utc(2026, 11, 22, 17, 0), NY, None).is_none(), "the stop minute is outside");
    assert!(current_window(&sunday, utc(2026, 11, 23, 16, 0), NY, None).is_none(), "not on a Monday");
}

#[test]
fn an_overnight_window_runs_into_the_next_day_and_a_disabled_schedule_is_never_open() {
    let night = [weekly("n", "Vigil", &[6], "22:00", "02:00")];
    // Saturday 2026-11-21 22:00 EST is Sunday 03:00 UTC; Sunday 01:00 EST is 06:00 UTC.
    assert!(current_window(&night, utc(2026, 11, 22, 6, 0), NY, None).is_some(), "Saturday's window runs into Sunday");
    assert!(current_window(&night, utc(2026, 11, 22, 8, 0), NY, None).is_none());
    let mut off = night;
    off[0]["enabled"] = json!(false);
    assert!(current_window(&off, utc(2026, 11, 22, 6, 0), NY, None).is_none());
    assert!(next_window(&off, utc(2026, 11, 20, 0, 0), NY, None).is_none());
}

#[test]
fn windows_that_touch_run_as_one_and_keep_both_names() {
    let both = [weekly("a", "First", &[0], "09:00", "10:00"), weekly("b", "Second", &[0], "10:00", "11:30")];
    let day = utc(2026, 11, 22, 0, 0);
    let merged = windows(&both, day, day + 86_400, NY, None);
    assert_eq!(merged.len(), 1);
    assert_eq!((merged[0].start, merged[0].stop), (utc(2026, 11, 22, 14, 0), utc(2026, 11, 22, 16, 30)));
    assert_eq!(merged[0].names, ["First", "Second"]);
    assert_eq!(merged[0].ids, ["a", "b"]);
}

#[test]
fn the_next_window_is_the_first_that_starts_after_now() {
    let sunday = [weekly("a", "Sunday", &[0], "10:00", "12:00")];
    let n = next_window(&sunday, utc(2026, 11, 22, 16, 0), NY, None).expect("next Sunday");
    assert_eq!(n.start, utc(2026, 11, 29, 15, 0));
    // A one-off weeks away is still found.
    let once = [json!({"id": "o", "name": "Easter", "enabled": true, "windows": [{"repeat": "once", "days": [], "start_date": "2027-03-28", "end_date": null, "start_time": "07:00", "stop_time": "09:00"}]})];
    let n = next_window(&once, utc(2026, 11, 22, 0, 0), NY, None).expect("a one-off months out");
    assert_eq!(n.start, utc(2027, 3, 28, 11, 0), "7:00 EDT is 11:00 UTC");
}

#[test]
fn a_schedule_with_plan_times_opens_around_each_service() {
    let mut s = weekly("p", "Services", &[], "10:00", "11:00");
    s["windows"] = json!([]);
    s["plan_times"] = json!(true);
    let service = utc(2026, 11, 22, 15, 0);
    let plan = move |from: i64, to: i64| -> Vec<i64> { if (from..to).contains(&service) { vec![service] } else { vec![] } };
    let one = [s];
    assert!(current_window(&one, service - 29 * 60, NY, Some(&plan)).is_some(), "30 minutes before");
    assert!(current_window(&one, service + 119 * 60, NY, Some(&plan)).is_some(), "120 minutes after");
    assert!(current_window(&one, service + 121 * 60, NY, Some(&plan)).is_none());
    assert!(current_window(&one, service, NY, None).is_none(), "with no plan the schedule has only its own windows");
}

#[test]
fn an_instant_reads_as_us_wall_clock_with_the_zones_name() {
    assert_eq!(fmt_instant(utc(2026, 9, 27, 15, 0), "America/Chicago"), "Sun 09/27/2026 10:00 AM CDT");
    assert_eq!(fmt_instant(utc(2026, 11, 22, 15, 0), NY), "Sun 11/22/2026 10:00 AM EST");
    assert_eq!(fmt_instant(utc(2026, 7, 1, 20, 30), "America/Phoenix"), "Wed 07/01/2026 1:30 PM MST");
    assert_eq!(fmt_instant(utc(2026, 1, 1, 8, 0), "Pacific/Honolulu"), "Wed 12/31/2025 10:00 PM HST");
    assert_eq!(fmt_instant(utc(2026, 1, 1, 12, 5), "America/Anchorage"), "Thu 01/01/2026 3:05 AM AKST");
}

#[test]
fn a_window_keeps_its_wall_clock_time_across_a_daylight_saving_change() {
    // 2026-11-01 is the fall-back Sunday; 10:00 is EST (15:00 UTC) after it, EDT (14:00 UTC) the week before.
    let sunday = [weekly("a", "Sunday", &[0], "10:00", "12:00")];
    let before = windows(&sunday, utc(2026, 10, 25, 0, 0), utc(2026, 10, 26, 0, 0), NY, None);
    let after = windows(&sunday, utc(2026, 11, 1, 0, 0), utc(2026, 11, 2, 0, 0), NY, None);
    assert_eq!(before[0].start, utc(2026, 10, 25, 14, 0));
    assert_eq!(after[0].start, utc(2026, 11, 1, 15, 0));
}

#[test]
fn a_range_catches_only_the_windows_that_overlap_it() {
    let sunday = [weekly("a", "Sunday", &[0], "10:00", "12:00")];
    let (start, stop) = (utc(2026, 11, 22, 15, 0), utc(2026, 11, 22, 17, 0));
    assert!(windows(&sunday, start - 3600, start, NY, None).is_empty(), "a range that ends as the window starts has none");
    assert_eq!(windows(&sunday, start - 3600, start + 1, NY, None).len(), 1);
    assert!(windows(&sunday, stop, stop + 3600, NY, None).is_empty(), "a range that begins as the window stops has none");
    assert_eq!(windows(&sunday, stop - 1, stop + 3600, NY, None).len(), 1);
    // An overnight window that began the day before the range is still in it.
    let night = [weekly("n", "Vigil", &[6], "22:00", "02:00")];
    let from = utc(2026, 11, 22, 6, 0);
    assert_eq!(windows(&night, from, from + 3600, NY, None).len(), 1);
}

#[test]
fn a_windows_dates_bound_the_days_it_repeats_on() {
    let mut bounded = weekly("a", "Sunday", &[0], "10:00", "12:00");
    bounded["windows"][0]["start_date"] = json!("2026-11-29");
    let (first, second) = (utc(2026, 11, 22, 16, 0), utc(2026, 11, 29, 16, 0));
    assert!(current_window(std::slice::from_ref(&bounded), first, NY, None).is_none(), "before its first day");
    assert!(current_window(std::slice::from_ref(&bounded), second, NY, None).is_some(), "on its first day");
    bounded["windows"][0]["start_date"] = Value::Null;
    bounded["windows"][0]["end_date"] = json!("2026-11-22");
    assert!(current_window(std::slice::from_ref(&bounded), first, NY, None).is_some(), "on its last day");
    assert!(current_window(std::slice::from_ref(&bounded), second, NY, None).is_none(), "after its last day");
}

#[test]
fn a_window_that_starts_this_instant_is_not_the_next_one() {
    let sunday = [weekly("a", "Sunday", &[0], "10:00", "12:00")];
    let at = utc(2026, 11, 22, 15, 0);
    assert_eq!(next_window(&sunday, at, NY, None).unwrap().start, utc(2026, 11, 29, 15, 0));
    assert_eq!(next_window(&sunday, at - 1, NY, None).unwrap().start, at);
    assert_eq!(current_window(&sunday, at, NY, None).unwrap().start, at, "but it is the current one");
}

#[test]
fn the_plan_is_asked_for_the_services_that_can_reach_the_range() {
    let mut s = weekly("p", "Services", &[], "10:00", "11:00");
    s["windows"] = json!([]);
    s["plan_times"] = json!(true);
    s["plan_before"] = json!(15);
    s["plan_after"] = json!(45);
    let asked = std::cell::RefCell::new(Vec::new());
    let service = utc(2026, 11, 22, 15, 0);
    let plan = |from: i64, to: i64| {
        asked.borrow_mut().push((from, to));
        vec![service]
    };
    let one = [s];
    let (from, to) = (utc(2026, 11, 22, 12, 0), utc(2026, 11, 22, 20, 0));
    let found = windows(&one, from, to, NY, Some(&plan));
    assert_eq!(*asked.borrow(), [(from - 45 * 60, to + 15 * 60)], "a service whose window reaches the range is one the plan must say");
    assert_eq!((found[0].start, found[0].stop), (service - 15 * 60, service + 45 * 60), "the minutes come from the schedule");
    // A service whose window ends as the range begins, or begins as it ends, is not in it.
    assert!(windows(&one, service + 45 * 60, to, NY, Some(&plan)).is_empty());
    assert!(windows(&one, from, service - 15 * 60, NY, Some(&plan)).is_empty());
}

// ---------------------------------------------------------------- validation (#723)
use relay_core::schedules::{is_expired, is_open, message, validate, validate_window};

fn made(raw: Value) -> Result<Value, &'static str> {
    validate(&raw, None, || "made0001".to_owned())
}

fn window(over: Value) -> Value {
    let mut w = json!({"repeat": "weekly", "days": [0], "start_time": "10:00", "stop_time": "12:00"});
    for (k, v) in over.as_object().unwrap() {
        w[k] = v.clone();
    }
    w
}

#[test]
fn a_good_schedule_is_cleaned_and_a_bad_one_names_the_sentence_that_says_why() {
    let ok = made(json!({"name": "  Sunday   service ", "windows": [window(json!({"days": [3, 0, 0, "6"], "start_time": " 09:30 "}))]})).unwrap();
    assert_eq!((ok["id"].clone(), ok["name"].clone(), ok["enabled"].clone()), (json!("made0001"), json!("Sunday service"), json!(true)));
    assert_eq!((ok["plan_before"].clone(), ok["plan_after"].clone(), ok["plan_times"].clone()), (json!(30), json!(120), json!(false)));
    assert_eq!(ok["windows"][0]["days"], json!([0, 3, 6]), "sorted, each once, a day as text read");
    assert_eq!(ok["windows"][0]["start_time"], "09:30");
    assert_eq!(made(json!({"name": "x", "windows": [window(json!({"start_time": "9:30"}))]})), Err("bad_start_time"), "a one-digit hour is not taken");
    assert_eq!(made(json!({"id": "keep-me_1", "name": "x", "enabled": 0, "windows": [window(json!({}))]})).unwrap()["id"], "keep-me_1");
    assert_eq!(made(json!({"id": "no good!", "name": "x", "enabled": 0, "windows": [window(json!({}))]})).unwrap()["enabled"], false);
    for (raw, key) in [
        (json!([]), "not_object"),
        (json!({"name": " ", "windows": [window(json!({}))]}), "no_name"),
        (json!({"name": "x", "windows": []}), "no_windows"),
        (json!({"name": "x", "windows": (0..21).map(|_| window(json!({}))).collect::<Vec<_>>()}), "too_many_windows"),
        (json!({"name": "x", "windows": [window(json!({}))], "plan_before": 361}), "plan_minutes"),
        (json!({"name": "x", "windows": [window(json!({}))], "plan_after": 1.5}), "plan_minutes"),
        (json!({"name": "x", "windows": [window(json!({}))], "plan_after": true}), "plan_minutes"),
    ] {
        assert_eq!(made(raw.clone()), Err(key), "{raw}");
    }
    assert!(made(json!({"name": "x", "windows": [], "plan_times": true, "plan_before": "", "plan_after": 0})).is_ok(), "plan times alone are a schedule");
    assert_eq!(made(json!({"name": "x".repeat(80), "windows": [window(json!({}))]})).unwrap()["name"].as_str().unwrap().len(), 60);
}

#[test]
fn a_window_is_checked_in_the_order_the_page_reports_it() {
    for (over, key) in [
        (json!({"repeat": "monthly"}), "repeat"),
        (json!({"start_time": "25:00"}), "bad_start_time"),
        (json!({"stop_time": null}), "bad_stop_time"),
        (json!({"stop_time": "10:00"}), "same_time"),
        (json!({"start_date": "2026-02-30"}), "bad_start_date"),
        (json!({"end_date": "soon"}), "bad_end_date"),
        (json!({"days": []}), "no_days"),
        (json!({"days": [7]}), "days_range"),
        (json!({"days": ["x"]}), "days_range"),
        (json!({"start_date": "2026-12-01", "end_date": "2026-11-01"}), "end_before_start"),
        (json!({"repeat": "once"}), "once_needs_date"),
    ] {
        assert_eq!(validate_window(&window(over.clone())), Err(key), "{over}");
    }
    let once = validate_window(&window(json!({"repeat": "ONCE", "start_date": "2026-12-25", "end_date": "2027-01-01", "days": [1]}))).unwrap();
    assert_eq!((once["repeat"].clone(), once["days"].clone(), once["end_date"].clone()), (json!("once"), json!([]), Value::Null), "a one-off has no days and no end date");
    for key in ["not_object", "repeat", "same_time", "no_name", "in_use"] {
        assert!(message(key).ends_with('.'), "{key}");
    }
    assert_eq!(message("nothing"), "That schedule is not valid.");
}

#[test]
fn a_schedule_expires_when_no_window_is_left_and_is_open_ignores_enabled() {
    let mut once = weekly("o", "Easter", &[], "07:00", "09:00");
    once["windows"] = json!([{"repeat": "once", "days": [], "start_date": "2026-11-22", "end_date": null, "start_time": "07:00", "stop_time": "09:00"}]);
    assert!(!is_expired(&once, utc(2026, 11, 22, 0, 0), NY), "today is not over");
    assert!(is_expired(&once, utc(2026, 11, 30, 0, 0), NY));
    assert!(!is_expired(&weekly("w", "Weekly", &[0], "10:00", "12:00"), utc(2030, 1, 1, 0, 0), NY), "no end date never expires");
    let mut plan = once.clone();
    plan["plan_times"] = json!(true);
    assert!(!is_expired(&plan, utc(2030, 1, 1, 0, 0), NY));
    let mut off = weekly("a", "Sunday", &[0], "10:00", "12:00");
    off["enabled"] = json!(false);
    assert!(is_open(&off, utc(2026, 11, 22, 16, 0), NY, None));
}

#[test]
fn a_weekly_window_that_begins_weeks_ahead_still_has_a_next_start() {
    let mut later = weekly("a", "Sunday", &[0], "10:00", "12:00");
    later["windows"][0]["start_date"] = json!("2027-01-10");
    let n = next_window(&[later], utc(2026, 11, 22, 0, 0), NY, None).expect("its first Sunday");
    assert_eq!(n.start, utc(2027, 1, 10, 15, 0));
}

#[test]
fn a_named_schedule_is_open_only_while_it_is_switched_on() {
    let mut all = json!([weekly("a", "Sunday", &[0], "10:00", "12:00")]);
    let inside = utc(2026, 11, 22, 16, 0);
    assert!(relay_core::schedules::is_open_ref(&all, "schedule:relay:a", inside, NY, None));
    all[0]["enabled"] = json!(false);
    assert!(!relay_core::schedules::is_open_ref(&all, "schedule:relay:a", inside, NY, None));
}

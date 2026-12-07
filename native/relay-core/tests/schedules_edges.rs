#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! The edges of named schedules that mutation testing found nothing watching: each zone's offset, the two daylight-saving changes to
//! the minute, whether a schedule is open at a wall-clock time, refs, the one-line summaries, the refusal sentences and validation.

use relay_core::schedules::{fmt_date, find, is_expired, is_open, is_open_local, local_of_utc, localize, message, ref_id, summary, validate, validate_window, window_summary, windows, MAX_WINDOWS, PLAN_MAX};
use relay_core::timewin::Date;
use serde_json::{json, Value};

const NY: &str = "America/New_York";

/// UTC minutes since the epoch of a UTC date and time.
fn utc(y: i64, m: i64, d: i64, h: i64, min: i64) -> i64 {
    Date::new(y, m, d).days() * 1440 + h * 60 + min
}

fn local(utc_minutes: i64, tz: &str) -> (i64, i64, i64, i64) {
    let (d, minute) = local_of_utc(utc_minutes, tz);
    (d.y, d.m, d.d, minute)
}

#[test]
fn every_zone_has_its_own_offset_and_daylight_rule() {
    // (zone, the UTC hour of local noon in January, and in July)
    let zones = [
        (NY, 17, 16),
        ("America/Chicago", 18, 17),
        ("America/Denver", 19, 18),
        ("America/Phoenix", 19, 19),
        ("America/Los_Angeles", 20, 19),
        ("America/Anchorage", 21, 20),
        ("Pacific/Honolulu", 22, 22),
    ];
    for (tz, january, july) in zones {
        assert_eq!(localize(Date::new(2026, 1, 15), 12 * 60, tz), utc(2026, 1, 15, january, 0), "{tz} in January");
        assert_eq!(localize(Date::new(2026, 7, 15), 12 * 60, tz), utc(2026, 7, 15, july, 0), "{tz} in July");
    }
}

#[test]
fn spring_forward_skips_the_missing_hour_to_the_minute() {
    let d = Date::new(2026, 3, 8); // the second Sunday of March
    assert_eq!(localize(d, 119, NY), utc(2026, 3, 8, 6, 59), "01:59 is still EST");
    for minute in [120, 150, 179, 180] {
        assert_eq!(localize(d, minute, NY), utc(2026, 3, 8, 7, 0), "a time in the gap moves to 03:00 EDT ({minute})");
    }
    assert_eq!(localize(d, 181, NY), utc(2026, 3, 8, 7, 1));
    // 2027's change is a week later; the Sunday before it is still standard time.
    assert_eq!(localize(Date::new(2027, 3, 7), 150, NY), utc(2027, 3, 7, 7, 30), "02:30 EST a week before");
    assert_eq!(localize(Date::new(2027, 3, 14), 119, NY), utc(2027, 3, 14, 6, 59));
    assert_eq!(localize(Date::new(2027, 3, 14), 150, NY), utc(2027, 3, 14, 7, 0));
    assert_eq!(localize(Date::new(2026, 3, 1), 150, NY), utc(2026, 3, 1, 7, 30), "the first Sunday of March is not the change");
}

#[test]
fn fall_back_takes_the_first_of_the_repeated_hour() {
    let d = Date::new(2026, 11, 1); // the first Sunday of November
    assert_eq!(localize(d, 59, NY), utc(2026, 11, 1, 4, 59), "00:59 EDT");
    assert_eq!(localize(d, 90, NY), utc(2026, 11, 1, 5, 30), "01:30 happens twice; the first is EDT");
    assert_eq!(localize(d, 119, NY), utc(2026, 11, 1, 5, 59));
    assert_eq!(localize(d, 120, NY), utc(2026, 11, 1, 7, 0), "02:00 is EST");
    assert_eq!(localize(Date::new(2026, 11, 8), 90, NY), utc(2026, 11, 8, 6, 30), "a week later it is plain EST");
    assert_eq!(localize(Date::new(2027, 11, 7), 90, NY), utc(2027, 11, 7, 5, 30));
    assert_eq!(localize(Date::new(2027, 11, 7), 120, NY), utc(2027, 11, 7, 7, 0));
}

#[test]
fn a_utc_instant_reads_back_as_the_local_time_across_both_changes() {
    assert_eq!(local(utc(2026, 3, 8, 6, 59), NY), (2026, 3, 8, 119));
    assert_eq!(local(utc(2026, 3, 8, 7, 0), NY), (2026, 3, 8, 180));
    assert_eq!(local(utc(2026, 11, 1, 5, 59), NY), (2026, 11, 1, 119));
    assert_eq!(local(utc(2026, 11, 1, 6, 0), NY), (2026, 11, 1, 60), "the repeated hour: 01:00 EST");
    assert_eq!(local(utc(2026, 12, 31, 12, 0), "America/Phoenix"), (2026, 12, 31, 5 * 60));
    assert_eq!(local(utc(2026, 7, 1, 12, 0), "Pacific/Honolulu"), (2026, 7, 1, 2 * 60));
}

#[test]
fn a_ref_holds_a_short_id_of_letters_digits_dashes_and_underscores() {
    assert_eq!(ref_id("schedule:relay:abc_1-X"), Some("abc_1-X"));
    assert_eq!(ref_id(&format!("schedule:relay:{}", "a".repeat(32))).map(str::len), Some(32));
    assert_eq!(ref_id(&format!("schedule:relay:{}", "a".repeat(33))), None, "33 is too long");
    assert_eq!(ref_id("schedule:relay:"), None, "an empty id");
    assert_eq!(ref_id("schedule:relay:a b"), None);
    assert_eq!(ref_id("schedule:relay:a.b"), None);
    assert_eq!(ref_id("schedule:relay:a!"), None);
    assert_eq!(ref_id("abc"), None, "no prefix");
}

#[test]
fn find_takes_a_ref_or_a_bare_id() {
    let all = json!([{"id": "a", "name": "A"}, {"id": "b", "name": "B"}]);
    assert_eq!(find(&all, "schedule:relay:b").unwrap()["name"], "B");
    assert_eq!(find(&all, "a").unwrap()["name"], "A");
    assert!(find(&all, "z").is_none());
    assert!(find(&json!({"id": "a"}), "a").is_none(), "not a list");
}

fn weekly(days: &[i64], start: &str, stop: &str) -> Value {
    json!({"id": "s", "name": "S", "windows": [{"repeat": "weekly", "days": days, "start_date": null, "end_date": null, "start_time": start, "stop_time": stop}]})
}

fn open(s: &Value, date: Date, hour: i64, minute: i64) -> bool {
    is_open_local(s, date, hour * 60 + minute, NY)
}

#[test]
fn a_weekly_window_is_open_from_its_start_up_to_its_stop() {
    let s = weekly(&[0], "10:00", "12:00");
    let sunday = Date::new(2026, 11, 22);
    assert!(!open(&s, sunday, 9, 59));
    assert!(open(&s, sunday, 10, 0), "the start minute is inside");
    assert!(open(&s, sunday, 11, 59));
    assert!(!open(&s, sunday, 12, 0), "the stop minute is outside");
    assert!(!open(&s, sunday, 13, 0), "a normal window does not run on past its stop");
    assert!(!open(&s, Date::new(2026, 11, 23), 11, 0), "not on a Monday");
}

#[test]
fn an_overnight_window_began_the_day_before() {
    let s = weekly(&[6], "22:00", "02:00");
    let (saturday, sunday) = (Date::new(2026, 11, 21), Date::new(2026, 11, 22));
    assert!(!open(&s, saturday, 21, 59));
    assert!(open(&s, saturday, 23, 0));
    assert!(open(&s, sunday, 1, 0), "Saturday's window runs into Sunday");
    assert!(!open(&s, sunday, 2, 0));
    assert!(!open(&s, sunday, 22, 0), "Sunday is not one of its days");
}

#[test]
fn the_same_start_and_stop_is_a_whole_day() {
    let s = weekly(&[0, 1, 2, 3, 4, 5, 6], "10:00", "10:00");
    assert!(open(&s, Date::new(2026, 11, 22), 15, 0));
    assert!(open(&s, Date::new(2026, 11, 23), 9, 0), "still the day before's window");
}

#[test]
fn a_one_time_window_is_open_only_on_its_date() {
    let once = json!({"id": "o", "windows": [{"repeat": "once", "days": [], "start_date": "2026-11-22", "end_date": null, "start_time": "10:00", "stop_time": "12:00"}]});
    let day = Date::new(2026, 11, 22);
    assert!(open(&once, day, 11, 0));
    assert!(!open(&once, day, 12, 0));
    assert!(!open(&once, Date::new(2026, 11, 23), 11, 0));
    let night = json!({"id": "o", "windows": [{"repeat": "once", "days": [], "start_date": "2026-11-22", "end_date": null, "start_time": "22:00", "stop_time": "02:00"}]});
    assert!(open(&night, Date::new(2026, 11, 23), 1, 0), "it runs into the next morning");
}

#[test]
fn a_weekly_window_keeps_to_its_start_and_end_dates() {
    let mut s = weekly(&[0], "10:00", "12:00");
    s["windows"][0]["start_date"] = json!("2026-11-29");
    assert!(!open(&s, Date::new(2026, 11, 22), 11, 0), "before its start date");
    assert!(open(&s, Date::new(2026, 11, 29), 11, 0), "on its start date");
    let mut s = weekly(&[0], "10:00", "12:00");
    s["windows"][0]["end_date"] = json!("2026-11-22");
    assert!(open(&s, Date::new(2026, 11, 22), 11, 0), "on its end date");
    assert!(!open(&s, Date::new(2026, 11, 29), 11, 0), "after its end date");
}

#[test]
fn a_window_with_a_bad_time_is_skipped() {
    assert!(!open(&weekly(&[0], "soon", "12:00"), Date::new(2026, 11, 22), 11, 0));
    assert!(!open(&json!({"id": "x"}), Date::new(2026, 11, 22), 11, 0), "no windows");
}

#[test]
fn dates_and_windows_read_as_one_line() {
    assert_eq!(fmt_date("2026-11-22"), "11/22/2026");
    assert_eq!(fmt_date("2026-01-05"), "01/05/2026");
    assert_eq!(fmt_date("nope"), "");
    let line = |w: Value| window_summary(&w);
    let weekly = |days: Value, start: &str, stop: &str| json!({"repeat": "weekly", "days": days, "start_time": start, "stop_time": stop});
    assert_eq!(line(weekly(json!([0, 3]), "10:00", "12:00")), "Every Sun, Wed · 10:00 AM – 12:00 PM");
    assert_eq!(line(weekly(json!([0, 1, 2, 3, 4, 5, 6]), "10:00", "12:00")), "Every day · 10:00 AM – 12:00 PM");
    assert_eq!(line(weekly(json!([6]), "22:00", "02:00")), "Every Sat · 10:00 PM – 2:00 AM (next day)");
    assert_eq!(line(json!({"repeat": "once", "start_date": "2026-11-22", "start_time": "10:00", "stop_time": "12:00"})), "Once on 11/22/2026 · 10:00 AM – 12:00 PM");
    let mut w = weekly(json!([0]), "10:00", "12:00");
    w["start_date"] = json!("2026-11-22");
    assert_eq!(line(w.clone()), "Every Sun · 10:00 AM – 12:00 PM, from 11/22/2026");
    w["end_date"] = json!("2026-12-31");
    assert_eq!(line(w.clone()), "Every Sun · 10:00 AM – 12:00 PM, 11/22/2026 to 12/31/2026");
    w["start_date"] = json!("");
    assert_eq!(line(w.clone()), "Every Sun · 10:00 AM – 12:00 PM, until 12/31/2026", "an empty date is no date");
    w["end_date"] = json!("");
    assert_eq!(line(w), "Every Sun · 10:00 AM – 12:00 PM", "two empty dates");
}

#[test]
fn a_schedules_summary_joins_its_windows_and_the_plan_times() {
    let mut s = weekly(&[0], "10:00", "12:00");
    s["windows"].as_array_mut().unwrap().push(json!({"repeat": "weekly", "days": [3], "start_time": "19:00", "stop_time": "21:00"}));
    assert_eq!(summary(&s), "Every Sun · 10:00 AM – 12:00 PM; Every Wed · 7:00 PM – 9:00 PM");
    s["plan_times"] = json!(true);
    s["plan_before"] = json!(30);
    s["plan_after"] = json!(120);
    assert!(summary(&s).ends_with("; Planning Center service times (30 min before to 120 min after)"));
}

#[test]
fn each_refusal_key_has_its_own_sentence() {
    assert_eq!(message("once_needs_date"), "A one-time window needs a date.");
    assert_eq!(message("bad_stop_time"), "Stop time is not a valid time.");
    assert_eq!(message("bad_end_date"), "End date is not a valid date.");
    assert_eq!(message("too_many_windows"), "A schedule can have at most 20 windows.");
    assert_eq!(message("not_found"), "That schedule is gone.");
    assert_eq!(message("something else"), "That schedule is not valid.");
}

fn window(extra: Value) -> Value {
    let mut w = json!({"days": [1], "start_time": "09:00", "stop_time": "10:00"});
    for (k, v) in extra.as_object().unwrap() {
        w[k] = v.clone();
    }
    w
}

#[test]
fn a_window_whose_dates_meet_is_one_day_long_and_valid() {
    let same = window(json!({"start_date": "2026-11-22", "end_date": "2026-11-22"}));
    assert_eq!(validate_window(&same).unwrap()["end_date"], "2026-11-22");
    let backwards = window(json!({"start_date": "2026-11-23", "end_date": "2026-11-22"}));
    assert_eq!(validate_window(&backwards), Err("end_before_start"));
}

#[test]
fn only_a_missing_repeat_means_weekly() {
    // `{}` is empty, so it is no repeat at all; `{"a": 1}` is something that is not weekly or once.
    assert_eq!(validate_window(&window(json!({"repeat": {}}))).unwrap()["repeat"], "weekly");
    assert_eq!(validate_window(&window(json!({"repeat": {"a": 1}}))), Err("repeat"));
    assert_eq!(validate_window(&window(json!({"repeat": ""}))).unwrap()["repeat"], "weekly");
    assert_eq!(validate_window(&window(json!({"repeat": "monthly"}))), Err("repeat"));
}

fn plan(before: Value, after: Value) -> Result<Value, &'static str> {
    validate(&json!({"name": "S", "windows": [], "plan_times": true, "plan_before": before, "plan_after": after}), None, || "new".to_owned())
}

#[test]
fn plan_minutes_are_whole_numbers_from_zero_to_six_hours() {
    assert_eq!(PLAN_MAX, 360);
    let ok = plan(json!(45), json!(0)).unwrap();
    assert_eq!((ok["plan_before"].as_i64(), ok["plan_after"].as_i64()), (Some(45), Some(0)));
    let top = plan(json!(360), json!(360)).unwrap();
    assert_eq!(top["plan_before"], 360);
    assert_eq!(plan(json!(361), json!(0)), Err("plan_minutes"));
    assert_eq!(plan(json!(0), json!(-1)), Err("plan_minutes"));
    assert_eq!(plan(json!(1.5), json!(0)), Err("plan_minutes"));
    assert_eq!(plan(json!("10"), json!(0)), Err("plan_minutes"));
    let default = plan(Value::Null, json!("")).unwrap();
    assert_eq!((default["plan_before"].as_i64(), default["plan_after"].as_i64()), (Some(30), Some(120)));
}

#[test]
fn every_refusal_key_has_a_sentence() {
    let all = [
        ("not_object", "A schedule must be an object."),
        ("repeat", "Repeat must be weekly or once."),
        ("zone", "Pick a US time zone."),
        ("same_time", "Start and stop time must differ."),
        ("days_range", "Days must be 0 (Sunday) to 6 (Saturday)."),
        ("no_days", "Pick at least one day of the week."),
        ("end_before_start", "End date is before the start date."),
        ("bad_start_time", "Start time is not a valid time."),
        ("bad_start_date", "Start date is not a valid date."),
        ("no_windows", "Add a window, or use the Planning Center plan times."),
        ("plan_minutes", "Minutes before and after a service time are whole numbers from 0 to 360."),
        ("no_name", "Give the schedule a name."),
        ("in_use", "That schedule is still used; pick another one there first."),
    ];
    for (key, sentence) in all {
        assert_eq!(message(key), sentence, "{key}");
    }
}

#[test]
fn a_value_is_empty_or_not_the_way_python_counts_it() {
    // An empty list is no repeat at all; a list with something in it is a repeat that is neither weekly nor once.
    assert_eq!(validate_window(&window(json!({"repeat": []}))).unwrap()["repeat"], "weekly");
    assert_eq!(validate_window(&window(json!({"repeat": ["x"]}))), Err("repeat"));
    // A number is read as its text; null and zero are nothing.
    let named = |name: Value| validate(&json!({"name": name, "windows": [], "plan_times": true}), None, || "n".to_owned());
    assert_eq!(named(json!(5)).unwrap()["name"], "5");
    assert_eq!(named(json!(0)), Err("no_name"));
    assert_eq!(named(Value::Null), Err("no_name"));
}

#[test]
fn days_may_be_given_as_booleans_numbers_or_text() {
    let days = |d: Value| validate_window(&window(json!({"days": d}))).map(|w| w["days"].clone());
    assert_eq!(days(json!([true, false])).unwrap(), json!([0, 1]));
    assert_eq!(days(json!([3, "5", 2.9])).unwrap(), json!([2, 3, 5]));
    assert_eq!(days(json!(["x"])), Err("days_range"));
    assert_eq!(days(json!([7])), Err("days_range"));
    assert_eq!(days(json!([null])), Err("days_range"));
    assert_eq!(days(json!([])), Err("no_days"));
}

#[test]
fn a_schedule_may_have_twenty_windows_and_not_twenty_one() {
    let with = |n: usize| validate(&json!({"name": "S", "windows": vec![window(json!({})); n]}), None, || "n".to_owned());
    assert!(with(MAX_WINDOWS).is_ok());
    assert_eq!(with(MAX_WINDOWS + 1), Err("too_many_windows"));
}

fn on(mut s: Value) -> Value {
    s["enabled"] = json!(true);
    s
}

#[test]
fn a_window_that_has_just_ended_is_not_in_the_range_that_starts_when_it_ends() {
    let s = on(weekly(&[0], "10:00", "12:00")); // Sunday 2026-11-22, 15:00 to 17:00 UTC
    let stop = utc(2026, 11, 22, 17, 0) * 60;
    assert!(windows(std::slice::from_ref(&s), stop, stop + 3600, NY, None).is_empty());
    assert_eq!(windows(&[s], stop - 1, stop + 3600, NY, None).len(), 1, "a second earlier it is still open");
}

#[test]
fn a_schedule_is_expired_when_no_window_is_left() {
    let mut once = on(json!({"id": "o", "windows": [{"repeat": "once", "days": [], "start_date": "2026-11-22", "end_date": null, "start_time": "10:00", "stop_time": "12:00"}]}));
    let after = utc(2026, 11, 23, 0, 0) * 60;
    let before = utc(2026, 11, 20, 0, 0) * 60;
    assert!(is_expired(&once, after, NY));
    assert!(!is_expired(&once, before, NY));
    let mut ends = on(weekly(&[0], "10:00", "12:00"));
    ends["windows"][0]["end_date"] = json!("2026-11-22");
    assert!(is_expired(&ends, after, NY));
    assert!(!is_expired(&ends, before, NY));
    assert!(!is_expired(&on(weekly(&[0], "10:00", "12:00")), after, NY), "a weekly window with no end never expires");
    once["plan_times"] = json!(true);
    assert!(!is_expired(&once, after, NY), "plan times never expire");
}

#[test]
fn is_open_asks_the_clock_and_ignores_the_enabled_flag() {
    let mut s = weekly(&[0], "10:00", "12:00");
    s["enabled"] = json!(false);
    assert!(is_open(&s, utc(2026, 11, 22, 16, 0) * 60, NY, None), "enabled or not, the caller decides");
    assert!(!is_open(&s, utc(2026, 11, 22, 18, 0) * 60, NY, None));
}

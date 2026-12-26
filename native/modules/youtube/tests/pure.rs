#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The parts that need no network: `test_youtube.py`'s "settings: cleaned" and `test_youtube_schedule.py`'s pure sections (settings are cleaned, when services
//! are, which broadcast an episode gets).

use relay_core::schedules::localize;
use relay_core::timewin::Date;
use relay_module_youtube::schedule::{pick, plan_start, rule_times, same_slot, title_for, Cand, Problem, Svc};
use relay_module_youtube::settings::{clean_created, clean_links, clean_schedule, clean_settings, default_schedule, defaults, new_id, public};
use serde_json::{json, Value};

const TZ: &str = "America/New_York";

/// Epoch seconds of a wall-clock time in New York.
fn ts(y: i64, m: i64, d: i64, h: i64, mi: i64) -> f64 {
    (localize(Date::new(y, m, d), h * 60 + mi, TZ) * 60) as f64
}

fn link(over: Value) -> Value {
    let mut base = json!({"id": "l1", "channel_id": "25769", "channel": "Live", "episode_id": "533082", "episode": "Sunday Morning", "slot": ts(2026, 11, 15, 10, 0), "match": "date", "video": "", "auto": true});
    for (k, v) in over.as_object().unwrap() {
        base[k] = v.clone();
    }
    base
}

fn cand(id: &str, start: f64) -> Cand {
    Cand { id: id.into(), title: id.into(), start: Some(start), privacy: "public".into(), bound: true, live: false }
}

#[test]
fn settings_are_cleaned_and_the_browser_never_sees_a_secret() {
    let s = clean_settings(&json!({"live_s": 5, "idle_s": "99999", "client_id": " x.apps.googleusercontent.com ", "account": 3}));
    assert_eq!((&s["live_s"], &s["idle_s"]), (&json!(30), &json!(3600)), "bounds");
    assert_eq!(s["client_id"], json!("x.apps.googleusercontent.com"), "trimmed");
    assert_eq!(s["account"], json!(""), "a non-string account is dropped");
    assert_eq!(clean_settings(&Value::Null), defaults(), "defaults");
    assert_eq!(defaults(), json!({"account": "", "client_id": "", "client_secret": "", "live_s": 60, "idle_s": 600,
        "schedule": {"on": false, "privacy": "public", "stream_id": "", "stream_name": "", "title": "{name} · {date}", "description": "", "days_ahead": 7, "plan_types": [], "rules": [], "days_from": "sunday"},
        "links": [], "created": {}, "expected": {"id": "", "title": "", "start": 0.0, "encoder": ""}}), "the defaults are Python's, key for key, and no expected stream");
    let p = public(&json!({"account": "{tokens}", "client_secret": "shh", "client_id": "", "live_s": 60, "idle_s": 600, "schedule": {}, "links": [], "created": {}}));
    assert!(p.get("account").is_none() && p.get("client_secret").is_none(), "no account, no secret");
    assert_eq!(p["client_secret_set"], json!(true), "only whether a secret is set");
    assert!(["schedule", "links", "created"].iter().all(|k| p.get(k).is_none()), "the general read leaves the schedule to its own route");
}

#[test]
fn the_schedule_is_cleaned_and_old_days_are_renumbered_once() {
    let s = clean_schedule(&json!({"on": "yes", "privacy": "secret", "days_ahead": 99, "stream_id": "a b", "plan_types": ["12", "x/../1", 5], "title": "",
        "rules": [{"day": 6, "time": "9:30", "name": " Sunday "}, {"day": 7, "time": "10:00"}, {"day": 1, "time": "25:00"}, "junk"]}));
    assert_eq!(s["on"], json!(false), "on only when true");
    assert_eq!(s["privacy"], json!("public"), "privacy falls back");
    assert_eq!(s["days_ahead"], json!(14), "days clamped");
    assert_eq!(s["stream_id"], json!(""), "a stream id with a space is dropped");
    assert_eq!(s["plan_types"], json!(["12"]), "only numeric plan types");
    assert_eq!(s["title"], json!("{name} · {date}"), "a blank title gets the default");
    let rules: Vec<(i64, &str, &str)> = s["rules"].as_array().unwrap().iter().map(|r| (r["day"].as_i64().unwrap(), r["time"].as_str().unwrap(), r["name"].as_str().unwrap())).collect();
    assert_eq!(rules, [(0, "09:30", "Sunday")], "one good rule, time padded; saved before #522, so Sunday 6 (from Monday) is renumbered 0");
    assert_eq!(s["days_from"], json!("sunday"), "marked as counted from Sunday");
    let again: Vec<i64> = clean_schedule(&s)["rules"].as_array().unwrap().iter().map(|r| r["day"].as_i64().unwrap()).collect();
    assert_eq!(again, [0], "cleaning again does not renumber twice");
    let fresh = clean_schedule(&json!({"days_from": "sunday", "rules": [{"day": 0, "time": "09:00", "name": "Sun"}, {"day": 6, "time": "18:00", "name": "Sat"}]}));
    assert_eq!(fresh["rules"].as_array().unwrap().iter().map(|r| r["day"].as_i64().unwrap()).collect::<Vec<_>>(), [0, 6], "days saved from Sunday are kept");
    assert!(!s["rules"][0]["id"].as_str().unwrap().is_empty(), "the rule got an id");
    assert_eq!(clean_schedule(&Value::Null), default_schedule(), "no settings is the default");
    assert_eq!(clean_schedule(&json!({"days_ahead": "3", "stream_id": "key_1-a"}))["days_ahead"], json!(3), "a number as text is read");
    assert_eq!(clean_schedule(&json!({"days_from": "sunday", "stream_id": "key_1-a"}))["stream_id"], json!("key_1-a"));
}

#[test]
fn links_and_what_was_created_are_checked() {
    let links = clean_links(&json!([link(json!({"match": "bogus", "video": "bad id!"})), {"channel_id": "1/2", "episode_id": "3"}, link(json!({"id": "l2", "auto": false}))]));
    let links = links.as_array().unwrap();
    assert_eq!(links.len(), 2, "bad links dropped");
    assert_eq!(links[0]["match"], json!("date"), "a bad match falls back to date");
    assert_eq!(links[0]["video"], json!(""), "a bad video id is dropped");
    assert_eq!(links[1]["auto"], json!(false), "auto off is kept");
    assert_eq!(clean_links(&json!((0..30).map(|_| link(json!({}))).collect::<Vec<_>>())).as_array().unwrap().len(), 10, "at most ten");
    assert_eq!(
        clean_created(&json!({"plan:1": {"id": "abcdefgh", "at": 5}, "rule:x:2026-1-1": {"id": "abcdefgh", "at": 5}, "plan:2": {"id": "no", "at": 1}, "rule:ab:2026-11-22": {"id": "abcdefgh", "at": 6.5, "made": true}}),),
        json!({"plan:1": {"id": "abcdefgh", "at": 5.0, "made": false}, "rule:ab:2026-11-22": {"id": "abcdefgh", "at": 6.5, "made": true}}),
        "created keys and ids are checked"
    );
    let id = new_id();
    assert!(id.len() == 8 && id.bytes().all(|b| b.is_ascii_hexdigit()), "a new id is eight hex digits: {id}");
}

#[test]
fn when_services_are() {
    let now = ts(2026, 11, 17, 12, 0); // a Tuesday
    let rules = clean_schedule(&json!({"rules": [{"id": "sun", "day": 6, "time": "10:00", "name": "Sunday"}, {"id": "tue", "day": 1, "time": "09:00", "name": "Prayer"}]}));
    let rules = rules["rules"].as_array().unwrap();
    let got = rule_times(rules, now, 7, TZ);
    assert_eq!(got.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), ["rule:sun:2026-11-22", "rule:tue:2026-11-24"], "Sunday this week; Tuesday's has passed, next Tuesday is in the week");
    assert_eq!(got[0].start, ts(2026, 11, 22, 10, 0), "local time");
    let late = rule_times(rules, ts(2026, 11, 21, 12, 0), 1, TZ);
    assert_eq!(late.len(), 1, "a service the day after tomorrow's start is within the days ahead only up to now + days");

    // A service starting this very second has started; one exactly `days` ahead is still within the days ahead.
    let at_the_hour = rule_times(rules, ts(2026, 11, 22, 10, 0), 7, TZ);
    assert_eq!(at_the_hour.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), ["rule:sun:2026-11-29", "rule:tue:2026-11-24"], "now is not before now; a week from now is within a week");

    assert_eq!(plan_start(&json!({"times": [{"type": "rehearsal", "starts_at": 5.0}, {"type": "service", "starts_at": 9.0}]})), Some(9.0), "plan start: the service time");
    assert_eq!(plan_start(&json!({"times": [{"type": "rehearsal", "starts_at": 5.0}]})), Some(5.0), "plan start: the first time when none is a service");
    assert_eq!(plan_start(&json!({"times": [], "sort_date": 7.0})), Some(7.0), "plan start: the sort date with no times");
    assert_eq!(plan_start(&json!({"times": []})), None);

    let svc = |name: &str, start: f64| Svc { key: "k".into(), name: name.into(), start, title: String::new() };
    assert_eq!(title_for("{name} · {date} {time}", &svc("Sunday", ts(2026, 11, 22, 10, 0)), TZ), "Sunday · November 22, 2026 10:00 AM", "title");
    assert_eq!(title_for("{time}", &svc("S", ts(2026, 11, 22, 21, 5)), TZ), "9:05 PM");
    assert_eq!(title_for("{time}", &svc("S", ts(2026, 11, 22, 0, 30)), TZ), "12:30 AM");
    assert_eq!(title_for("{time}", &svc("S", ts(2026, 11, 22, 12, 0)), TZ), "12:00 PM");
    assert_eq!(title_for(&"x".repeat(300), &svc("S", now), TZ).chars().count(), 100, "a title is at most 100 characters");
    assert_eq!(title_for("{title} {nope} {", &Svc { title: "Advent 1".into(), ..svc("Sunday", now) }, TZ), "Advent 1 {nope} {", "an unknown word stays as written; the plan's title fills {{title}}");
    assert_eq!(title_for("   ", &svc("Sunday", now), TZ), "Sunday", "nothing left: the service's name");
    assert_eq!(title_for("{name}{name}", &svc("{date}", now), TZ), "{date}{date}", "what is filled in is not filled in again");
}

#[test]
fn which_broadcast_an_episode_gets() {
    let now = ts(2026, 11, 17, 12, 0);
    let c = [cand("wedwedwed1", ts(2026, 11, 18, 19, 0)), cand("sunsunsun1", ts(2026, 11, 22, 10, 0)), cand("sunsunsun2", ts(2026, 11, 29, 10, 0))];
    let id = |l: Value| pick(&l, &c, TZ, now).map(|b| b.id);
    assert_eq!(id(link(json!({}))), Some("sunsunsun1".into()), "recurring episode (last week's time): the next Sunday at 10");
    assert_eq!(id(link(json!({"slot": ts(2026, 11, 11, 19, 0)}))), Some("wedwedwed1".into()), "Wednesday episode");
    assert_eq!(id(link(json!({"slot": ts(2026, 11, 29, 10, 30)}))), Some("sunsunsun2".into()), "an episode time ahead must be that day");
    assert_eq!(id(link(json!({"slot": ts(2026, 11, 13, 7, 0)}))), None, "no match");
    assert_eq!(id(link(json!({"slot": 0.0}))), None, "no time to match");
    assert_eq!(id(link(json!({"match": "next"}))), Some("wedwedwed1".into()), "next");
    assert_eq!(id(link(json!({"match": "manual", "video": "sunsunsun2"}))), Some("sunsunsun2".into()), "manual");
    assert_eq!(id(link(json!({"match": "manual", "video": "gonegone12"}))), Some("gonegone12".into()), "manual, not listed any more, still that one");
    assert_eq!(id(link(json!({"match": "manual", "video": ""}))), None);
    assert!(!same_slot(ts(2026, 11, 22, 10, 0), ts(2026, 11, 14, 10, 0), TZ, now), "a different weekday is not the same slot");
    assert!(same_slot(ts(2026, 11, 22, 23, 30), ts(2026, 11, 15, 0, 30), TZ, now), "a time near midnight is measured the short way round");
}

#[test]
fn a_broadcast_is_shown_to_the_page_with_its_watch_link() {
    let b = Cand { id: "abcdefgh".into(), title: "Sunday".into(), start: Some(5.0), privacy: "public".into(), bound: true, live: false };
    assert_eq!(b.to_json(), json!({"id": "abcdefgh", "title": "Sunday", "start": 5.0, "privacy": "public", "watch": "https://www.youtube.com/watch?v=abcdefgh", "bound": true, "live": false}));
}

#[test]
fn a_problem_has_a_fixed_sentence() {
    assert_eq!(Problem::key("nope").words(), Problem::key("other").words(), "an unknown key is 'other'");
    assert_eq!(Problem::SignIn.words(), "YouTube needs signing in again. Press Connect.");
    assert_eq!(Problem::Unreachable.words(), "Relay could not reach YouTube or got no answer. It will try again.");
    for (key, words) in [
        ("unreachable", "Relay could not reach YouTube or got no answer. It will try again."),
        ("sign_in", "YouTube needs signing in again. Press Connect."),
        ("refused", "YouTube refused Relay's sign-in. Relay will try again."),
        ("quota", "YouTube's daily allowance for Relay is used up. Scheduling comes back after midnight Pacific time."),
        ("permission", "YouTube did not give Relay permission to schedule. Press Connect again and allow it."),
        ("not_enabled", "This channel cannot go live yet (live streaming is not switched on in YouTube Studio)."),
        ("no_id", "YouTube did not say which broadcast it created."),
        ("other", "YouTube did not answer as expected. Relay will try again."),
    ] {
        assert_eq!(Problem::key(key).words(), words, "{key}");
    }
}

#[test]
fn how_close_a_broadcast_must_be_to_an_episodes_time() {
    let now = ts(2026, 11, 17, 12, 0);
    let ahead = ts(2026, 11, 29, 10, 0); // a time still ahead: the very day, within two hours
    for (minutes, want) in [(0, true), (90, true), (-90, true), (119, true), (-119, true), (121, false), (-121, false), (24 * 60, false)] {
        assert_eq!(same_slot(ahead + f64::from(minutes) * 60.0, ahead, TZ, now), want, "{minutes} minutes from a time ahead");
    }
    let past = ts(2026, 11, 8, 10, 0); // last week's time on a recurring episode: the same weekday and time of day
    let sunday = |h: i64, m: i64| ts(2026, 11, 22, h, m);
    for (start, want) in [(sunday(10, 0), true), (sunday(11, 30), true), (sunday(8, 30), true), (sunday(11, 59), true), (sunday(12, 1), false), (sunday(7, 59), false), (ts(2026, 11, 23, 10, 0), false)] {
        assert_eq!(same_slot(start, past, TZ, now), want);
    }
}

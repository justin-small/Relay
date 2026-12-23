//! Automation rules (#933): what a saved rule may look like, when one is set off, and the limits that stop them.

use std::collections::BTreeMap;

use relay_core::automation::{clean_rule, matches, Limiter, Moment, MAX_HOPS, MAX_PER_WINDOW};
use relay_core::timewin::Date;
use serde_json::{json, Value};

fn rule(changes: Value) -> Value {
    let mut raw = json!({"name": "Sermon", "trigger": {"kind": "plan.item", "value": "Sermon"}, "actions": [{"action": "obs.scene", "value": "Message"}]});
    for (k, v) in changes.as_object().into_iter().flatten() {
        raw[k] = v.clone();
    }
    raw
}

fn cleaned(changes: Value) -> Value {
    clean_rule(&rule(changes), || "made".to_owned()).unwrap_or_default()
}

#[test]
fn a_rule_is_given_an_id_and_bounds() {
    let r = cleaned(json!({"cooldown_s": 0, "when": {"days": [6, 0, 0, 9]}}));
    assert_eq!((r["id"].as_str(), r["enabled"].as_bool(), r["cooldown_s"].as_i64()), (Some("made"), Some(true), Some(1)));
    assert_eq!(r["when"]["days"], json!([0, 6]));
    for bad in [
        json!({"name": " "}),
        json!({"trigger": {"kind": ""}}),
        json!({"actions": []}),
        json!({"actions": [{"action": "Not An Id"}]}),
        json!({"when": {"from": "09:00"}}),
        json!({"when": {"from": "09:00", "to": "09:00"}}),
        json!({"when": {"only": "sometimes"}}),
        json!({"when": {"last": {"kind": "obs.scene"}}}),
    ] {
        assert!(clean_rule(&rule(bad.clone()), || "x".to_owned()).is_err(), "{bad}");
    }
}

#[test]
fn a_rule_is_set_off_only_when_every_condition_holds() {
    let last = BTreeMap::from([("presentation.up".to_owned(), "Amazing Grace".to_owned())]);
    // 2026-12-13 is a Sunday.
    let at = |rehearsal, day, minute| Moment { rehearsal, date: Date::new(2026, 12, day), minute, last: &last };
    let sunday_morning = at(false, 13, 10 * 60);
    assert!(matches(&cleaned(json!({})), "plan.item", "  sermon ", &sunday_morning), "names are compared folded");
    assert!(!matches(&cleaned(json!({})), "plan.item", "Welcome", &sunday_morning));
    assert!(!matches(&cleaned(json!({})), "slide.tag", "Sermon", &sunday_morning));
    assert!(!matches(&cleaned(json!({"enabled": false})), "plan.item", "Sermon", &sunday_morning));
    assert!(matches(&cleaned(json!({"trigger": {"kind": "plan.item", "value": ""}})), "plan.item", "Anything", &sunday_morning));
    let service = cleaned(json!({"when": {"only": "service"}}));
    assert!(matches(&service, "plan.item", "Sermon", &sunday_morning) && !matches(&service, "plan.item", "Sermon", &at(true, 13, 600)));
    let window = cleaned(json!({"when": {"days": [0], "from": "23:00", "to": "01:00"}}));
    assert!(matches(&window, "plan.item", "Sermon", &at(false, 14, 30)), "a window over midnight belongs to Sunday");
    assert!(!matches(&window, "plan.item", "Sermon", &sunday_morning));
    let after = cleaned(json!({"when": {"last": {"kind": "presentation.up", "value": "amazing grace"}}}));
    assert!(matches(&after, "plan.item", "Sermon", &sunday_morning));
    let other = cleaned(json!({"when": {"last": {"kind": "presentation.up", "value": "Other"}}}));
    assert!(!matches(&other, "plan.item", "Sermon", &sunday_morning));
}

#[test]
fn the_limits_stop_repeats_floods_and_loops() {
    let mut l = Limiter::default();
    assert!(l.allow("a", 5, 0, 0.0).is_ok());
    assert!(l.allow("a", 5, 0, 4.9).is_err(), "too soon");
    assert!(l.allow("a", 5, 0, 5.0).is_ok());
    assert!(l.allow("b", 1, MAX_HOPS, 6.0).is_err(), "too deep");
    let mut l = Limiter::default();
    for i in 0..MAX_PER_WINDOW {
        assert!(l.allow(&format!("r{i}"), 1, 0, 0.0).is_ok());
    }
    assert!(l.allow("one more", 1, 0, 59.0).is_err(), "too many in a minute");
    assert!(l.allow("one more", 1, 0, 60.0).is_ok());
}

#[test]
fn an_action_value_longer_than_a_command_takes_is_refused_not_cut() {
    let long = |n: usize| clean_rule(&rule(json!({"actions": [{"action": "obs.scene", "value": "x".repeat(n)}]})), || "x".to_owned());
    assert_eq!(long(300).ok().and_then(|r| r["actions"][0]["value"].as_str().map(str::len)), Some(300));
    assert_eq!(long(501), Err("An action's value can be at most 500 characters."));
}

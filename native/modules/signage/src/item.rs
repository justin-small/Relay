//! One playlist item: what the admin page may save (#205), and the dates that limit it. Which days and times it shows is a named
//! schedule's to say (#818). Pure functions.

use relay_core::schedules;
use relay_core::timewin::Date;
use serde_json::{Map, Value};

use crate::store::{clean_date, invalid, Result};

/// The source of a countdown item (#820); its `ref` is a named schedule.
pub const COUNTDOWN: &str = "countdown";
const TEXT_MAX: usize = 120;
const WINDOW_MAX_MIN: i64 = 7 * 24 * 60;

/// The columns of one item.
pub struct Item {
    pub source: String,
    pub reference: String,
    pub duration_s: f64,
    pub start_date: String,
    pub end_date: String,
    pub transition: String,
    pub fit: String,
    /// The named schedule the item shows on; empty is always.
    pub schedule_ref: String,
    pub heading: String,
    pub zero_text: String,
    pub window_min: i64,
}

fn source_ok(source: &str) -> bool {
    let b = source.as_bytes();
    b.len() <= 41 && b.first().is_some_and(u8::is_ascii_lowercase) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

fn line(raw: &Map<String, Value>, key: &str) -> String {
    raw.get(key).and_then(Value::as_str).map_or_default(|s| s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(TEXT_MAX).collect())
}

fn window_of(raw: &Map<String, Value>) -> Result<i64> {
    let read = match raw.get("window_min") {
        None | Some(Value::Null) => Some(60),
        Some(v) => v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())),
    };
    let Some(minutes) = read.filter(|m| (1..=WINDOW_MAX_MIN).contains(m)) else { return invalid("Show a countdown from 1 minute to 7 days before.") };
    Ok(minutes)
}

/// Validate an item from the admin page or a module.
pub fn clean(raw: &Value, media_ids: &[String]) -> Result<Item> {
    let Some(raw) = raw.as_object() else { return invalid("Each item must be an object.") };
    let source = match raw.get("source") {
        None | Some(Value::Null) => "media".to_owned(),
        Some(Value::String(s)) if s.is_empty() => "media".to_owned(),
        Some(v) => v.as_str().map_or_else(|| v.to_string(), str::to_owned),
    };
    let reference = raw.get("ref").map_or_default(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned));
    if !source_ok(&source) || reference.is_empty() || reference.chars().count() > 500 {
        return invalid("An item has no file or source.");
    }
    if source == "media" && !media_ids.contains(&reference) {
        return invalid("An item names a file that is not in the library.");
    }
    // A deleted schedule's countdown may stay in a saved playlist: it is skipped, and the editor says so.
    if source == COUNTDOWN && schedules::ref_id(&reference).is_none() {
        return invalid("Choose a schedule to count down to.");
    }
    let duration_s = match raw.get("duration_s") {
        None => 10.0,
        Some(Value::Null | Value::Bool(false)) => 0.0,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse::<f64>().or_else(|_| invalid("A duration must be a number of seconds.").map(|(): ()| 0.0))?,
        Some(_) => return invalid("A duration must be a number of seconds."),
    };
    if !(0.0..=86400.0).contains(&duration_s) {
        return invalid("A duration must be between 0 seconds and a day.");
    }
    let start_date = clean_date(raw.get("start_date").unwrap_or(&Value::Null))?;
    let end_date = clean_date(raw.get("end_date").unwrap_or(&Value::Null))?;
    if !start_date.is_empty() && !end_date.is_empty() && end_date < start_date {
        return invalid("An item ends before it starts.");
    }
    let pick = |key: &str, default: &str| match raw.get(key) {
        None | Some(Value::Null) => default.to_owned(),
        Some(Value::String(s)) if s.is_empty() => default.to_owned(),
        Some(v) => v.as_str().unwrap_or("?").to_owned(),
    };
    let (transition, fit) = (pick("transition", "fade"), pick("fit", "fit"));
    if !["cut", "fade"].contains(&transition.as_str()) || !["fit", "fill"].contains(&fit.as_str()) {
        return invalid("Transition is cut or fade, and fit is fit or fill.");
    }
    let schedule_ref = line(raw, "schedule_ref");
    // A deleted schedule's item may stay in a saved playlist: it is skipped, and the editor says so.
    if !schedule_ref.is_empty() && schedules::ref_id(&schedule_ref).is_none() {
        return invalid("Choose a schedule, or always.");
    }
    Ok(Item { source, reference, duration_s, start_date, end_date, transition, fit, schedule_ref, heading: line(raw, "heading"), zero_text: line(raw, "zero_text"), window_min: window_of(raw)? })
}

fn text<'a>(it: &'a Value, key: &str) -> &'a str {
    it[key].as_str().unwrap_or("")
}

/// Why the item's dates keep it off screens on `date`, or `None` when they do not.
pub fn outside_dates(it: &Value, date: Date) -> Option<String> {
    let (from, to) = (text(it, "start_date"), text(it, "end_date"));
    let today = format!("{:04}-{:02}-{:02}", date.y, date.m, date.d);
    if !to.is_empty() && to < today.as_str() {
        Some("Ended".to_owned())
    } else if !from.is_empty() && from > today.as_str() {
        Some("Not started".to_owned())
    } else {
        None
    }
}

#[cfg(test)]
mod rules {
    use super::{clean, outside_dates};
    use relay_core::timewin::Date;
    use serde_json::{json, Value};

    fn saved(more: &Value) -> Option<super::Item> {
        let mut raw = json!({"source": "page", "ref": "1"});
        if let (Some(raw), Some(more)) = (raw.as_object_mut(), more.as_object()) {
            raw.extend(more.clone());
        }
        clean(&raw, &["1".to_owned()]).ok()
    }

    #[test]
    fn limits_of_what_is_saved() {
        assert!(saved(&json!({"window_min": 10080})).is_some() && saved(&json!({"window_min": 10081})).is_none());
        for good in ["a", "a_1", &"a".repeat(41)] {
            assert!(saved(&json!({"source": good})).is_some(), "{good}");
        }
        for bad in ["A", "1a", "a-b", "_a", "aB", &"a".repeat(42)] {
            assert!(saved(&json!({"source": bad})).is_none(), "{bad}");
        }
        assert!(saved(&json!({"ref": "r".repeat(500)})).is_some() && saved(&json!({"ref": "r".repeat(501)})).is_none());
        assert_eq!(saved(&json!({"source": ""})).map(|i| i.source), Some("media".to_owned()));
        assert_eq!(saved(&json!({"transition": "", "fit": ""})).map(|i| (i.transition, i.fit)), Some(("fade".to_owned(), "fit".to_owned())));
        assert!(saved(&json!({"start_date": "2026-12-13", "end_date": "2026-12-13"})).is_some());
        assert_eq!(saved(&json!({})).map(|i| i.schedule_ref), Some(String::new()));
        assert_eq!(saved(&json!({"schedule_ref": "schedule:relay:svc1"})).map(|i| i.schedule_ref), Some("schedule:relay:svc1".to_owned()));
        assert!(saved(&json!({"schedule_ref": "svc1"})).is_none());
    }

    #[test]
    fn why_an_item_is_off_screens_by_its_dates() {
        let off = |it: &Value| outside_dates(it, Date { y: 2026, m: 12, d: 13 });
        assert_eq!(off(&json!({"end_date": "2026-12-12"})).as_deref(), Some("Ended"));
        assert_eq!(off(&json!({"start_date": "2026-12-14"})).as_deref(), Some("Not started"));
        assert_eq!(off(&json!({"start_date": "2026-12-13", "end_date": "2026-12-13"})), None);
        assert_eq!(off(&json!({"start_date": "2026-12-01", "end_date": "2026-12-31"})), None);
        assert_eq!(off(&json!({})), None);
    }
}

#[cfg(test)]
mod properties {
    use super::{clean, outside_dates, WINDOW_MAX_MIN};
    use quickcheck::quickcheck;
    use relay_core::timewin::Date;
    use serde_json::{json, Value};

    quickcheck! {
        fn whatever_is_saved_is_within_bounds(duration: f64, window: i64, schedule: String, heading: String) -> bool {
            let raw = json!({"source": "page", "ref": "1", "duration_s": duration, "window_min": window,
                             "schedule_ref": schedule, "heading": heading});
            clean(&raw, &[]).map_or(true, |it| {
                (0.0..=86400.0).contains(&it.duration_s)
                    && (1..=WINDOW_MAX_MIN).contains(&it.window_min)
                    && (it.schedule_ref.is_empty() || relay_core::schedules::ref_id(&it.schedule_ref).is_some())
                    && it.heading.chars().count() <= 120
            })
        }

        fn any_stored_dates_get_an_answer(from: String, to: String) -> bool {
            let it: Value = json!({"start_date": from, "end_date": to});
            let _ = outside_dates(&it, Date { y: 2026, m: 12, d: 13 });
            true
        }
    }
}

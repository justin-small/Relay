//! tear property tests: rules that hold for every input.

use relay_config::settings::normalise;
use relay_core::hub::sse_frame;
use relay_core::text::{fold, plain, same_name, squeeze};
use relay_core::timewin::{clean_clock_str, is_clock, iso, us_clock, window_start, Date, DAY_MINUTES};
use serde_json::{json, Map, Value};

#[tear_pbt::test(runs = 500)]
fn a_date_survives_the_day_count(days: i32) {
    let z = i64::from(days % 1_000_000);
    let date = Date::from_days(z);
    assert_eq!(date.days(), z);
    assert_eq!(date.plus(1).weekday(), (date.weekday() + 1) % 7);
    if (0..=9999).contains(&date.y) {
        assert_eq!(Date::parse(&format!("{:04}-{:02}-{:02}", date.y, date.m, date.d)), Some(date));
    }
}

#[tear_pbt::test(runs = 500)]
fn date_parse_never_panics(text: String) {
    let _ = Date::parse(&text);
}

#[tear_pbt::test(runs = 500)]
fn a_cleaned_clock_is_a_clock(text: String, loose: bool) {
    if let Some(clean) = clean_clock_str(&text, loose) {
        assert!(is_clock(&clean), "{clean}");
        assert_eq!(clean_clock_str(&clean, false), Some(clean.clone()));
        assert!(us_clock(&clean).ends_with('M'));
    }
}

#[tear_pbt::test(runs = 2000)]
fn a_window_covers_what_it_says(now: u32, start: u32, end: u32) {
    let day = i64::from(DAY_MINUTES);
    let now = i64::from(now) % (day * 800);
    let (start, end) = (i64::from(start) % day, i64::from(end) % day);
    let date = Date::from_days(now / day);
    let got = window_start(date, now % day, start, end, |_| true);
    let length = if start == end { day } else { (end - start).rem_euclid(day) };
    let begin = if start == end { 0 } else { start };
    let since = (now - begin).rem_euclid(day);
    assert_eq!(got, (since < length).then(|| now - since));
}

#[tear_pbt::test(runs = 500)]
fn later_times_sort_later(a: u32, b: u32) {
    let (a, b) = (i64::from(a), i64::from(b));
    assert_eq!(iso(a).cmp(&iso(b)), a.cmp(&b));
}

#[tear_pbt::test(runs = 1000)]
fn names_compare_the_same_way_twice(a: String, b: String) {
    assert_eq!(fold(&fold(&a)), fold(&a));
    assert_eq!(squeeze(&squeeze(&a)), squeeze(&a));
    assert_eq!(plain(&plain(&a)), plain(&a));
    assert_eq!(same_name(&a, &b), same_name(&b, &a));
    assert_eq!(same_name(&a, &a), !fold(&a).is_empty());
}

#[tear_pbt::test(runs = 1000)]
fn upper_case_is_the_same_name(a: String) {
    // Only where upper case can be undone: ß becomes SS, and some Greek letters come back in pieces.
    if !fold(&a).is_empty() && a.to_uppercase().to_lowercase() == a.to_lowercase() {
        assert!(same_name(&a, &a.to_uppercase()), "{a:?}");
    }
}

#[tear_pbt::test(runs = 500)]
fn a_frame_is_one_data_line(text: String, seq: u64) {
    let msg = json!({ "text": text });
    let frame = String::from_utf8(sse_frame(&msg, Some(seq)).to_vec()).unwrap_or_default();
    assert!(frame.ends_with("\n\n"));
    let data: Vec<&str> = frame.split(['\n', '\r']).filter_map(|l| l.strip_prefix("data: ")).collect();
    assert_eq!(data.len(), 1);
    assert_eq!(serde_json::from_str::<Value>(data[0]).ok(), Some(msg));
}

const KEYS: [&str; 16] = [
    "source_language", "targets", "default_font_px", "history_lines", "stream_captions", "audio_lane", "port", "admin_port",
    "admin_fqdn", "host", "admin_host", "realtime", "recording", "blocklist_file", "openai_api_key", "extra",
];

fn value(kind: u8, n: i64, text: &str) -> Value {
    match kind % 6 {
        0 => Value::Null,
        1 => json!(n),
        2 => json!(text),
        3 => json!(n % 2 == 0),
        4 => json!({ "enabled": n % 2 == 0, "backend": text, "segment_idle_s": n, "segment_max_idle_s": text, "dir": text }),
        _ => json!([text, n]),
    }
}

#[tear_pbt::test(runs = 2000)]
fn normalising_config_twice_changes_nothing(entries: Vec<(u8, u8, i64, String)>) {
    let mut cfg = Map::new();
    for (key, kind, n, text) in entries.iter().take(8) {
        cfg.insert(KEYS[usize::from(*key) % KEYS.len()].to_owned(), value(*kind, *n, text));
    }
    let once = normalise(&Value::Object(cfg));
    assert_eq!(normalise(&once), once);
}

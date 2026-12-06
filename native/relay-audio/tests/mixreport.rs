#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The stream-mix report: the setting, the verdicts, the files and the rows a probe wrote.

use quickcheck::quickcheck;
use relay_audio::mixreport::{csv_text, judge, list_sessions, normalize, read_session, series, valid_id};
use serde_json::{json, Value};

fn row(m: f64, co: f64) -> Value {
    json!({"t": 100, "m": m, "s": m, "i": m, "lra": 3.0, "pk": -3.0, "tp": -2.0, "co": co, "oct": [-20.0, -20.0, -20.0, -20.0, -20.0, -20.0, -20.0, -20.0, -20.0, -20.0]})
}

fn verdict<'a>(report: &'a Value, check: &str) -> &'a Value {
    report["verdicts"].as_array().unwrap().iter().find(|v| v["check"] == check).unwrap_or(&Value::Null)
}

#[test]
fn the_setting_is_held_in_range() {
    let cfg = normalize(&json!({"enabled": "yes", "left": "4", "right": -3, "silence_dbfs": -500, "target_lufs": "x", "tolerance_lu": 0}));
    assert_eq!(cfg, json!({"enabled": true, "left": 4, "right": 1, "silence_dbfs": -90.0, "target_lufs": -16.0, "tolerance_lu": 0.5, "peak_limit_dbfs": -1.0, "rehearsal": false}));
    assert_eq!(normalize(&Value::Null)["right"], 2);
}

#[test]
fn a_good_service_passes_and_the_sentences_are_the_apps() {
    let report = judge(&vec![row(-16.0, 0.5); 12], &Value::Null);
    assert_eq!(report["overall"], "pass", "{report}");
    assert_eq!(verdict(&report, "Loudness")["text"], "-16.0 LUFS integrated, within 2.0 LU of the -16.0 target.");
    assert_eq!(verdict(&report, "Peaks")["text"], "True peak -2.0 dBTP, under the -1.0 limit.");
    assert_eq!(verdict(&report, "Consistency")["text"], "Short-term loudness ranged 0.0 LU.");
    assert_eq!(verdict(&report, "Phase")["text"], "Left and right agree (correlation 0.50).");
    assert_eq!(verdict(&report, "Balance")["status"], "pass");
}

#[test]
fn a_quiet_clipping_out_of_phase_service_fails() {
    let mut loud = row(-30.0, -0.5);
    loud["tp"] = json!(0.5);
    let report = judge(&[loud], &Value::Null);
    assert_eq!(report["overall"], "fail");
    assert_eq!(verdict(&report, "Loudness")["text"], "-30.0 LUFS integrated: 14.0 LU quieter than the -16.0 target.");
    assert_eq!(verdict(&report, "Peaks")["text"], "True peak reached 0.5 dBTP; 1 second above -1.0.");
    assert_eq!(verdict(&report, "Phase")["status"], "fail");
    assert_eq!(judge(&[], &Value::Null)["verdicts"][0]["text"], "No sound was recorded.");
}

#[test]
fn a_long_service_is_thinned_to_its_loudest_points_and_the_csv_has_only_numbers() {
    let mut rows: Vec<Value> = (0..1200).map(|i| row(if i % 2 == 0 { -40.0 } else { -10.0 }, 0.0)).collect();
    let points = series(&rows);
    assert_eq!(points.len(), 600);
    assert!(points.iter().all(|p| p["m"] == -10.0));
    rows.truncate(1);
    rows[0]["m"] = json!("=HYPERLINK(1)");
    rows[0]["r"] = json!(1);
    let csv = csv_text(&rows, |_| [2026, 12, 1, 9, 5, 7]);
    let line = csv.lines().nth(1).unwrap();
    assert!(line.starts_with("2026-12-01 09:05:07,,-40.0,-40.0,-3.0,-2.0,0.0,-20.0,"), "{line}");
    assert!(line.ends_with(",-20.0,1"), "{line}");
}

quickcheck! {
    /// No name that is accepted can leave the folder, and a name that is not accepted reads nothing.
    fn a_session_name_is_never_a_path(id: String) -> bool {
        let safe = !valid_id(&id) || (!id.contains(['/', '\\', '.', '\0']) && !id.is_empty());
        safe && (valid_id(&id) || read_session(std::path::Path::new("/"), &id).is_none())
    }

    fn any_setting_normalizes_to_itself(left: i64, target: f64, enabled: bool) -> bool {
        let once = normalize(&json!({"left": left, "target_lufs": target, "enabled": enabled}));
        normalize(&once) == once
    }

    fn a_missing_folder_has_no_sessions(id: u32) -> bool {
        list_sessions(&std::env::temp_dir().join(format!("relay-no-such-{id}"))).is_empty()
    }
}

//! The sound-level log and the loudness alerts (#149): what is saved, how it adds up, and when an alert is raised.

use std::path::PathBuf;

use relay_audio::mixreport::{list_sessions, read_session};
use relay_audio::spllog::{csv_items, csv_seconds, normalize, report, trends, Look, SplLog, Watch};
use serde_json::{json, Value};

fn utc(t: f64) -> [u32; 6] {
    let s = t as u64 % 86_400;
    [2026, 12, 13, (s / 3600) as u32, (s / 60 % 60) as u32, (s % 60) as u32]
}

fn root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("relay-spllog-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn meter(a: f64) -> Value {
    json!({"id": "m1", "name": "Room", "kind": "room", "state": "ok", "calibrated": true, "warn_db": 85.0, "limit_db": 95.0, "a_slow": a, "c_slow": a + 6.0})
}

fn setting() -> Value {
    json!({"meters": [{"id": "m1", "name": "Room", "warn_db": 85.0, "limit_db": 95.0}]})
}

fn look<'a>(config: &'a Value, meters: &'a [Value], item: &'a str, rehearsal: bool) -> Look<'a> {
    Look { config, meters, mix: None, peak_limit_dbfs: -1.0, item, rehearsal }
}

#[test]
fn a_service_is_averaged_as_energy_for_the_whole_of_it_and_per_plan_item() {
    let dir = root("report");
    let log = SplLog::new(dir.clone(), utc, Box::new(|| Some(1_797_157_800.0)));
    let on = json!({"log": true});
    for (i, (level, item)) in [(80.0, "Welcome"), (100.0, "=Song"), (90.0, "=Song")].into_iter().enumerate() {
        assert_eq!(log.tick(&look(&on, &[meter(level)], item, false), 1_797_157_801.0 + i as f64), None);
    }
    log.tick(&look(&on, &[meter(120.0)], "Sound check", true), 1_797_157_810.0);
    // A meter with no signal is not a level.
    let mut silent = meter(50.0);
    silent["state"] = json!("no_input");
    log.tick(&look(&on, &[silent], "", false), 1_797_157_811.0);

    let sessions = list_sessions(&dir);
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["seconds"], 4);
    let (_, rows) = read_session(&dir, sessions[0]["id"].as_str().unwrap()).unwrap();
    let kept: Vec<Value> = rows.iter().filter(|r| r["r"].is_null()).cloned().collect();
    let made = report(&kept, &setting());
    // 80, 100 and 90 dB as energy: 95.7, not the 90 an average of decibels would give.
    assert_eq!(made["meters"][0]["leq_a"], 95.7);
    assert_eq!(made["meters"][0]["max_a"], 100.0);
    assert_eq!(made["meters"][0]["over_warn_s"], 2);
    assert_eq!(made["meters"][0]["over_limit_s"], 1);
    assert_eq!(made["items"][0]["item"], "Welcome");
    assert_eq!(made["items"][1]["meters"][0]["seconds"], 2);
    assert_eq!(made["series"].as_array().unwrap().len(), 3);

    let by_item = csv_items(&kept, &setting());
    assert!(by_item.contains("\"'=Song\",\"Room\",2,"), "a title cannot be a formula: {by_item}");
    let by_second = csv_seconds(&kept, &setting(), utc);
    assert_eq!(by_second.lines().count(), 4);

    let trend = trends(&dir, &setting());
    assert_eq!(trend[0]["meters"][0]["leq_a"], 95.7, "rehearsal is left out of the trend");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn nothing_is_saved_while_the_log_is_off() {
    let dir = root("off");
    let log = SplLog::new(dir.clone(), utc, Box::new(|| None));
    log.tick(&look(&json!({}), &[meter(90.0)], "", false), 1000.0);
    assert!(list_sessions(&dir).is_empty());
}

#[test]
fn a_level_over_its_limit_alerts_once_after_the_wait_and_again_only_after_it_clears() {
    let mut watch = Watch::default();
    let raised: Vec<u32> = (0..100_u32).filter(|t| watch.step(*t < 30 || *t >= 90, f64::from(*t), 10.0)).collect();
    assert_eq!(raised, [9, 99]);
}

#[test]
fn a_brief_dip_does_not_restart_the_wait() {
    let mut watch = Watch::default();
    let raised: Vec<u32> = (0..15_u32).filter(|t| watch.step(*t != 5, f64::from(*t), 10.0)).collect();
    assert_eq!(raised, [9]);
}

#[test]
fn only_a_calibrated_room_meter_and_fresh_mix_rows_raise_alerts() {
    let log = SplLog::new(root("alerts"), utc, Box::new(|| None));
    let config = json!({"spl": true, "quiet": true, "clip": true, "after_s": 1});
    let mut mix_meter = meter(120.0);
    mix_meter["kind"] = json!("mix");
    let mut raw = meter(120.0);
    raw["calibrated"] = json!(false);
    assert_eq!(log.tick(&look(&config, &[mix_meter, raw], "", false), 100.0), None);
    let meters = [meter(120.0)];
    assert_eq!(log.tick(&look(&config, &meters, "", false), 101.0), Some("Room is over 95 dB".to_owned()));
    let stale = json!({"t": 50, "s": -50.0, "tp": 2.0});
    let seen = |mix: &Value, now: f64| log.tick(&Look { mix: Some(mix), ..look(&config, &[], "", false) }, now);
    assert_eq!(seen(&stale, 200.0), None);
    assert_eq!(seen(&json!({"t": 300, "s": -40.0, "tp": -6.0}), 300.0), Some("The stream mix is under -30 LUFS".to_owned()));
    assert_eq!(seen(&json!({"t": 400, "s": -16.0, "tp": 0.5}), 400.0), Some("The stream mix is clipping".to_owned()));
    assert_eq!(log.status()["alert"]["why"], "The stream mix is clipping");
}

#[test]
fn a_level_exactly_on_its_mark_is_not_over_and_csv_cells_say_what_was_measured() {
    let rows = [json!({"t": 3661, "it": "", "m": {"m1": [85.0, 90.0, 0]}}), json!({"t": 3662, "it": "", "m": {"m1": [95.0, 101.0, 1]}, "r": 1})];
    let made = report(&rows, &setting());
    assert_eq!((made["meters"][0]["over_warn_s"].clone(), made["meters"][0]["over_limit_s"].clone()), (json!(1), json!(0)));
    assert_eq!((made["meters"][0]["max_c"].clone(), made["meters"][0]["leq_c"].clone(), made["meters"][0]["calibrated"].clone()), (json!(101.0), json!(98.3), json!(false)));
    let text = csv_seconds(&rows, &setting(), utc);
    assert_eq!(text.lines().nth(1), Some("2026-12-13 01:01:01,\"\",\"Room\",85.0,90.0,0,0"));
    assert_eq!(text.lines().nth(2), Some("2026-12-13 01:01:02,\"\",\"Room\",95.0,101.0,1,1"));
}

#[test]
fn a_long_service_is_thinned_to_the_loudest_of_each_stretch() {
    let rows: Vec<Value> = (0..1200).map(|t| json!({"t": t, "m": {"m1": [if t % 2 == 1 { 90.0 } else { 70.0 }, 0.0, 1]}})).collect();
    let made = report(&rows, &setting());
    let series = made["series"].as_array().unwrap();
    assert_eq!(series.len(), 600);
    assert!(series.iter().all(|p| p["a"]["m1"] == 90.0));
}

#[test]
fn a_restart_carries_on_the_count_of_the_service_it_was_in() {
    let dir = root("restart");
    let on = json!({"log": true});
    for round in 0..2 {
        let log = SplLog::new(dir.clone(), utc, Box::new(|| None));
        log.tick(&look(&on, &[meter(80.0)], "", false), 100.0 + f64::from(round));
        log.tick(&look(&on, &[meter(80.0)], "", false), 110.0 + f64::from(round));
        assert_eq!(log.status()["rows"], 2 * (round + 1));
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_saved_setting_is_held_to_its_ranges() {
    let n = normalize(&json!({"after_s": 0, "quiet_lufs": 9, "weighting": "z", "button": "a/../b c", "log": "yes"}));
    assert_eq!(n, json!({"log": false, "button": "abc", "after_s": 1, "weighting": "a", "spl": false, "quiet": false, "quiet_lufs": -5.0, "clip": false}));
}

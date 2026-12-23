#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The Docker import (#768) on real folders: what tests/test_importdocker.py checks of the Python one.

use std::path::PathBuf;

use relay_config::importdocker::{convert_config, import_from, Failure};
use serde_json::json;

fn folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("relay-import-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("old")).unwrap();
    std::fs::create_dir_all(dir.join("new")).unwrap();
    dir
}

#[test]
fn a_second_run_changes_nothing_and_an_edited_blocklist_is_kept() {
    let dir = folder("twice");
    let (old, config, packaged) = (dir.join("old"), dir.join("new/config.json"), dir.join("packaged.txt"));
    std::fs::write(old.join("config.json"), r#"{"recording": {"dir": "/somewhere/else"}, "audio_device": "Mic"}"#).unwrap();
    std::fs::write(old.join("blocklist.txt"), "old words").unwrap();
    std::fs::write(&packaged, "shipped").unwrap();
    std::fs::write(dir.join("new/blocklist.txt"), "shipped").unwrap();

    let first = import_from(old.to_str().unwrap(), &config, &packaged, false).unwrap();
    assert_eq!(
        first.copied,
        ["config.json", "blocklist.txt"],
        "the seeded list is replaced"
    );
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    assert_eq!(
        (
            saved["recording"]["dir"].as_str(),
            saved["audio_device"].as_str()
        ),
        (Some("recordings"), Some("Mic"))
    );
    let second = import_from(old.to_str().unwrap(), &config, &packaged, false).unwrap();
    assert!(second.copied.is_empty(), "{:?}", second.copied);

    std::fs::write(dir.join("new/blocklist.txt"), "mine").unwrap();
    let third = import_from(old.to_str().unwrap(), &config, &packaged, false).unwrap();
    assert!(third.copied.is_empty());
    assert!(third.notes.iter().any(|n| n.contains("its own blocklist.txt")));
    assert_eq!(std::fs::read_to_string(dir.join("new/blocklist.txt")).unwrap(), "mine");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_same_folder_a_bad_file_and_settings_of_its_own_are_refused() {
    let dir = folder("refused");
    let (old, config, packaged) = (
        dir.join("old"),
        dir.join("new/config.json"),
        dir.join("packaged.txt"),
    );
    let refused = |source: &std::path::Path, config: &std::path::Path| match import_from(
        source.to_str().unwrap(),
        config,
        &packaged,
        false,
    ) {
        Err(Failure::Refused(s)) => s,
        other => panic!("not refused: {other:?}"),
    };
    assert!(refused(&old, &config).contains("no config.json"));
    std::fs::write(old.join("config.json"), "[1]").unwrap();
    assert!(refused(&old, &config).contains("not a Relay settings file"));
    std::fs::write(old.join("config.json"), "{").unwrap();
    assert!(refused(&old, &config).contains("could not be read"));
    std::fs::write(old.join("config.json"), "{}").unwrap();
    assert!(refused(&old, &old.join("config.json")).contains("same place"));
    std::fs::write(&config, r#"{"openai_api_key": "sk-mine"}"#).unwrap();
    assert!(refused(&old, &config).contains("settings of its own"));
    assert!(std::fs::read_to_string(&config).unwrap().contains("sk-mine"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_repeat_import_is_unchanged_after_the_server_rewrote_the_file_and_replacing_keeps_a_copy() {
    let dir = folder("repeat");
    let (old, config, packaged) = (
        dir.join("old"),
        dir.join("new/config.json"),
        dir.join("packaged.txt"),
    );
    let run = |replace| import_from(old.to_str().unwrap(), &config, &packaged, replace);
    let read = |name: &str| std::fs::read_to_string(dir.join("new").join(name)).unwrap();
    std::fs::write(old.join("config.json"), r#"{"admin_token": "tok-old"}"#).unwrap();
    run(false).unwrap();
    // What the server does next: seals the token and adds settings of its own.
    std::fs::write(
        &config,
        r#"{"admin_token": "enc:v1:sealed", "modules": {}}"#,
    )
    .unwrap();
    let again = run(false).unwrap();
    assert_eq!(
        (again.copied.len(), again.unchanged.as_slice()),
        (0, ["config.json".to_owned()].as_slice())
    );
    assert!(read("config.json").contains("sealed"));
    // A different old file is not that import: refused with a sentence that names what the page offers.
    std::fs::write(old.join("config.json"), r#"{"admin_token": "tok-other"}"#).unwrap();
    match run(false) {
        Err(Failure::Refused(s)) => assert!(
            s.contains("Replace the settings already on this computer") && !s.contains("--"),
            "{s}"
        ),
        other => panic!("not refused: {other:?}"),
    }
    assert_eq!(run(true).unwrap().copied, ["config.json"]);
    assert!(
        read("config.json.before-import").contains("sealed")
            && read("config.json").contains("tok-other")
    );
    // A second replacement never writes over the first copy.
    std::fs::write(old.join("config.json"), r#"{"admin_token": "tok-third"}"#).unwrap();
    assert!(run(true)
        .unwrap()
        .notes
        .iter()
        .any(|n| n.contains("config.json.before-import.2")));
    assert!(read("config.json.before-import").contains("sealed"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn container_paths_become_relative_and_the_pulse_device_is_dropped() {
    let old = json!({"a": {"deep": ["/app/config/x/y", "/elsewhere", 3]}, "blocklist_file": "/app/config/words.txt", "recording": {"dir": "C:\\rec"},
        "host": "h", "admin_host": "h", "port": 1, "admin_port": 2, "audio_device": " PulseAudio: mic "});
    let (new, notes) = convert_config(old.as_object().unwrap().clone());
    assert_eq!(serde_json::Value::Object(new), json!({"a": {"deep": ["x/y", "/elsewhere", 3]}, "blocklist_file": "words.txt", "recording": {"dir": "recordings"}, "audio_device": null}));
    assert_eq!(notes.len(), 1);
    for (device, dropped) in [("pulse", true), ("ALSA: default", true), ("Core Audio: Mic", false)] {
        let (new, notes) = convert_config(json!({"audio_device": device}).as_object().unwrap().clone());
        assert_eq!((new["audio_device"].is_null(), notes.len()), (dropped, usize::from(dropped)), "{device}");
        assert_eq!(new["blocklist_file"], "blocklist.txt");
    }
    for (given, want) in [("/app/config", "blocklist.txt"), ("/var/words", "blocklist.txt"), ("mine/words", "mine/words")] {
        let (new, _) = convert_config(json!({"blocklist_file": given}).as_object().unwrap().clone());
        assert_eq!(new["blocklist_file"], want, "{given}");
    }
}

#[test]
fn folders_merge_and_only_a_key_or_token_stops_the_replacement() {
    let dir = folder("merge");
    let (old, config, packaged) = (dir.join("old"), dir.join("new/config.json"), dir.join("packaged.txt"));
    std::fs::write(old.join("config.json"), "{}").unwrap();
    std::fs::create_dir_all(old.join("panel-firmware/sub")).unwrap();
    std::fs::write(old.join("panel-firmware/a.bin"), "a").unwrap();
    std::fs::write(old.join("panel-firmware/sub/b.bin"), "b").unwrap();
    // Settings with no key or token of their own are replaced.
    std::fs::write(&config, r#"{"history_lines": 3, "openai_api_key": "  "}"#).unwrap();
    let first = import_from(old.to_str().unwrap(), &config, &packaged, false).unwrap();
    assert_eq!(first.copied, ["config.json", "panel-firmware/ (2 files)"]);
    assert_eq!(
        std::fs::read_to_string(dir.join("new/panel-firmware/sub/b.bin")).unwrap(),
        "b"
    );
    let second = import_from(old.to_str().unwrap(), &config, &packaged, false).unwrap();
    assert_eq!(
        (second.copied.len(), second.unchanged.as_slice()),
        (
            0,
            ["config.json".to_owned(), "panel-firmware/".to_owned()].as_slice()
        )
    );
    let _ = std::fs::remove_dir_all(&dir);
}

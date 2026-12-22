#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The `ableton` capability against a fake Live script on a real loopback socket and a real Sets folder: what it passes
//! on, what it refuses, and the Sets it will open.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use relay_helper::ableton::{clean_args, Ableton, Live};
use relay_helper::capability::Capability;
use relay_helper::config::AbletonConfig;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

#[derive(Default)]
struct FakeLive {
    running: Mutex<bool>,
    launched: Mutex<Vec<Option<PathBuf>>>,
    quits: Mutex<u32>,
    /// Asking about unsaved work: takes the request to quit and stays open.
    asking: bool,
}

impl Live for FakeLive {
    fn running(&self) -> bool {
        *self.running.lock().unwrap()
    }
    fn launch(&self, _program: &str, set: Option<&Path>) -> Result<(), String> {
        self.launched.lock().unwrap().push(set.map(Path::to_path_buf));
        *self.running.lock().unwrap() = true;
        Ok(())
    }
    fn quit(&self) -> Result<(), String> {
        *self.quits.lock().unwrap() += 1;
        *self.running.lock().unwrap() = self.asking;
        Ok(())
    }
}

/// A stand-in for Live's script: answers each request line from `reply`, and keeps what it was sent.
async fn fake_script(reply: fn(&Value) -> Value) -> (u16, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { return };
            let (read, mut write) = stream.into_split();
            let mut line = String::new();
            if BufReader::new(read).read_line(&mut line).await.is_err() {
                continue;
            }
            let request: Value = serde_json::from_str(&line).unwrap();
            let mut answer = reply(&request);
            answer["id"] = request["id"].clone();
            kept.lock().unwrap().push(request);
            write.write_all(format!("{answer}\n").as_bytes()).await.unwrap();
        }
    });
    (port, seen)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("relay-helper-ableton-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn capability(port: u16, sets: &Path, live: &Arc<FakeLive>) -> Ableton {
    let config = AbletonConfig { enabled: true, sets: sets.display().to_string(), program: String::new(), port };
    Ableton::new(config, Arc::clone(live) as _)
}

fn answers(request: &Value) -> Value {
    match request["op"].as_str().unwrap_or("") {
        "info" => json!({"ok": true, "data": {"live": "12.4.16", "set": "Sunday", "path": "/secret/place"}}),
        "fire_scene" => json!({"ok": false, "error": "ValueError: no such scene"}),
        "show_message" => json!({"ok": false, "error": "RuntimeError: /Users/someone/secret.py line 3"}),
        _ => json!({"ok": true, "data": true}),
    }
}

#[tokio::test]
async fn status_says_what_is_running_and_never_where_a_set_is() {
    let (port, _) = fake_script(answers).await;
    let live = Arc::new(FakeLive::default());
    let a = capability(port, &scratch("status"), &live);
    assert_eq!(a.call("status", json!({})).await.unwrap()["running"], json!(false));
    *live.running.lock().unwrap() = true;
    let status = a.call("status", json!({})).await.unwrap();
    assert_eq!((&status["bridge"], &status["live"], &status["set"]), (&json!(true), &json!("12.4.16"), &json!("Sunday")));
    assert!(!status.to_string().contains("secret"), "a path stays on the Live computer");
}

#[tokio::test]
async fn a_closed_script_is_one_sentence() {
    let live = Arc::new(FakeLive::default());
    *live.running.lock().unwrap() = true;
    // Nothing listens on port 1.
    let a = capability(1, &scratch("closed"), &live);
    assert_eq!(a.call("status", json!({})).await.unwrap()["bridge"], json!(false));
    let why = a.call("bridge", json!({"op": "song"})).await.unwrap_err();
    assert!(why.starts_with("Live is not answering"), "{why}");
}

#[tokio::test]
async fn only_known_operations_go_through_with_rebuilt_arguments() {
    let (port, seen) = fake_script(answers).await;
    let a = capability(port, &scratch("bridge"), &Arc::new(FakeLive::default()));
    a.call("bridge", json!({"op": "set_tempo", "args": {"bpm": 98.5, "extra": "dropped", "__import__": "os"}})).await.unwrap();
    assert_eq!(seen.lock().unwrap().last().unwrap()["args"], json!({"bpm": 98.5}));
    a.call("bridge", json!({"op": "add_cue", "args": {"time": 16, "name": " Bridge "}})).await.unwrap();
    assert_eq!(seen.lock().unwrap().last().unwrap()["args"], json!({"time": 16.0, "name": "Bridge"}));
    let before = seen.lock().unwrap().len();
    for (op, args) in [
        ("exec", json!({})),
        ("set_tempo", json!({"bpm": 5000})),
        ("set_tempo", json!({"bpm": "fast"})),
        ("fire_scene", json!({"index": -1})),
        ("add_cue", json!({"time": 4, "name": ""})),
        ("add_cue", json!({"time": 4, "name": "line\nbreak"})),
        ("set_mixer", json!({"track": 0, "volume": 2})),
        ("set_mixer", json!({"track": 0, "mute": "yes"})),
    ] {
        assert!(a.call("bridge", json!({"op": op, "args": args})).await.is_err(), "{op} {args}");
    }
    assert_eq!(seen.lock().unwrap().len(), before, "none of those reached Live");
}

#[tokio::test]
async fn the_scripts_own_checks_are_shown_and_its_crashes_are_not() {
    let (port, _) = fake_script(answers).await;
    let a = capability(port, &scratch("errors"), &Arc::new(FakeLive::default()));
    assert_eq!(a.call("bridge", json!({"op": "fire_scene", "args": {"index": 99}})).await.unwrap_err(), "Live: no such scene.");
    let crash = a.call("bridge", json!({"op": "show_message", "args": {"text": "hi"}})).await.unwrap_err();
    assert_eq!(crash, "Live could not do that.");
}

#[test]
fn the_mixer_takes_only_what_it_is_given() {
    assert_eq!(clean_args("set_mixer", &json!({"track": 2, "pan": -0.5, "solo": true})).unwrap(), json!({"track": 2, "pan": -0.5, "solo": true}));
    assert!(clean_args("set_mixer", &json!({"volume": 0.5})).is_err(), "a track is needed");
}

#[tokio::test]
async fn sets_are_listed_and_opened_by_name_inside_the_folder_only() {
    let root = scratch("sets");
    let folder = root.join("Sunday Project");
    std::fs::create_dir_all(folder.join("Backup")).unwrap();
    std::fs::write(folder.join("Sunday.als"), "x").unwrap();
    std::fs::write(folder.join("Backup").join("Sunday [2026].als"), "x").unwrap();
    std::fs::write(folder.join("notes.txt"), "x").unwrap();
    let outside = scratch("outside");
    std::fs::write(outside.join("Other.als"), "x").unwrap();
    let live = Arc::new(FakeLive::default());
    let a = capability(0, &root, &live);

    assert_eq!(a.call("list", json!({})).await.unwrap(), json!({"sets": ["Sunday Project/Sunday.als"]}));
    a.call("open", json!({"name": "Sunday Project/Sunday.als"})).await.unwrap();
    assert_eq!(live.launched.lock().unwrap().len(), 1);
    assert!(live.launched.lock().unwrap()[0].as_ref().unwrap().ends_with("Sunday.als"));
    a.call("launch", json!({})).await.unwrap();
    assert_eq!(live.launched.lock().unwrap().last().unwrap(), &None, "launch opens no Set");

    for bad in ["", "../outside/Other.als", "/etc/hosts", "Sunday Project/notes.txt", "Sunday Project/../Sunday Project/Sunday.als", "Sunday Project/Missing.als", ".hidden/x.als", r"Sunday Project\Sunday.als"] {
        assert!(a.call("open", json!({"name": bad})).await.is_err(), "{bad:?}");
    }
    assert_eq!(live.launched.lock().unwrap().len(), 2, "nothing else was opened");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, root.join("Linked")).unwrap();
        assert_eq!(a.call("list", json!({})).await.unwrap(), json!({"sets": ["Sunday Project/Sunday.als"]}), "a link is not followed");
        assert!(a.call("open", json!({"name": "Linked/Other.als"})).await.is_err(), "a link out is refused");
    }
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(outside).unwrap();
}

#[tokio::test]
async fn no_folder_means_no_sets_but_live_can_still_be_started_and_quit() {
    let live = Arc::new(FakeLive::default());
    let a = Ableton::new(AbletonConfig { enabled: true, ..AbletonConfig::default() }, Arc::clone(&live) as _);
    assert!(a.call("list", json!({})).await.unwrap_err().contains("--sets"));
    assert!(a.call("open", json!({"name": "A/A.als"})).await.is_err());
    assert_eq!(a.call("quit", json!({})).await.unwrap(), json!({"closed": false, "running": false}));
    assert_eq!(*live.quits.lock().unwrap(), 0, "nothing running, nothing asked to quit");
    a.call("launch", json!({})).await.unwrap();
    assert_eq!(a.call("quit", json!({})).await.unwrap(), json!({"closed": true, "running": false}));
    assert_eq!(*live.quits.lock().unwrap(), 1);
}

#[tokio::test]
async fn a_live_that_stays_open_is_said_to_be_asking() {
    let live = Arc::new(FakeLive { running: Mutex::new(true), asking: true, ..FakeLive::default() });
    let config = AbletonConfig { enabled: true, ..AbletonConfig::default() };
    let a = Ableton::new(config, Arc::clone(&live) as _).with_quit_wait(std::time::Duration::ZERO);
    let why = a.call("quit", json!({})).await.unwrap_err();
    assert!(why.starts_with("Live is asking"), "{why}");
}

#[test]
fn a_jump_carries_the_time_that_tells_two_markers_of_one_name_apart() {
    assert_eq!(clean_args("jump_to_cue", &json!({"name": "Chorus", "time": 64.0})).unwrap(), json!({"name": "Chorus", "time": 64.0}));
    assert_eq!(clean_args("jump_to_cue", &json!({"name": "Chorus"})).unwrap(), json!({"name": "Chorus"}), "a rule sends the name alone");
    assert!(clean_args("jump_to_cue", &json!({"name": "Chorus", "time": "soon"})).is_err());
}

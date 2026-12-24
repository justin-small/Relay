#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The `music` capability (#1135) against a stand-in for `osascript`: what it tells the apps, what it makes of their answers,
//! and that what Relay sends never becomes part of a script.

use std::sync::{Arc, Mutex};

use relay_helper::music::{spotify_uri, Music, Script};
use serde_json::json;

#[derive(Default)]
struct Fake {
    ran: Mutex<Vec<(String, Vec<String>)>>,
    answer: Mutex<Option<Result<String, String>>>,
}

impl Script for Fake {
    fn run(&self, script: &str, args: &[&str]) -> Result<String, String> {
        self.ran.lock().unwrap().push((script.to_string(), args.iter().map(|a| (*a).to_string()).collect()));
        self.answer.lock().unwrap().clone().unwrap_or_else(|| Ok(String::new()))
    }
}

fn music(answer: Option<Result<&str, &str>>) -> (Music, Arc<Fake>) {
    let fake = Arc::new(Fake::default());
    *fake.answer.lock().unwrap() = answer.map(|a| a.map(str::to_string).map_err(str::to_string));
    (Music::new(Arc::clone(&fake) as _), fake)
}

#[test]
fn status_reads_both_players_without_opening_them() {
    let (m, fake) = music(Some(Ok("playing\u{1f}40\u{1f}Song, with | marks\u{1f}Band\u{1f}Record")));
    let out = m.handle("status", &json!({})).unwrap();
    assert_eq!(out["players"][0], json!({"player": "spotify", "state": "playing", "volume": 40, "track": "Song, with | marks", "artist": "Band", "album": "Record"}));
    assert_eq!(out["players"][1]["player"], "music");
    assert!(fake.ran.lock().unwrap().iter().all(|(s, _)| s.contains("is not running then return \"closed\"")));

    let (m, _) = music(Some(Ok("closed")));
    assert_eq!(m.handle("status", &json!({})).unwrap()["players"][0]["state"], "closed");
    let (m, _) = music(Some(Err("execution error: Not authorized to send Apple events to Music. (-1743)")));
    let out = m.handle("status", &json!({})).unwrap();
    assert_eq!(out["players"][1]["state"], "unavailable");
    assert!(out["players"][1]["error"].as_str().unwrap().contains("Automation"));
}

#[test]
fn what_relay_sends_is_an_argument_never_script_text() {
    let (m, fake) = music(None);
    let name = "\" & (do shell script \"id\") & \"";
    m.handle("open", &json!({"player": "music", "playlist": name})).unwrap();
    let (script, args) = fake.ran.lock().unwrap().pop().unwrap();
    assert!(!script.contains("do shell script"), "{script}");
    assert_eq!(args, [name]);
    m.handle("volume", &json!({"player": "spotify", "level": 55})).unwrap();
    assert_eq!(fake.ran.lock().unwrap().pop().unwrap().1, ["55"]);
}

#[test]
fn only_play_and_open_start_a_closed_app() {
    for (op, starts) in [("play", true), ("pause", false), ("next", false), ("previous", false)] {
        let (m, fake) = music(None);
        m.handle(op, &json!({"player": "spotify"})).unwrap();
        assert_eq!(!fake.ran.lock().unwrap()[0].0.contains("is not running"), starts, "{op}");
    }
    let (m, _) = music(Some(Ok("closed")));
    assert_eq!(m.handle("pause", &json!({"player": "music"})).unwrap(), json!({"done": false}));
}

#[test]
fn bad_requests_run_nothing_and_failures_say_nothing_internal() {
    let (m, fake) = music(None);
    for (op, args) in [
        ("play", json!({"player": "vlc"})),
        ("play", json!({})),
        ("volume", json!({"player": "music", "level": 101})),
        ("volume", json!({"player": "music", "level": -1})),
        ("volume", json!({"player": "music"})),
        ("open", json!({"player": "music", "playlist": ""})),
        ("open", json!({"player": "spotify", "playlist": "file:///etc/passwd"})),
        ("quit", json!({"player": "music"})),
    ] {
        assert!(m.handle(op, &args).is_err(), "{op} {args}");
    }
    assert!(fake.ran.lock().unwrap().is_empty());
    let (m, _) = music(Some(Err("/Users/someone: boom")));
    assert!(!m.handle("play", &json!({"player": "music"})).unwrap_err().contains("boom"));
    let (m, _) = music(Some(Ok("missing")));
    assert!(m.handle("open", &json!({"player": "music", "playlist": "Nope"})).is_err());
}

#[test]
fn playlists_and_spotify_links() {
    let (m, _) = music(Some(Ok("Sunday\u{1f}Walk-in, calm")));
    assert_eq!(m.handle("playlists", &json!({})).unwrap(), json!({"playlists": ["Sunday", "Walk-in, calm"]}));
    for link in ["spotify:playlist:37i9dQZF1DX", "https://open.spotify.com/playlist/37i9dQZF1DX?si=abc", "https://open.spotify.com/intl-de/playlist/37i9dQZF1DX"] {
        assert_eq!(spotify_uri(link).unwrap(), "spotify:playlist:37i9dQZF1DX", "{link}");
    }
    for bad in ["", "spotify:user:x", "spotify:track:", "spotify:track:a b", "https://example.com/track/abc", "https://open.spotify.com/abc"] {
        assert!(spotify_uri(bad).is_err(), "{bad}");
    }
}

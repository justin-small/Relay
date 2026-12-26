#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The players' pages on a touch panel (#1135): the song is named, a press reaches the helper, and many reads ask it once.

use std::sync::{Arc, Mutex};

use relay_core::caps::{page_ref, HelperError, HelperSeen, Helpers, HelpersCap, PanelPages, HELPERS, PANEL_PAGES};
use relay_core::future::BoxFuture;
use relay_core::{Host, Module, Shutdown};
use relay_module_music::Music;
use serde_json::{json, Value};

#[derive(Default)]
struct Helper {
    calls: Mutex<Vec<(String, Value)>>,
}

impl Helpers for Helper {
    fn find(&self, cap: &str, _op: &str) -> Option<String> {
        (cap == "music").then(|| "Music Mac".to_owned())
    }
    fn paired(&self) -> usize {
        1
    }
    fn list(&self, _cap: &str, _op: &str) -> Vec<HelperSeen> {
        Vec::new()
    }
    fn call_on<'a>(&'a self, _id: &'a str, cap: &'a str, op: &'a str, args: Value) -> BoxFuture<'a, Result<Value, HelperError>> {
        self.call(cap, op, args)
    }
    fn call<'a>(&'a self, _cap: &'a str, op: &'a str, args: Value) -> BoxFuture<'a, Result<Value, HelperError>> {
        self.calls.lock().unwrap().push((op.to_owned(), args));
        let out = if op == "status" {
            json!({"players": [{"player": "spotify", "state": "playing", "volume": 95, "track": "Song", "artist": "Band"}, {"player": "music", "state": "closed", "volume": 0, "track": "", "artist": ""}]})
        } else {
            json!({"done": true})
        };
        Box::pin(async { Ok(out) })
    }
}

#[tokio::test]
async fn a_panel_sees_the_song_and_controls_the_player() {
    let host = Host::new(Shutdown::new());
    let module = Music::new();
    module.attach(&host);
    module.start(host.clone(), json!({})).await.unwrap();
    let pages = host.using::<PanelPages>(&format!("{PANEL_PAGES}music")).unwrap();
    let spotify = page_ref("music", "spotify");
    assert_eq!((pages.list)(), [(spotify.clone(), "Spotify".to_owned()), (page_ref("music", "music"), "Apple Music".to_owned())]);

    let away = (pages.read)(spotify.clone()).await.unwrap();
    assert_eq!(away[0]["label"], "No music computer connected");

    let helper = Arc::new(Helper::default());
    host.provide("core", HELPERS, Arc::new(HelpersCap(Arc::clone(&helper) as _)));
    let buttons = (pages.read)(spotify.clone()).await.unwrap();
    assert_eq!((buttons[0]["label"].as_str(), buttons[0]["on"].as_bool()), (Some("Song - Band"), Some(true)));
    assert_eq!(buttons[1]["label"], "Pause");
    assert_eq!((pages.read)(page_ref("music", "music")).await.unwrap()[0]["label"], "Not open");
    assert_eq!(helper.calls.lock().unwrap().len(), 1, "both pages from one ask");
    assert!((pages.read)("0000000000000000".to_owned()).await.is_none());

    let last = || helper.calls.lock().unwrap().last().unwrap().clone();
    (pages.press)(spotify.clone(), "toggle".to_owned(), String::new()).await.unwrap();
    assert_eq!(last(), ("pause".to_owned(), json!({"player": "spotify"})));
    (pages.press)(spotify.clone(), "up".to_owned(), String::new()).await.unwrap();
    assert_eq!(last(), ("volume".to_owned(), json!({"player": "spotify", "level": 100})));
    assert_eq!((pages.press)(spotify, "quit".to_owned(), String::new()).await, Err("unknown_button"));

    module.stop().await;
    assert!(host.using::<PanelPages>(&format!("{PANEL_PAGES}music")).is_none(), "off, it offers no page");
}

/// Two music computers, one of which drops: `now` is the one Relay would ask.
struct Pair {
    now: Mutex<usize>,
    calls: Mutex<Vec<(usize, String, Value)>>,
}

impl Helpers for Pair {
    fn find(&self, cap: &str, _op: &str) -> Option<String> {
        (cap == "music").then(|| format!("Mac {}", self.now.lock().unwrap()))
    }
    fn paired(&self) -> usize {
        2
    }
    fn list(&self, _cap: &str, _op: &str) -> Vec<HelperSeen> {
        Vec::new()
    }
    fn call_on<'a>(&'a self, _id: &'a str, cap: &'a str, op: &'a str, args: Value) -> BoxFuture<'a, Result<Value, HelperError>> {
        self.call(cap, op, args)
    }
    fn call<'a>(&'a self, _cap: &'a str, op: &'a str, args: Value) -> BoxFuture<'a, Result<Value, HelperError>> {
        let now = *self.now.lock().unwrap();
        self.calls.lock().unwrap().push((now, op.to_owned(), args));
        let (volume, track) = if now == 1 { (80, "Loud") } else { (20, "Quiet") };
        let out = json!({"players": [{"player": "spotify", "state": "playing", "volume": volume, "track": track, "artist": ""}]});
        Box::pin(async { Ok(out) })
    }
}

#[tokio::test]
async fn a_music_computer_taking_over_is_asked_for_its_own_song_and_volume() {
    let host = Host::new(Shutdown::new());
    let module = Music::new();
    module.attach(&host);
    module.start(host.clone(), json!({})).await.unwrap();
    let pair = Arc::new(Pair { now: Mutex::new(1), calls: Mutex::default() });
    host.provide("core", HELPERS, Arc::new(HelpersCap(Arc::clone(&pair) as _)));
    let pages = host.using::<PanelPages>(&format!("{PANEL_PAGES}music")).unwrap();
    let spotify = page_ref("music", "spotify");
    assert_eq!((pages.read)(spotify.clone()).await.unwrap()[0]["label"], "Loud");

    *pair.now.lock().unwrap() = 2;
    (pages.press)(spotify.clone(), "up".to_owned(), String::new()).await.unwrap();
    let (mac, op, args) = pair.calls.lock().unwrap().last().unwrap().clone();
    assert_eq!((mac, op.as_str()), (2, "volume"));
    assert_eq!(args["level"], 30, "one step up from its own 20, not from the first one's 80");
    assert_eq!((pages.read)(spotify).await.unwrap()[0]["label"], "Quiet");
    module.stop().await;
}

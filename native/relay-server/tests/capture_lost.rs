#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The captions' capture says when its audio input is gone, and when it is back (#1049).

use std::sync::Arc;
use std::time::Duration;

use relay_captions::capture::{INPUT_LOST_SENTENCE, NOT_PATCHED_SENTENCE};
use relay_captions::engine::Capture;
use relay_server::captions::TapCapture;
use serde_json::{json, Value};

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..500 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await; // allow-sleep: polls until the bus notices
    }
    panic!("never: {what}");
}

#[tokio::test]
async fn an_unplugged_input_reads_as_lost_and_comes_back() {
    let dir = std::env::temp_dir().join(format!("relay-capture-lost-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), "{}").unwrap();
    let auth = relay_auth::Auth::open(&dir.join("relay.db"), relay_auth::Cost::fast()).await.unwrap();
    let store = Arc::new(relay_server::audio::ConfigStore(Arc::new(relay_config::Settings::new(&dir.join("config.json")))));
    let channels = relay_audio::Channels::new(auth.pool().clone());
    let routing = relay_audio::Routing::new(Arc::clone(&channels), auth.pool().clone());
    let backing = relay_audio::Backing::fake();
    let relay_audio::Backing::Fake(cards) = &backing else { panic!("the fake backend") };
    let cards = Arc::clone(cards);
    let bus = relay_audio::AudioBus::new(backing, store, channels, routing);
    bus.save(&json!({"lanes": [{"lane": 1, "name": "Mic", "source": "portaudio", "device": "Fake Mic", "channel": "mix"}], "outputs": []})).await.unwrap();

    let capture = TapCapture::new(Arc::clone(&bus));
    capture.start("1", false).unwrap();
    let heard = |s: &Value| s["error"].is_null() && s["reconnecting"] == false && s["level"].as_f64().is_some_and(|l| l > 0.0);
    until("sound", || heard(&capture.status())).await;

    cards.set_unplugged("Fake Mic", true);
    until("lost", || capture.status()["error"] == INPUT_LOST_SENTENCE).await;
    let lost = capture.status();
    assert_eq!((lost["running"].clone(), lost["reconnecting"].clone(), lost["level"].clone(), lost["speaking"].clone()), (json!(true), json!(true), json!(0.0), json!(false)));
    until("the time gone is counted", || capture.status()["lost_s"].as_f64().is_some_and(|s| s > 0.0)).await;

    cards.set_unplugged("Fake Mic", false);
    until("recovery", || heard(&capture.status())).await;

    // A lane with nothing patched to it says so.
    capture.start("2", false).unwrap();
    assert_eq!(capture.status()["error"], NOT_PATCHED_SENTENCE);
    capture.stop();
    bus.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

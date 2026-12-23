//! Live runs against the Vercel AI Gateway (#725). They skip unless `VERCEL_API_KEY` is set, so CI and `cargo test` stay offline:
//!
//! ```text
//! set -a; . ../../vercel-test.env; set +a      # from native/relay-captions
//! LIVE_PCM=/path/to/24kHz-mono-s16le.raw cargo nextest run -p relay-captions --test live --no-capture
//! ```
//! `LIVE_PCM` is raw 24 kHz mono 16-bit speech (optional: the Scribe run is skipped without it).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use relay_captions::aimodels::VERCEL_CHAT_URL;
use relay_captions::net::{Https, WebSockets};
use relay_captions::session::{AudioFeed, Session};
use relay_captions::transcribe::Backends;
use relay_captions::translate::{Setup, Translator};
use relay_core::Net;
use serde_json::json;

fn key() -> Option<String> {
    std::env::var("VERCEL_API_KEY").ok().map(|k| k.trim().to_owned()).filter(|k| !k.is_empty())
}

#[tokio::test]
async fn scribe_through_the_live_gateway_commits_a_turn() {
    let (Some(key), Ok(path)) = (key(), std::env::var("LIVE_PCM")) else {
        eprintln!("skipped: needs VERCEL_API_KEY and LIVE_PCM"); // allow-skip: a billed service and a recording
        return;
    };
    let pcm = std::fs::read(path).unwrap();
    let spec = (Backends::builtin().get("scribe").unwrap().session)(&json!({}), &key, "ENGLISH");
    let finals = Arc::new(Mutex::new(Vec::<String>::new()));
    let f = Arc::clone(&finals);
    let session = Session::new("transcribe", spec, Arc::new(WebSockets::new(Net::unrouted())), Arc::new(|_| {}), Arc::new(move |t| f.lock().unwrap().push(t.to_owned())), Arc::new(|| {}));
    let (tx, feed) = AudioFeed::channel(64);
    session.start(feed);
    for chunk in pcm.chunks(4800) {
        tx.push(chunk.to_vec());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tx.push(vec![0u8; 48000]);
    for _ in 0..300 {
        if !finals.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let got = finals.lock().unwrap().join(" ");
    println!("scribe final: {got}");
    assert_eq!(session.state(), "connected", "{:?}", session.error());
    assert!(got.to_lowercase().contains("good morning"), "{got}");
    session.stop().await;
}

#[tokio::test]
async fn translation_through_the_live_gateway_answers_each_language() {
    let Some(key) = key() else { return };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let on_final: relay_captions::translate::Final = Arc::new(move |t, x, _: &[u64]| {
        let _ = tx.send((t.to_owned(), x.to_owned()));
    });
    let tr = Translator::new(Arc::new(Https::new(Net::unrouted())), &Setup { url: VERCEL_CHAT_URL, key: &key, model: "openai/gpt-4o-mini", reasoning_effort: "", source_label: "English" }, on_final, Arc::new(|| {}));
    tr.start();
    tr.set_targets(["es".to_owned(), "fr".to_owned()]);
    tr.submit("Good morning everyone, welcome to church today.");
    let mut got = Vec::new();
    for _ in 0..2 {
        got.push(tokio::time::timeout(Duration::from_secs(30), rx.recv()).await.expect("a translation").unwrap());
    }
    println!("translations: {got:?}");
    assert!(got.iter().any(|(t, x)| t == "es" && !x.is_empty()), "{got:?}");
    assert!(got.iter().any(|(t, x)| t == "fr" && !x.is_empty()), "{got:?}");
    tr.stop();
}

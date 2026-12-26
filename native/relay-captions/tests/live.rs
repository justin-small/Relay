#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Live runs against the Vercel AI Gateway (#725) and OpenRouter. Each skips unless its key (`VERCEL_API_KEY`, `OPENROUTER_API_KEY`) is
//! set, so CI and `cargo test` stay offline:
//!
//! ```text
//! set -a; . ../../vercel-test.env; . ../../openrouter-test.env; set +a      # from native/relay-captions
//! LIVE_PCM=/path/to/24kHz-mono-s16le.raw cargo nextest run -p relay-captions --test live --no-capture
//! ```
//! `LIVE_PCM` is raw 24 kHz mono 16-bit speech that says "good morning" (optional: the Scribe runs are
//! skipped without it).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use relay_captions::aimodels::{Catalogue, OPENROUTER_CHAT_URL, VERCEL_CHAT_URL};
use relay_captions::net::{Https, WebSockets};
use relay_captions::session::{AudioFeed, Session};
use relay_captions::transcribe::Backends;
use relay_captions::translate::{Setup, Translator};
use relay_core::Net;
use serde_json::json;

fn key(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|k| k.trim().to_owned()).filter(|k| !k.is_empty())
}

#[tokio::test]
async fn scribe_through_the_live_gateway_commits_a_turn() {
    commits_a_turn("scribe", "VERCEL_API_KEY").await;
}

#[tokio::test]
async fn scribe_v3_live_through_openrouter_commits_a_turn_and_says_who_spoke() {
    let Some(turns) = commits_a_turn("openrouter", "OPENROUTER_API_KEY").await else { return };
    assert!(!turns.is_empty(), "a speaker turn");
}

/// The speakers heard, or `None` when the run was skipped.
async fn commits_a_turn(backend: &str, key_name: &str) -> Option<Vec<String>> {
    let (Some(key), Ok(path)) = (key(key_name), std::env::var("LIVE_PCM")) else {
        eprintln!("skipped: needs {key_name} and LIVE_PCM"); // allow-skip: a billed service and a recording
        return None;
    };
    let pcm = std::fs::read(path).unwrap();
    let spec = (Backends::builtin().get(backend).unwrap().session)(&json!({}), &key, "ENGLISH");
    let speakers = Arc::new(Mutex::new(Vec::<String>::new()));
    let heard = Arc::clone(&speakers);
    let finals = Arc::new(Mutex::new(Vec::<String>::new()));
    let f = Arc::clone(&finals);
    let session = Session::new("transcribe", spec, Arc::new(WebSockets::new(Net::unrouted())), Arc::new(|_| {}), Arc::new(move |t| f.lock().unwrap().push(t.to_owned())), Arc::new(|| {}))
        .speakers(Some(Arc::new(move |turn| heard.lock().unwrap().push(turn.speaker))), None);
    let (tx, feed) = AudioFeed::channel(64);
    session.start(feed);
    for chunk in pcm.chunks(4800) {
        tx.push(chunk.to_vec());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tx.push(vec![0u8; 48000]);
    // Who spoke follows the line, where the backend says it at all.
    for _ in 0..300 {
        if !finals.lock().unwrap().is_empty() && (backend != "openrouter" || !speakers.lock().unwrap().is_empty()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let got = finals.lock().unwrap().join(" ");
    let turns = speakers.lock().unwrap().clone();
    println!("{backend} final: {got} {turns:?} {}", session.health());
    assert_eq!(session.state(), "connected", "{:?}", session.error());
    assert!(got.to_lowercase().contains("good morning"), "{got}");
    session.stop().await;
    Some(turns)
}

#[tokio::test]
async fn openrouters_live_model_list_has_what_the_tasks_start_on() {
    if key("OPENROUTER_API_KEY").is_none() {
        return;
    }
    let list = Catalogue::openrouter().get(&Https::new(Net::unrouted()), false).await;
    assert_eq!(list["error"], serde_json::Value::Null);
    let ids: Vec<&str> = list["models"].as_array().unwrap().iter().filter_map(|m| m["id"].as_str()).collect();
    for task in &relay_captions::aimodels::TASKS {
        assert!(ids.contains(&task.openrouter_model), "{}", task.openrouter_model);
    }
}

#[tokio::test]
async fn translation_through_the_live_gateway_answers_each_language() {
    answers_each_language("VERCEL_API_KEY", VERCEL_CHAT_URL, "openai/gpt-4o-mini", "").await;
}

#[tokio::test]
async fn translation_through_openrouter_answers_each_language() {
    answers_each_language("OPENROUTER_API_KEY", OPENROUTER_CHAT_URL, "openai/gpt-6-luna", "none").await;
}

async fn answers_each_language(key_name: &str, url: &str, model: &str, reasoning_effort: &str) {
    let Some(key) = key(key_name) else { return };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let on_final: relay_captions::translate::Final = Arc::new(move |t, x, _: &[u64]| {
        let _ = tx.send((t.to_owned(), x.to_owned()));
    });
    let tr = Translator::new(Arc::new(Https::new(Net::unrouted())), &Setup { url, key: &key, model, reasoning_effort, source_label: "English" }, on_final, Arc::new(|| {}));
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

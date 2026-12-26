#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Start, Stop and the status pages read (`app/engine.py`, `app/stream.py`, `app/modules/captions/pipeline.py`), with the capture,
//! the socket and the chat model played by the test.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use relay_captions::capture::Consumers;
use relay_captions::engine::{Alone, Capture, Captions, NotSaved, Outside, Parts, Settings, TargetError, REHEARSAL_REFUSAL, TRANSCRIPTION_STREAM};
use relay_captions::recorder::{read_lines, Recorder};
use relay_captions::redact;
use relay_captions::session::{AudioFeed, Conn, Connect, Incoming, Outgoing, WsRequest};
use relay_captions::transcribe::Backends;
use relay_captions::translate::Chat;
use relay_core::future::BoxFuture;
use relay_core::hub::Hub;
use serde_json::{json, Value};
use tokio::sync::mpsc;

// ---- fakes -------------------------------------------------------------------------------------------------------------

struct Mem {
    cfg: Mutex<Value>,
    dir: PathBuf,
    /// The disk is full: nothing is written.
    full: AtomicBool,
}

fn merge(into: &mut Value, patch: &Value) {
    match (into, patch) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                merge(a.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (slot, v) => *slot = v.clone(),
    }
}

impl Mem {
    /// A test's own change to the settings, which always lands.
    fn save(&self, patch: &Value) {
        Settings::save(self, patch).unwrap();
    }
}

impl Settings for Mem {
    fn get(&self) -> Value {
        self.cfg.lock().unwrap().clone()
    }
    fn save(&self, patch: &Value) -> Result<(), NotSaved> {
        if self.full.load(Ordering::SeqCst) {
            return Err(NotSaved);
        }
        merge(&mut self.cfg.lock().unwrap(), patch);
        Ok(())
    }
    fn blocklist_path(&self) -> PathBuf {
        self.dir.join("blocklist.txt")
    }
    fn recordings_path(&self) -> PathBuf {
        self.dir.join("recordings")
    }
}

struct Mic {
    consumers: Arc<Consumers>,
    open: AtomicBool,
    fail: Mutex<Option<String>>,
    started: Mutex<Vec<(String, bool)>>,
    /// Seconds the input has been gone.
    lost_s: AtomicUsize,
}

impl Capture for Mic {
    fn start(&self, lane: &str, gate: bool) -> Result<(), String> {
        if let Some(e) = self.fail.lock().unwrap().clone() {
            return Err(e);
        }
        self.started.lock().unwrap().push((lane.to_owned(), gate));
        self.open.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn stop(&self) {
        self.open.store(false, Ordering::SeqCst);
    }
    fn status(&self) -> Value {
        json!({"running": self.open.load(Ordering::SeqCst), "level": 0.25, "rms_dbfs": -12.0, "peak_dbfs": -6.0, "clipping": false, "clipped_samples": 0, "speaking": true, "lost_s": self.lost_s.load(Ordering::SeqCst) as f64})
    }
    fn add_consumer(&self) -> (u64, AudioFeed) {
        self.consumers.add()
    }
    fn remove_consumer(&self, id: u64) {
        self.consumers.remove(id);
    }
}

struct Socket {
    events: Mutex<VecDeque<Vec<Value>>>,
    connects: AtomicUsize,
    sent: Arc<Mutex<Vec<Outgoing>>>,
    /// The internet is out: only offline addresses open.
    down: AtomicBool,
    /// The service accepts a connection and drops it at once.
    flapping: AtomicBool,
}

impl Connect for Socket {
    fn offline_ready(&self, _model: &str) -> bool {
        true
    }

    fn open<'a>(&'a self, req: &'a WsRequest) -> BoxFuture<'a, Result<Conn, String>> {
        Box::pin(async move {
            if self.down.load(Ordering::SeqCst) && !req.url.starts_with("offline://") {
                return Err("The service cannot be reached.".to_owned());
            }
            self.connects.fetch_add(1, Ordering::SeqCst);
            let events = self.events.lock().unwrap().pop_front().unwrap_or_default();
            let (out_tx, mut out_rx) = mpsc::channel::<Outgoing>(256);
            let (inc_tx, inc_rx) = mpsc::channel::<Incoming>(256);
            let sent = Arc::clone(&self.sent);
            let flapping = self.flapping.load(Ordering::SeqCst) && !req.url.starts_with("offline://");
            tokio::spawn(async move {
                for e in events {
                    // `true` or `false`: the offline engine fell behind, or caught up.
                    let _ = inc_tx.send(e.as_bool().map_or_else(|| Incoming::Text(e.to_string()), Incoming::Behind)).await;
                }
                if flapping {
                    let _ = inc_tx.send(Incoming::Closed(None)).await;
                }
                while let Some(o) = out_rx.recv().await {
                    sent.lock().unwrap().push(o);
                }
            });
            Ok(Conn { out: out_tx, inc: inc_rx })
        })
    }
}

struct Model {
    calls: Mutex<Vec<(String, Value)>>,
}

impl Chat for Model {
    fn complete<'a>(&'a self, url: &'a str, _key: &'a str, body: &'a Value) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move {
            self.calls.lock().unwrap().push((url.to_owned(), body.clone()));
            let user: Value = serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
            let code = user["languages"].as_object().unwrap().keys().next().unwrap().clone();
            let text = format!("[{code}] {}", user["text"].as_str().unwrap());
            Ok(json!({"choices": [{"message": {"content": json!({code: text}).to_string()}}]}))
        })
    }
}

#[derive(Default)]
struct Room {
    demo: AtomicBool,
    announced: Mutex<Vec<String>>,
}

impl Outside for Room {
    fn demo(&self) -> bool {
        self.demo.load(Ordering::SeqCst)
    }
    fn announce(&self, event: &str) {
        self.announced.lock().unwrap().push(event.to_owned());
    }
    fn pills(&self) -> Value {
        json!([{"id": "obs", "text": "OBS", "count": 1, "href": "/admin/obs"}])
    }
    fn module_status(&self) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        m.insert("propresenter".into(), json!({"lyrics": true, "timers": false}));
        m
    }
}

struct Rig {
    cap: Arc<Captions>,
    mem: Arc<Mem>,
    mic: Arc<Mic>,
    socket: Arc<Socket>,
    model: Arc<Model>,
    room: Arc<Room>,
    hub: Arc<Hub>,
    dir: PathBuf,
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("relay-captions-engine-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn base_cfg() -> Value {
    json!({
        "source_language": "ENGLISH",
        "targets": {"SPANISH": {"enabled": true}, "FRENCH": {"enabled": false}},
        "audio_lane": "lane1",
        "history_lines": 40,
        "default_font_px": 48,
        "stream_captions": true,
        "vercel_api_key": "vk",
        "realtime": {"backend": "scribe", "gate_silence": true},
        "recording": {"enabled": false, "keep_runs": 3},
    })
}

fn rig(name: &str, cfg: Value, scripts: Vec<Vec<Value>>) -> Rig {
    let dir = tmp(name);
    let mem = Arc::new(Mem { cfg: Mutex::new(cfg), dir: dir.clone(), full: AtomicBool::new(false) });
    let hub = Hub::with(Box::new(redact::factory()), Box::new(relay_captions::clock::wall));
    let mic = Arc::new(Mic { consumers: Consumers::new(), open: AtomicBool::new(false), fail: Mutex::new(None), started: Mutex::new(Vec::new()), lost_s: AtomicUsize::new(0) });
    let socket = Arc::new(Socket { events: Mutex::new(scripts.into()), connects: AtomicUsize::new(0), sent: Arc::new(Mutex::new(Vec::new())), down: AtomicBool::new(false), flapping: AtomicBool::new(false) });
    let model = Arc::new(Model { calls: Mutex::new(Vec::new()) });
    let room = Arc::new(Room::default());
    let cap = Captions::new(Parts {
        hub: Arc::clone(&hub),
        settings: std::sync::Arc::clone(&mem) as _,
        capture: std::sync::Arc::clone(&mic) as _,
        chat: std::sync::Arc::clone(&model) as _,
        connect: std::sync::Arc::clone(&socket) as _,
        outside: std::sync::Arc::clone(&room) as _,
        backends: Backends::builtin(),
        recorder: Recorder::default(),
    });
    cap.attach();
    Rig { cap, mem, mic, socket, model, room, hub, dir }
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..400 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

fn finals(sub: &mut relay_core::hub::Subscription) -> Vec<String> {
    let mut out = Vec::new();
    while let Ok(frame) = sub.try_recv() {
        let text = String::from_utf8_lossy(&frame).into_owned();
        if let Some(json) = text.lines().find_map(|l| l.strip_prefix("data: ")) {
            let v: Value = serde_json::from_str(json).unwrap();
            if v["final"] == true {
                out.push(v["text"].as_str().unwrap().to_owned());
            }
        }
    }
    out
}

fn say(text: &str) -> Vec<Value> {
    vec![json!({"type": "transcript-delta", "delta": text}), json!({"type": "transcript-final", "text": text})]
}

// ---- tests -------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn start_runs_captions_and_the_lines_reach_the_viewers_in_both_languages() {
    let r = rig("start", base_cfg(), vec![say("Good morning.")]);
    let mut source = r.hub.subscribe(TRANSCRIPTION_STREAM, "ENGLISH", None, false);
    let mut spanish = r.hub.subscribe("translation", "SPANISH", None, false);
    let status = r.cap.start().await.unwrap();
    assert_eq!((status["running"].clone(), status["captions_running"].clone()), (json!(true), json!(true)));
    assert_eq!(status["stream"]["captions_available"], true);
    assert_eq!(status["backend"]["id"], "scribe");
    assert_eq!(*r.mic.started.lock().unwrap(), [("lane1".to_owned(), true)]);
    assert_eq!(*r.room.announced.lock().unwrap(), ["stream.started"]);
    until("the translation", || r.model.calls.lock().unwrap().len() == 1).await;
    let mut seen = (Vec::new(), Vec::new());
    until("the viewers", || {
        seen.0.extend(finals(&mut source));
        seen.1.extend(finals(&mut spanish));
        !seen.1.is_empty()
    })
    .await;
    assert_eq!(seen.0, ["Good morning."]);
    assert_eq!(seen.1, ["[es] Good morning."]);
    let (url, body) = r.model.calls.lock().unwrap()[0].clone();
    assert_eq!(url, "https://ai-gateway.vercel.sh/v1/chat/completions");
    assert_eq!(body["model"], "openai/gpt-6-luna");
    let live = r.cap.live_targets();
    assert_eq!(live.len(), 1, "only the enabled language is live");
    assert_eq!(live[0]["target"], "SPANISH");
    let status = r.cap.status();
    assert_eq!(status["sessions"].as_array().unwrap().len(), 2, "the transcription session and the translator");
    assert_eq!(status["translation"]["provider"], "vercel");
    let spanish_row = status["targets"].as_array().unwrap().iter().find(|t| t["target"] == "SPANISH").unwrap().clone();
    assert_eq!((spanish_row["enabled"].clone(), spanish_row["live"].clone()), (json!(true), json!(true)));
    r.cap.stop().await;
    assert_eq!(*r.room.announced.lock().unwrap(), ["stream.started", "stream.stopped"]);
}

#[tokio::test]
async fn stop_closes_everything_and_the_status_goes_quiet() {
    let r = rig("stop", base_cfg(), vec![]);
    r.cap.start().await.unwrap();
    until("a consumer", || r.mic.consumers.len() == 1).await;
    let status = r.cap.stop().await;
    assert_eq!((status["running"].clone(), status["captions_running"].clone(), status["started_at"].clone()), (json!(false), json!(false), Value::Null));
    assert!(!r.mic.open.load(Ordering::SeqCst), "the capture is closed");
    assert!(r.mic.consumers.is_empty(), "the session's audio queue is removed");
    assert_eq!(status["sessions"], json!([]));
    assert_eq!(status["backend"], Value::Null);
    assert!(r.cap.live_targets().is_empty());
}

#[tokio::test]
async fn rehearsal_mode_refuses_a_real_start_with_its_own_sentence() {
    let r = rig("rehearsal", base_cfg(), vec![]);
    r.room.demo.store(true, Ordering::SeqCst);
    let err = r.cap.start().await.unwrap_err();
    assert_eq!((err.key, err.message.as_str()), ("rehearsal", REHEARSAL_REFUSAL));
    assert!(r.mic.started.lock().unwrap().is_empty(), "nothing was opened");
    assert_eq!(r.cap.last_error(), None, "the refusal answers one press and is not sticky");
    assert_eq!(r.socket.connects.load(Ordering::SeqCst), 0);
    assert_eq!(r.cap.status()["running"], false);
}

#[tokio::test]
async fn a_missing_key_refuses_the_start_and_names_the_key() {
    let mut cfg = base_cfg();
    cfg["vercel_api_key"] = json!("");
    cfg["openai_api_key"] = json!("");
    let r = rig("nokey", cfg, vec![]);
    let err = r.cap.start().await.unwrap_err();
    assert_eq!(err.key, "no_vercel_key");
    assert!(err.message.starts_with("No Vercel AI Gateway API key set."));
    assert_eq!(r.cap.last_error().as_deref(), Some(err.message.as_str()), "this one stays in the panel");
    assert_eq!(r.cap.status()["running"], false);
    // OpenAI chosen with no key names the OpenAI key.
    r.mem.save(&json!({"realtime": {"backend": "openai"}}));
    assert_eq!(r.cap.start().await.unwrap_err().key, "no_key");
}

#[tokio::test]
async fn an_install_with_only_the_openai_key_runs_on_openai_and_says_why() {
    let mut cfg = base_cfg();
    cfg["vercel_api_key"] = json!("");
    cfg["openai_api_key"] = json!("ok");
    let r = rig("fallback", cfg, vec![]);
    let status = r.cap.start().await.unwrap();
    assert_eq!(status["backend"]["id"], "openai");
    assert!(status["backend"]["warning"].as_str().unwrap().contains("needs a Vercel AI Gateway key"));
    assert_eq!(status["translation"]["provider"], "openai");
    r.cap.stop().await;
}

#[tokio::test]
async fn a_capture_that_cannot_open_refuses_the_start_with_the_devices_own_sentence() {
    let r = rig("capture", base_cfg(), vec![]);
    *r.mic.fail.lock().unwrap() = Some("The input \"Scarlett\" could not be opened.".to_owned());
    let err = r.cap.start().await.unwrap_err();
    assert_eq!((err.key, err.message.as_str()), ("capture", "The input \"Scarlett\" could not be opened."));
    assert_eq!(r.cap.status()["running"], false, "nothing is left half started");
    assert!(r.room.announced.lock().unwrap().is_empty());
    assert_eq!(r.socket.connects.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn captions_say_so_when_nothing_is_enabled_or_nothing_can_translate() {
    let mut cfg = base_cfg();
    cfg["targets"]["SPANISH"]["enabled"] = json!(false);
    let r = rig("notargets", cfg, vec![]);
    r.cap.start().await.unwrap();
    assert_eq!(r.cap.last_error().as_deref(), Some("No target language is enabled, so captions run without translation. Turn one on."));
    assert!(r.cap.running(), "and the captions still run");
    r.cap.stop().await;
    // A target on, and the transcription key saved, but a translation key that is not: the translation task has the same key here, so
    // blank it after the fact by routing translation to the OpenAI key.
    r.mem.save(&json!({"targets": {"SPANISH": {"enabled": true}}, "ai": {"tasks": {"translation": {"provider": "openai"}}}}));
    r.cap.start().await.unwrap();
    assert!(r.cap.last_error().unwrap().starts_with("Captions are running, but translating them needs"));
    r.cap.stop().await;
}

#[tokio::test]
async fn a_blocked_word_never_reaches_the_viewers_the_model_or_the_file() {
    let mut cfg = base_cfg();
    cfg["recording"]["enabled"] = json!(true);
    let r = rig("blocked", cfg, vec![say("Well damn that is fast.")]);
    std::fs::write(r.mem.blocklist_path(), "# words\ndamn\n").unwrap();
    r.cap.start().await.unwrap();
    until("the model asked", || r.model.calls.lock().unwrap().len() == 1).await;
    let body = r.model.calls.lock().unwrap()[0].1.clone();
    let user: Value = serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(user["text"], "Well that is fast.", "the model is sent the line as published");
    until("two lines recorded", || {
        let recorder = r.cap.recorder().lock().unwrap();
        recorder.run_id().and_then(|id| recorder.run_dir(id)).is_some_and(|d| read_lines(&d).len() == 2)
    })
    .await;
    r.cap.stop().await;
    let run = r.mem.recordings_path().read_dir().unwrap().next().unwrap().unwrap().path();
    let rows = read_lines(&run);
    let texts: Vec<&str> = rows.iter().map(|v| v["text"].as_str().unwrap()).collect();
    assert!(texts.contains(&"Well that is fast.") && texts.contains(&"[es] Well that is fast."), "{texts:?}");
    assert!(!std::fs::read_to_string(run.join("lines.jsonl")).unwrap().contains("damn"));
    let of = |stream: &str| rows.iter().find(|v| v["stream"] == stream).unwrap();
    assert_eq!(of("translation")["src"], json!([of("transcription")["seq"]]), "the translation names the line it answers");
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(run.join("meta.json")).unwrap()).unwrap();
    assert_eq!((meta["lines"].clone(), meta["ended"].is_null(), meta["targets"].clone()), (json!(2), false, json!(["SPANISH"])));
}

#[tokio::test]
async fn switching_a_target_is_saved_and_a_running_translator_follows_at_once() {
    let r = rig("target", base_cfg(), vec![say("Hello.")]);
    r.cap.start().await.unwrap();
    until("translated", || r.model.calls.lock().unwrap().len() == 1).await;
    let status = r.cap.set_target("FRENCH", true).await.unwrap();
    assert_eq!(r.mem.get()["targets"]["FRENCH"]["enabled"], true, "saved");
    assert_eq!(status["targets"].as_array().unwrap().iter().filter(|t| t["live"] == true).count(), 2);
    let status = r.cap.set_target("SPANISH", false).await.unwrap();
    assert_eq!(r.cap.live_targets().len(), 1);
    assert_eq!(status["targets"].as_array().unwrap().iter().find(|t| t["target"] == "SPANISH").unwrap()["enabled"], false);
    assert!(r.cap.set_target("KLINGON", true).await.is_err(), "unknown");
    assert!(r.cap.set_target("ENGLISH", true).await.is_err(), "the source language is not offered");
    r.mem.full.store(true, Ordering::SeqCst);
    assert_eq!(r.cap.set_target("SPANISH", true).await.unwrap_err(), TargetError::NotSaved);
    assert_eq!(r.cap.live_targets().len(), 1, "a change that could not be saved is not applied");
    r.cap.stop().await;
}

#[tokio::test]
async fn apply_ai_moves_the_translator_without_touching_the_session() {
    let r = rig("ai", base_cfg(), vec![]);
    r.cap.start().await.unwrap();
    until("connected", || r.socket.connects.load(Ordering::SeqCst) == 1).await;
    assert_eq!(r.cap.status()["translation"]["model"], "openai/gpt-6-luna");
    r.mem.save(&json!({"ai": {"tasks": {"translation": {"model": "openai/other-model"}}}}));
    let status = r.cap.apply_ai().await;
    assert_eq!(status["translation"]["model"], "openai/other-model");
    assert_eq!(r.socket.connects.load(Ordering::SeqCst), 1, "the transcription session was not cycled");
    r.cap.stop().await;
}

#[tokio::test]
async fn restart_cycles_the_session() {
    let r = rig("restart", base_cfg(), vec![]);
    r.cap.start().await.unwrap();
    until("first connect", || r.socket.connects.load(Ordering::SeqCst) == 1).await;
    let status = r.cap.restart().await;
    assert_eq!(status["captions_running"], true);
    until("second connect", || r.socket.connects.load(Ordering::SeqCst) == 2).await;
    assert_eq!(r.mic.started.lock().unwrap().len(), 2);
    r.cap.stop().await;
    assert_eq!(r.cap.restart().await["captions_running"], false, "restarting a stopped relay does nothing");
}

#[tokio::test]
async fn with_captions_turned_off_start_opens_the_stream_and_runs_none() {
    let mut cfg = base_cfg();
    cfg["stream_captions"] = json!(false);
    let r = rig("nocaptions", cfg, vec![]);
    let status = r.cap.start().await.unwrap();
    assert_eq!((status["running"].clone(), status["captions_running"].clone()), (json!(true), json!(false)));
    assert!(r.mic.started.lock().unwrap().is_empty());
    // Turning them on in settings is followed live, without a stop; off again stops only the captions.
    r.mem.save(&json!({"stream_captions": true}));
    r.cap.apply_parts().await;
    assert_eq!(r.cap.status()["captions_running"], true);
    r.mem.save(&json!({"stream_captions": false}));
    r.cap.apply_parts().await;
    let status = r.cap.status();
    assert_eq!((status["running"].clone(), status["captions_running"].clone()), (json!(true), json!(false)));
    assert!(!r.mic.open.load(Ordering::SeqCst));
    r.cap.stop().await;
}

#[tokio::test]
async fn captions_count_as_dropped_only_when_nobody_asked_for_them_to_stop() {
    let r = rig("dropped", base_cfg(), vec![]);
    assert!(!r.cap.dropped(), "never started");
    r.cap.start().await.unwrap();
    assert!(!r.cap.dropped(), "running");
    // A restart that cannot reopen the input leaves the show running with no captions.
    *r.mic.fail.lock().unwrap() = Some("The input is gone.".to_owned());
    r.cap.restart().await;
    assert!(r.cap.dropped());
    r.mem.save(&json!({"stream_captions": false}));
    assert!(!r.cap.dropped(), "switched off on purpose");
    r.mem.save(&json!({"stream_captions": true}));
    r.cap.stop().await;
    assert!(!r.cap.dropped(), "stopped on purpose");
}

#[tokio::test]
async fn a_refused_part_refuses_the_whole_start() {
    let mut cfg = base_cfg();
    cfg["vercel_api_key"] = json!("");
    let r = rig("refused", cfg, vec![]);
    assert!(r.cap.start().await.is_err());
    let status = r.cap.status();
    assert_eq!(status["running"], false, "the stream did not open");
    assert!(r.room.announced.lock().unwrap().is_empty(), "no module was told to start");
    // Start twice is one start.
    r.mem.save(&json!({"vercel_api_key": "vk"}));
    r.cap.start().await.unwrap();
    r.cap.start().await.unwrap();
    assert_eq!(r.room.announced.lock().unwrap().len(), 1);
    r.cap.stop().await;
}

#[tokio::test]
async fn while_the_module_is_off_the_engine_answers_with_captions_idle() {
    let r = rig("off", base_cfg(), vec![]);
    r.cap.detach();
    let status = r.cap.start().await.unwrap();
    assert_eq!((status["running"].clone(), status["captions_running"].clone()), (json!(true), json!(false)), "Start opens the stream and runs no captions");
    assert_eq!(status["stream"]["captions_available"], false);
    assert_eq!(status["audio"], json!({}));
    assert!(r.mic.started.lock().unwrap().is_empty());
    assert_eq!(r.cap.meter()["level"], 0.0);
    r.cap.stop().await;
}

#[tokio::test]
async fn the_meter_is_the_small_slice_and_the_targets_payload_carries_what_modules_add() {
    let r = rig("payload", base_cfg(), vec![]);
    r.cap.start().await.unwrap();
    let meter = r.cap.meter();
    assert_eq!(meter["type"], "meter");
    assert_eq!((meter["level"].clone(), meter["rms_dbfs"].clone(), meter["speaking"].clone()), (json!(0.25), json!(-12.0), json!(true)));
    assert_eq!(meter["sessions"][0]["name"], "transcribe");
    assert_eq!(meter["sessions"], r.cap.status()["sessions"], "cost and last text move with the meter");
    let t = r.cap.targets_payload();
    assert_eq!((t["type"].clone(), t["running"].clone(), t["font_px"].clone(), t["status"].clone()), (json!("targets"), json!(true), json!(48), json!(true)));
    assert_eq!(t["clock"], json!(true), "the panels are offered the Clock view (#222)");
    assert_eq!(t["source"], json!({"lang": "ENGLISH", "label": "English", "iso": "en", "script": "latin"}));
    assert_eq!(t["pills"][0]["id"], "obs");
    assert_eq!(t["propresenter"], json!({"lyrics": true, "timers": false}), "a module's answer overrides the default");
    assert_eq!(t["service"], json!([]));
    r.cap.stop().await;
}

#[tokio::test]
async fn in_rehearsal_mode_the_enabled_targets_show_as_live_and_the_script_drives_the_viewers() {
    let r = rig("demo", base_cfg(), vec![]);
    r.room.demo.store(true, Ordering::SeqCst);
    let api = r.cap.api_targets();
    assert!(api.get("type").is_none());
    assert_eq!((api["live"][0]["target"].clone(), api["live"][0]["state"].clone(), api["running"].clone()), (json!("SPANISH"), json!("demo"), json!(true)));
    let mut source = r.hub.subscribe(TRANSCRIPTION_STREAM, "ENGLISH", None, false);
    let mut spanish = r.hub.subscribe("translation", "SPANISH", None, false);
    r.cap.start_rehearsal(0.01);
    let mut got = (Vec::new(), Vec::new());
    until("a canned line in both languages", || {
        got.0.extend(finals(&mut source));
        got.1.extend(finals(&mut spanish));
        !got.0.is_empty() && !got.1.is_empty()
    })
    .await;
    assert_eq!(got.0[0], "Good afternoon everyone, and thank you for coming.");
    assert_eq!(got.1[0], "Buenas tardes a todos, y gracias por venir.");
    r.cap.shutdown().await;
    let _ = r.dir;
    let _ = Alone;
}

#[tokio::test]
async fn an_outage_moves_captions_offline_and_recovery_moves_them_back() {
    let mut cfg = base_cfg();
    cfg["realtime"] = json!({"backend": "scribe", "offline_fallback": true, "offline_after_s": 0.2, "offline_probe_s": 0.2});
    let r = rig("failover", cfg, Vec::new());
    r.socket.down.store(true, Ordering::SeqCst);
    r.cap.start().await.unwrap();
    let backend = || r.cap.status()["backend"]["id"].clone();
    assert_eq!(backend(), "scribe");

    until("offline takes over", || backend() == "offline").await;
    assert_eq!(r.cap.status()["backend"]["warning"], relay_captions::engine::OFFLINE_WARNING);

    r.socket.down.store(false, Ordering::SeqCst);
    until("the service is used again", || backend() == "scribe").await;
    assert!(r.cap.status()["backend"]["warning"].is_null());
    r.cap.stop().await;
}

#[tokio::test]
async fn without_the_fallback_an_outage_stays_on_the_chosen_service() {
    let r = rig("no-failover", base_cfg(), Vec::new());
    r.socket.down.store(true, Ordering::SeqCst);
    r.cap.start().await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await; // allow-sleep: shows that no switch happens
    assert_eq!(r.cap.status()["backend"]["id"], "scribe");
    r.cap.stop().await;
}

// ---- lost audio, failed restarts and recording failures (#1049) --------------------------------------------------------

#[tokio::test]
async fn a_stop_during_a_restart_leaves_captions_stopped() {
    let mut cfg = base_cfg();
    cfg["recording"]["enabled"] = json!(true);
    let r = rig("stoprestart", cfg, vec![]);
    r.cap.start().await.unwrap();
    until("connected", || r.socket.connects.load(Ordering::SeqCst) == 1).await;
    tokio::join!(r.cap.restart(), async {
        tokio::task::yield_now().await;
        r.cap.stop().await
    });
    let status = r.cap.status();
    assert_eq!((status["running"].clone(), status["captions_running"].clone()), (json!(false), json!(false)));
    assert!(!r.mic.open.load(Ordering::SeqCst));
}

#[tokio::test]
async fn start_tries_captions_again_when_a_restart_failed() {
    let r = rig("again", base_cfg(), vec![]);
    r.cap.start().await.unwrap();
    *r.mic.fail.lock().unwrap() = Some("The input is gone.".to_owned());
    assert_eq!(r.cap.restart().await["captions_down"], true);
    assert_eq!(r.cap.start().await.unwrap_err().key, "capture", "it does not say it worked");
    assert_eq!(r.cap.status()["running"], true, "the show goes on");
    *r.mic.fail.lock().unwrap() = None;
    let status = r.cap.start().await.unwrap();
    assert_eq!((status["captions_running"].clone(), status["captions_down"].clone()), (json!(true), json!(false)));
    assert_eq!(r.room.announced.lock().unwrap().len(), 1, "the stream was started once");
    r.cap.stop().await;
}

#[tokio::test]
async fn a_session_that_gave_up_or_a_long_lost_input_counts_as_dropped_and_a_new_key_reopens() {
    let refused = vec![json!({"type": "error", "error": {"message": "Incorrect API key provided."}})];
    let r = rig("gaveup", base_cfg(), vec![refused]);
    r.cap.start().await.unwrap();
    until("dropped", || r.cap.dropped()).await;
    r.mem.save(&json!({"vercel_api_key": "vk2"}));
    r.cap.apply_keys().await;
    until("a new session", || r.socket.connects.load(Ordering::SeqCst) == 2).await;
    until("working", || !r.cap.dropped()).await;
    r.cap.apply_keys().await;
    assert_eq!(r.socket.connects.load(Ordering::SeqCst), 2, "a working session is left alone");
    r.mic.lost_s.store(3, Ordering::SeqCst);
    assert!(!r.cap.dropped(), "a short gap");
    r.mic.lost_s.store(60, Ordering::SeqCst);
    assert!(r.cap.dropped());
    r.cap.stop().await;
    assert!(!r.cap.dropped());
}

#[tokio::test]
async fn the_last_line_before_stop_is_translated() {
    let r = rig("lastline", base_cfg(), vec![vec![json!({"type": "transcript-partial", "text": "Amen"})]]);
    let mut source = r.hub.subscribe(TRANSCRIPTION_STREAM, "ENGLISH", None, false);
    let mut spanish = r.hub.subscribe("translation", "SPANISH", None, false);
    r.cap.start().await.unwrap();
    until("the open line", || std::iter::from_fn(|| source.try_recv().ok()).any(|f| String::from_utf8_lossy(&f).contains("Amen"))).await;
    r.cap.stop().await;
    assert_eq!(finals(&mut spanish), ["[es] Amen"]);
}

#[tokio::test]
async fn a_recording_that_cannot_start_is_in_the_status() {
    let mut cfg = base_cfg();
    cfg["recording"]["enabled"] = json!(true);
    let r = rig("norecord", cfg, vec![]);
    // A file where the recordings folder should be.
    std::fs::write(r.mem.recordings_path(), "").unwrap();
    let status = r.cap.start().await.unwrap();
    assert_eq!(status["recording"], json!({"on": false, "run": null, "error": relay_captions::recorder::NOT_STARTED_SENTENCE}));
    r.cap.stop().await;
    std::fs::remove_file(r.mem.recordings_path()).unwrap();
    let status = r.cap.start().await.unwrap();
    assert_eq!((status["recording"]["on"].clone(), status["recording"]["error"].clone()), (json!(true), Value::Null));
    r.cap.stop().await;
}

fn fallback_cfg() -> Value {
    let mut cfg = base_cfg();
    cfg["realtime"] = json!({"backend": "scribe", "offline_fallback": true, "offline_after_s": 0.2, "offline_probe_s": 60});
    cfg
}

#[tokio::test]
async fn a_recoverable_error_does_not_move_captions_offline() {
    let odd = vec![json!({"type": "error", "error": {"message": "Something odd happened."}}), json!({"type": "transcript-partial", "text": "Still"})];
    let r = rig("no-failover-error", fallback_cfg(), vec![odd]);
    r.cap.start().await.unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await; // allow-sleep: shows that no switch happens
    assert_eq!(r.cap.status()["backend"]["id"], "scribe");
    r.cap.stop().await;
}

#[tokio::test]
async fn a_service_that_accepts_and_drops_moves_captions_offline() {
    let r = rig("flapping", fallback_cfg(), Vec::new());
    r.socket.flapping.store(true, Ordering::SeqCst);
    r.cap.start().await.unwrap();
    until("offline takes over", || r.cap.status()["backend"]["id"] == "offline").await;
    r.cap.stop().await;
}

#[tokio::test]
async fn a_new_start_empties_every_language_of_the_last_services_lines() {
    let r = rig("empty-languages", base_cfg(), vec![say("Good morning.")]);
    let history = || {
        let frame = r.hub.subscribe("translation", "SPANISH", None, false).try_recv().unwrap();
        let text = String::from_utf8_lossy(&frame).into_owned();
        let v: Value = serde_json::from_str(text.lines().find_map(|l| l.strip_prefix("data: ")).unwrap()).unwrap();
        v["lines"].as_array().unwrap().len()
    };
    r.cap.start().await.unwrap();
    until("the translation is kept", || history() == 1).await;
    r.cap.stop().await;
    r.cap.start().await.unwrap();
    assert_eq!(history(), 0);
    r.cap.stop().await;
}

#[tokio::test]
async fn the_missing_language_and_key_warnings_follow_what_is_changed_while_running() {
    let mut cfg = base_cfg();
    cfg["targets"]["SPANISH"]["enabled"] = json!(false);
    cfg["ai"] = json!({"tasks": {"translation": {"provider": "openai"}}});
    cfg["openai_api_key"] = json!("ok");
    let r = rig("warnings", cfg, vec![]);
    r.cap.start().await.unwrap();
    assert_eq!(r.cap.last_error().as_deref(), Some(relay_captions::engine::NO_TARGET_WARNING));
    r.cap.set_target("SPANISH", true).await.unwrap();
    assert_eq!(r.cap.status()["error"], Value::Null, "a language was turned on");
    r.mem.save(&json!({"openai_api_key": "", "vercel_api_key": ""}));
    r.cap.apply_ai().await;
    assert!(r.cap.last_error().unwrap().starts_with("Captions are running, but translating them needs"));
    r.mem.save(&json!({"openai_api_key": "ok"}));
    r.cap.apply_ai().await;
    assert_eq!(r.cap.last_error(), None, "the key was added");
    r.cap.set_target("SPANISH", false).await.unwrap();
    assert_eq!(r.cap.last_error().as_deref(), Some(relay_captions::engine::NO_TARGET_WARNING));
    r.cap.stop().await;
    assert_eq!(r.cap.last_error(), None, "nothing is running to warn about");
}

#[tokio::test]
async fn an_offline_engine_that_cannot_keep_up_is_told_to_the_operator_until_it_can() {
    let slow = rig("behind", base_cfg(), vec![vec![json!(true)]]);
    slow.cap.start().await.unwrap();
    until("the warning", || slow.cap.last_error().as_deref() == Some(relay_captions::offline::BEHIND)).await;
    let status = slow.cap.status();
    assert_eq!((status["error"].as_str(), status["captions_running"].as_bool()), (Some(relay_captions::offline::BEHIND), Some(true)), "captions go on, late");
    slow.cap.stop().await;
    assert_eq!(slow.cap.last_error(), None);

    let mut script = vec![json!(true), json!(false)];
    script.extend(say("Good morning."));
    let recovered = rig("caught-up", base_cfg(), vec![script]);
    recovered.cap.start().await.unwrap();
    until("the line after it", || recovered.model.calls.lock().unwrap().len() == 1).await;
    assert_eq!(recovered.cap.last_error(), None);
    recovered.cap.stop().await;
}

#[test]
fn a_target_set_too_large_for_a_panel_gives_up_entries_until_it_fits() {
    use relay_captions::engine::{fit_targets, TARGETS_BYTES_MAX};
    let name = "é".repeat(300);
    let list = |n: usize| Value::Array((0..n).map(|i| json!({"page": i, "name": name})).collect());
    // Everything the server offers at once, each list full and every name long.
    let mut out = json!({"source": {"lang": "ENGLISH"}, "live": [], "button_pages": list(8), "tally": list(12), "signage": list(8),
        "video": list(8), "desks": list(4), "talk": list(8), "service": list(12), "pills": list(4)});
    assert!(fit_targets(&mut out) > 0);
    assert!(serde_json::to_string(&out).unwrap().len() <= TARGETS_BYTES_MAX);
    assert_eq!(out["desks"].as_array().unwrap().len(), 4, "the lists that give way are the long ones");
    let mut small = json!({"button_pages": [{"page": "a", "name": "Lights"}]});
    assert_eq!(fit_targets(&mut small), 0);
    assert_eq!(small["button_pages"].as_array().unwrap().len(), 1);
}

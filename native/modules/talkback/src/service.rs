//! The talkback engine (`service.py`): the crew's talkback mic, transcribed on a session of its own.
//!
//! It is separate from the caption feed: its own lane tap, its own transcription session (opened through core's `core.transcription`), its own start, stop
//! and restart, its own error state. It never translates and never touches the hub: the text lives here, in a short ring and a list of listeners, so none of
//! it can reach the transcription or translation feeds, a recording or an export.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use relay_core::caps::{Ear, SessionRequest, SessionRefused, Session, TalkbackLines, TranscriptionCap, TALKBACK_LINES, TRANSCRIPTION};
use relay_core::{Health, HealthState, Host};
use serde_json::{json, Value};

use crate::ring::{Catchup, Ring};
use crate::settings::clean_settings;
use crate::KEY;

pub const MAX_LINES: usize = 200;
pub const MAX_LINE_CHARS: usize = 2000;
/// The session's name in the logs.
const NAME: &str = "talkback";

pub const CAPTURE_SENTENCE: &str = "The talkback lane could not be opened. Check the audio bus is on and a mic is patched to it.";

/// The fixed sentence for each way a start is refused, by key (`START_MESSAGES`: the captions' own, then two of Talkback's).
pub fn start_message(key: &str) -> Option<&'static str> {
    Some(match key {
        "rehearsal" => "Rehearsal mode: capture is disabled so nothing is billed. The viewer pages are showing canned captions. Restart Relay without RELAY_DEMO=1 to go live.",
        "no_key" => "No OpenAI API key set. Add one in the admin panel.",
        "no_vercel_key" => "No Vercel AI Gateway API key set. Add one in the admin panel, or pick OpenAI to transcribe.",
        "no_translation_key" => "Captions are running, but translating them needs a Vercel AI Gateway key or an OpenAI key. Add one in the admin panel.",
        "no_backend_key" => "The transcription backend needs a key that is not set. Add it in the admin panel.",
        "no_lane" => "Pick the audio bus lane that carries the talkback mic.",
        "no_loop" => "Talkback is not running yet. Try again in a moment.",
        _ => return None,
    })
}

/// A start that cannot go ahead. `key` names its sentence in [`start_message`]; `message` is what the status shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub key: &'static str,
    pub message: String,
}

impl Refused {
    pub fn of(key: &'static str) -> Self {
        Self { key, message: start_message(key).unwrap_or(CAPTURE_SENTENCE).to_owned() }
    }

    /// A fixed sentence for the route to answer with, never the cause's own text.
    pub fn sentence(&self) -> &'static str {
        start_message(self.key).unwrap_or(CAPTURE_SENTENCE)
    }
}

impl From<SessionRefused> for Refused {
    fn from(r: SessionRefused) -> Self {
        Self { key: r.key, message: if r.message.is_empty() { start_message(r.key).unwrap_or(CAPTURE_SENTENCE).to_owned() } else { r.message } }
    }
}

type Listener = Arc<dyn Fn(&Value) + Send + Sync>;

struct State {
    running: bool,
    started_at: Option<f64>,
    last_error: Option<String>,
    session: Option<Arc<dyn Session>>,
    backend: Value,
    language: String,
    lane: i64,
    /// Seconds sent and cost of sessions that ended, so a restart does not reset what the operator is billed.
    past_audio_s: f64,
    past_cost: f64,
    partial: String,
    lines: Ring,
    /// Which session's text is kept: a restart opens the new session before closing the old one, and the old one's late words are dropped.
    gen: u64,
    /// Names this run of the server: line ids restart from 1 with it, so a client that kept ids from another epoch must start over.
    epoch: String,
    listeners: Vec<(u64, Listener)>,
}

impl State {
    fn new() -> Self {
        Self {
            running: false,
            started_at: None,
            last_error: None,
            session: None,
            backend: Value::Null,
            language: String::new(),
            lane: 0,
            past_audio_s: 0.0,
            past_cost: 0.0,
            partial: String::new(),
            lines: Ring::new(MAX_LINES),
            gen: 0,
            epoch: format!("{:x}", SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())),
            listeners: Vec::new(),
        }
    }
}

pub struct Service {
    host: Host,
    state: Mutex<State>,
    /// One start, stop or restart at a time.
    op: tokio::sync::Mutex<()>,
    bound: AtomicBool,
    next_listener: AtomicU64,
    next_gen: AtomicU64,
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn round(x: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (x * k).round() / k
}

impl Service {
    pub fn new(host: Host) -> Arc<Self> {
        Arc::new(Self { host, state: Mutex::new(State::new()), op: tokio::sync::Mutex::new(()), bound: AtomicBool::new(false), next_listener: AtomicU64::new(1), next_gen: AtomicU64::new(1) })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn cap(&self) -> Option<Arc<TranscriptionCap>> {
        self.host.using::<TranscriptionCap>(TRANSCRIPTION)
    }

    pub fn settings(&self) -> Value {
        clean_settings(&self.host.settings(KEY).unwrap_or_default())
    }

    // -- module life ----------------------------------------------------------------------------------------------
    /// Offer what a later screen needs to show the text: the newest lines, and a way to hear each new one.
    pub fn provide(self: &Arc<Self>) {
        let (recent, listen) = (Arc::clone(self), Arc::clone(self));
        self.host.provide(
            KEY,
            TALKBACK_LINES,
            Arc::new(TalkbackLines { recent: Box::new(move |limit| recent.recent(limit)), subscribe: Box::new(move |ear| listen.subscribe(ear)) }),
        );
    }

    pub fn bind(&self) {
        self.bound.store(true, Ordering::SeqCst);
    }

    pub async fn shutdown(&self) {
        let _ = self.stop().await;
        self.bound.store(false, Ordering::SeqCst);
    }

    // -- listeners ------------------------------------------------------------------------------------------------
    /// Call `ear` for every talkback event. Returns the way out.
    pub fn subscribe(self: &Arc<Self>, ear: Ear) -> Box<dyn FnOnce() + Send> {
        let id = self.next_listener.fetch_add(1, Ordering::SeqCst);
        self.lock().listeners.push((id, Arc::from(ear)));
        let me = Arc::downgrade(self);
        Box::new(move || {
            if let Some(s) = me.upgrade() {
                s.lock().listeners.retain(|(i, _)| *i != id);
            }
        })
    }

    fn tell(&self, event: &Value) {
        let ears: Vec<Listener> = self.lock().listeners.iter().map(|(_, f)| Arc::clone(f)).collect();
        for f in ears {
            // A listener's fault never stops the session.
            if catch_unwind(AssertUnwindSafe(|| f(event))).is_err() {
                tracing::error!("talkback listener failed");
            }
        }
    }

    /// The newest `limit` lines, oldest first.
    pub fn recent(&self, limit: usize) -> Vec<Value> {
        self.lock().lines.recent(limit)
    }

    /// Names this run of the server; see [`Catchup`] and the contract in `docs/rust-server.md`.
    pub fn epoch(&self) -> String {
        self.lock().epoch.clone()
    }

    /// The id of the newest line said so far (0 before the first).
    pub fn last_seq(&self) -> u64 {
        self.lock().lines.last()
    }

    /// What a client missed: the lines after id `since`, each once, in order. `epoch` is the one the client last saw, if it kept it; a different one means
    /// the server restarted and the client starts over (`reset`). `lost` counts lines that left the ring before the client asked.
    pub fn since(&self, since: u64, epoch: Option<&str>) -> Catchup {
        let st = self.lock();
        st.lines.since(since, epoch.is_some_and(|e| e != st.epoch))
    }

    fn on_delta(&self, text: &str) {
        let partial = {
            let mut st = self.lock();
            let all: Vec<char> = st.partial.chars().chain(text.chars()).collect();
            st.partial = all[all.len().saturating_sub(MAX_LINE_CHARS)..].iter().collect();
            st.partial.clone()
        };
        self.tell(&json!({"type": "delta", "text": partial}));
    }

    fn on_final(&self, text: &str) {
        let text: String = text.trim().chars().take(MAX_LINE_CHARS).collect();
        let line = {
            let mut st = self.lock();
            st.partial.clear();
            if text.is_empty() {
                return;
            }
            st.lines.push(now(), &text)
        };
        let mut event = json!({"type": "line", "epoch": self.epoch()});
        if let (Some(e), Some(l)) = (event.as_object_mut(), line.as_object()) {
            e.extend(l.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        self.tell(&event);
    }

    // -- control --------------------------------------------------------------------------------------------------
    /// What a start would run on, or [`Refused`]: the lane, the sentence for the backend, the language.
    fn plan(&self, cap: &TranscriptionCap) -> Result<(usize, Value, String), Refused> {
        let mine = self.settings();
        let lane = mine["lane"].as_i64().unwrap_or(0);
        if lane == 0 {
            return Err(Refused::of("no_lane"));
        }
        let backend = mine["backend"].as_str().unwrap_or("");
        let language = mine["source_language"].as_str().unwrap_or("");
        let planned = cap.0.plan(backend, language).map_err(Refused::from)?;
        Ok((usize::try_from(lane).unwrap_or(0), planned, language.to_owned()))
    }

    pub async fn start(self: &Arc<Self>) -> Result<Value, Refused> {
        let Some(cap) = self.cap().filter(|_| self.bound.load(Ordering::SeqCst)) else {
            // Rehearsal opens no billed session, and talkback is a billed one: it refuses like the main engine, but a module with no engine behind it just is not ready.
            return Err(Refused::of("no_loop"));
        };
        // Rehearsal opens no billed session, and talkback is a billed session: refuse like the main engine.
        if cap.0.demo() {
            self.lock().last_error = None;
            return Err(Refused::of("rehearsal"));
        }
        let _op = self.op.lock().await;
        let (lane, _planned, language) = match self.plan(&cap) {
            Ok(p) => p,
            Err(e) => {
                self.lock().last_error = Some(e.message.clone());
                return Err(e);
            }
        };
        self.stop_session().await;
        let gen = self.next_gen.fetch_add(1, Ordering::SeqCst);
        // Text from here on is this session's; anything an older one still says is dropped.
        self.lock().gen = gen;
        match self.open_session(&cap, lane, &language, gen).await {
            Ok(session) => {
                let mut st = self.lock();
                st.backend = session.backend();
                st.language = session.language();
                st.lane = i64::try_from(lane).unwrap_or(0);
                st.session = Some(session);
                st.running = true;
                st.started_at = Some(now());
                st.last_error = None;
                st.partial.clear();
            }
            Err(refused) => {
                let mut st = self.lock();
                st.running = false;
                st.started_at = None;
                st.last_error = Some(refused.message.clone());
                return Err(refused);
            }
        }
        Ok(self.status())
    }

    /// Open a session on the saved settings. Its text reaches the ring only while `gen` is the current generation.
    async fn open_session(self: &Arc<Self>, cap: &TranscriptionCap, lane: usize, language: &str, gen: u64) -> Result<Arc<dyn Session>, Refused> {
        let me: Weak<Self> = Arc::downgrade(self);
        let (d, f) = (std::sync::Weak::clone(&me), me);
        let request = SessionRequest {
            name: NAME.to_owned(),
            lane,
            backend: self.settings()["backend"].as_str().unwrap_or("").to_owned(),
            language: language.to_owned(),
            on_delta: Arc::new(move |t| {
                if let Some(s) = d.upgrade().filter(|s| s.lock().gen == gen) {
                    s.on_delta(t);
                }
            }),
            on_final: Arc::new(move |t| {
                if let Some(s) = f.upgrade().filter(|s| s.lock().gen == gen) {
                    s.on_final(t);
                }
            }),
        };
        cap.0.open(request).await.map_err(Refused::from)
    }

    pub async fn stop(&self) -> Value {
        let _op = self.op.lock().await;
        self.stop_session().await;
        {
            let mut st = self.lock();
            st.running = false;
            st.started_at = None;
        }
        self.status()
    }

    /// Run on the saved settings again. The new session is opened **before** the old one is closed: if the settings cannot run (the plan refuses, or the
    /// session does not open) the old session keeps running on what it had, and the refusal is returned without touching `last_error` or the status.
    pub async fn restart(self: &Arc<Self>) -> Result<Value, Refused> {
        if !self.lock().running {
            return Ok(self.status());
        }
        let Some(cap) = self.cap().filter(|_| self.bound.load(Ordering::SeqCst)) else {
            return Err(Refused::of("no_loop"));
        };
        if cap.0.demo() {
            return Err(Refused::of("rehearsal"));
        }
        let _op = self.op.lock().await;
        if !self.lock().running {
            // Stopped while this waited its turn: restarting what is stopped does not start it.
            return Ok(self.status());
        }
        let (lane, _planned, language) = self.plan(&cap)?;
        let gen = self.next_gen.fetch_add(1, Ordering::SeqCst);
        let session = self.open_session(&cap, lane, &language, gen).await?;
        let old = {
            let mut st = self.lock();
            st.gen = gen;
            st.backend = session.backend();
            st.language = session.language();
            st.lane = i64::try_from(lane).unwrap_or(0);
            st.started_at = Some(now());
            st.last_error = None;
            st.partial.clear();
            st.session.replace(session)
        };
        if let Some(old) = old {
            self.close(old).await;
        }
        Ok(self.status())
    }

    /// Close the session and keep what it was billed.
    async fn stop_session(&self) {
        let session = self.lock().session.take();
        if let Some(session) = session {
            self.close(session).await;
        }
    }

    async fn close(&self, session: Arc<dyn Session>) {
        session.stop().await;
        let health = session.health();
        let mut st = self.lock();
        st.past_audio_s += health["audio_s"].as_f64().unwrap_or(0.0);
        st.past_cost += health["cost_usd"].as_f64().unwrap_or(0.0);
    }

    pub fn running(&self) -> bool {
        self.lock().running
    }

    // -- status ---------------------------------------------------------------------------------------------------
    fn billed(&self) -> Value {
        let (session, past_audio, past_cost) = {
            let st = self.lock();
            (st.session.clone(), st.past_audio_s, st.past_cost)
        };
        let live = session.map_or_else(|| json!({"audio_s": 0.0, "cost_usd": null}), |s| s.health());
        let (audio, cost) = (live["audio_s"].as_f64().unwrap_or(0.0), live["cost_usd"].as_f64());
        json!({
            "audio_s": round(past_audio + audio, 1),
            "cost_usd": if cost.is_none() && past_cost == 0.0 { Value::Null } else { json!(round(past_cost + cost.unwrap_or(0.0), 4)) },
        })
    }

    fn main_billed(&self) -> Value {
        self.cap().map_or_else(|| json!({"running": false, "audio_s": 0.0, "cost_usd": null}), |c| c.0.main_billed())
    }

    pub fn status(&self) -> Value {
        let settings = self.settings();
        let (running, started_at, error, lane, language, backend, session, partial) = {
            let st = self.lock();
            (st.running, st.started_at, st.last_error.clone(), st.lane, st.language.clone(), st.backend.clone(), st.session.clone(), st.partial.clone())
        };
        json!({
            "running": running,
            "started_at": started_at,
            "error": error,
            "lane": if running { json!(lane) } else { settings["lane"].clone() },
            "language": language,
            "backend": if running && !backend.is_null() { backend } else { Value::Null },
            "session": session.as_ref().map_or(Value::Null, |s| s.health()),
            "audio": session.as_ref().map_or_else(|| self.cap().map_or_else(|| json!({}), |c| c.0.idle_audio()), |s| s.audio()),
            "billed": self.billed(),
            "main_billed": self.main_billed(),
            "partial": partial,
        })
    }

    /// What the admin page shows: the settings, the status, the newest lines, and what to pick from.
    pub fn snapshot(&self) -> Value {
        self.snapshot_since(None)
    }

    /// [`Service::snapshot`], and with `since` (`(id, epoch the client last saw)`) its `lines` are what that client missed instead of the newest 50, with a
    /// `catchup` block: `{since, lost, reset}`.
    pub fn snapshot_since(&self, since: Option<(u64, Option<&str>)>) -> Value {
        let env = self.cap().map_or_else(
            || json!({"lanes": [], "max_lane": crate::settings::MAX_LANES, "bus_running": false, "backends": [], "main_backend": "scribe", "source_language": relay_core::languages::SOURCE.name}),
            |c| c.0.environment(),
        );
        let languages: Vec<Value> = relay_core::languages::SOURCES.iter().map(|n| json!({"id": n, "label": relay_core::languages::SOURCE.label})).collect();
        let (lines, catchup) = match since {
            Some((id, epoch)) => {
                let c = self.since(id, epoch);
                (c.lines, json!({"since": id, "lost": c.lost, "reset": c.reset}))
            }
            None => (self.recent(50), Value::Null),
        };
        json!({
            "settings": self.settings(),
            "status": self.status(),
            "lines": lines,
            "catchup": catchup,
            "epoch": self.epoch(),
            "last_seq": self.last_seq(),
            "lanes": env["lanes"],
            "max_lane": env["max_lane"],
            "bus_running": env["bus_running"],
            "backends": env["backends"],
            "main_backend": env["main_backend"],
            "languages": languages,
            "source_language": env["source_language"],
        })
    }

    pub fn health(&self) -> Health {
        let (running, error, session) = {
            let st = self.lock();
            (st.running, st.last_error.clone(), st.session.clone())
        };
        if let (Some(e), false) = (error, running) {
            return Health::owned(HealthState::Error, e);
        }
        if !running {
            return Health::new(HealthState::Idle, "Not running");
        }
        let (state, err) = session.map_or(("idle", None), |s| s.state());
        match state {
            "connected" => Health::new(HealthState::Ok, "Listening to the talkback mic"),
            "error" => Health::owned(HealthState::Error, err.unwrap_or_else(|| "The transcription session failed.".to_owned())),
            _ => Health::new(HealthState::Warn, "Connecting to the transcription service"),
        }
    }

    /// The connection test (`Module.test`): ready, or why not.
    pub fn test(&self) -> Value {
        let Some(cap) = self.cap() else { return json!({"ok": false, "detail": start_message("no_loop").unwrap_or_default()}) };
        match self.plan(&cap) {
            Err(e) => json!({"ok": false, "detail": e.message}),
            Ok((lane, planned, _)) => {
                let warning = planned["warning"].as_str().filter(|w| !w.is_empty()).map_or_default(|w| format!(" {w}"));
                json!({"ok": true, "detail": format!("Ready: lane {lane} through {}.{warning}", planned["label"].as_str().unwrap_or(""))})
            }
        }
    }
}

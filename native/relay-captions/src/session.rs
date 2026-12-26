//! One live transcription session: connect, say hello, pump the room's audio up, read events down, and reconnect with backoff
//! (`app/realtime.py` `RealtimeSession`).
//!
//! The socket is behind [`Connect`] and talks in channels, so a test is a scripted server and the real thing ([`crate::net`]) is a
//! TLS WebSocket through the operator's network port. What the events mean, and when a line is committed, is [`Transcript`].
//!
//! A fault the API names as unfixable by retrying (a rejected key, no quota, a retired model) stops the session in `error` with the
//! API's own words, instead of hammering it with a credential it has refused.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use base64::Engine as _;
use bytes::Bytes;
use relay_core::backoff::HEALTHY;
use relay_core::caps::{OnMerge, OnTurn};
use relay_core::future::BoxFuture;
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch, Notify};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::clock;
use crate::offline::{BEHIND, SCHEME};
use crate::transcribe::{Audio, SessionSpec, MAX_AUDIO_FRAME_BYTES};
use crate::transcript::{is_fatal, Emit, Transcript};

pub const MAX_BACKOFF: f64 = 15.0;
/// 24 kHz, 16-bit, mono: what every session is fed (the capture resamples to it).
pub const PCM_BYTES_PER_S: f64 = 24000.0 * 2.0;
/// How often the segmenter looks at the open line.
const SEGMENT_TICK: Duration = Duration::from_millis(200);
/// ElevenLabs: after this long with no audio from the capture, send [`TAIL_S`] of silence so the speaker's turn is committed.
const TAIL_AFTER: Duration = Duration::from_millis(250);
const TAIL_S: f64 = 1.0;
/// ElevenLabs closes a socket after 15 seconds without audio, and a new one forgets the speakers: send [`KEEPALIVE_S`] of silence well
/// before that.
pub const KEEPALIVE_AFTER: Duration = Duration::from_secs(8);
const KEEPALIVE_S: f64 = 0.1;
/// How long Stop waits for a session's loop to end.
const STOP_WAIT: Duration = Duration::from_secs(2);
/// How long a session of the offline engine is given, on Stop, to read what was being said.
pub const LAST_WORDS_WAIT: Duration = Duration::from_secs(5);

/// Where to connect.
#[derive(Clone, Debug)]
pub struct WsRequest {
    pub url: String,
    pub subprotocols: Vec<String>,
    pub headers: Vec<(String, String)>,
}

/// A frame going up.
#[derive(Debug, PartialEq)]
pub enum Outgoing {
    Text(String),
    Binary(Bytes),
}

/// Something coming down. `Closed(Some(why))` is a socket that failed; `Closed(None)` is one that ended cleanly.
#[derive(Debug, PartialEq)]
pub enum Incoming {
    Text(String),
    Closed(Option<String>),
    /// The offline engine has fallen behind the speech (`true`), or keeps up again.
    Behind(bool),
}

/// An open socket as two channels. Dropping `out` closes it.
pub struct Conn {
    pub out: mpsc::Sender<Outgoing>,
    pub inc: mpsc::Receiver<Incoming>,
}

/// Opens a WebSocket. The error is a fixed sentence, or `HTTP <status>` when the server refused the handshake.
pub trait Connect: Send + Sync + 'static {
    fn open<'a>(&'a self, req: &'a WsRequest) -> BoxFuture<'a, Result<Conn, String>>;

    /// Whether `model` can transcribe on this computer with no internet ([`crate::offline`]).
    fn offline_ready(&self, _model: &str) -> bool {
        false
    }
}

struct Queue {
    frames: Mutex<VecDeque<Bytes>>,
    wake: Notify,
    closed: AtomicBool,
    capacity: usize,
    dropped: AtomicU64,
}

/// The sending end of an [`AudioFeed`]. A full queue loses its oldest frame to make room, and counts it: a stalled session must not
/// back-pressure the capture, and the newest audio is the audio worth sending.
pub struct AudioSender(Arc<Queue>);

impl AudioSender {
    pub fn push(&self, pcm: impl Into<Bytes>) {
        let pcm = pcm.into();
        {
            let mut frames = lock(&self.0.frames);
            if frames.len() >= self.0.capacity {
                frames.pop_front();
                self.0.dropped.fetch_add(1, Ordering::Relaxed);
            }
            frames.push_back(pcm);
        }
        self.0.wake.notify_one();
    }

    /// The reading end has gone.
    pub fn is_closed(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }
}

impl Drop for AudioSender {
    fn drop(&mut self) {
        self.0.closed.store(true, Ordering::Release);
        self.0.wake.notify_one();
    }
}

/// The room's audio: 24 kHz PCM frames from the capture.
pub struct AudioFeed(Arc<Queue>);

impl AudioFeed {
    /// A queue of `capacity` frames.
    pub fn channel(capacity: usize) -> (AudioSender, AudioFeed) {
        let q = Arc::new(Queue { frames: Mutex::new(VecDeque::new()), wake: Notify::new(), closed: AtomicBool::new(false), capacity: capacity.max(1), dropped: AtomicU64::new(0) });
        (AudioSender(Arc::clone(&q)), AudioFeed(q))
    }

    /// The next frame if one is waiting now.
    fn try_recv(&mut self) -> Option<Bytes> {
        lock(&self.0.frames).pop_front()
    }

    /// The next frame, or `None` once the sender is gone and the queue is empty.
    pub async fn recv(&mut self) -> Option<Bytes> {
        loop {
            if let Some(f) = lock(&self.0.frames).pop_front() {
                return Some(f);
            }
            if self.0.closed.load(Ordering::Acquire) {
                return lock(&self.0.frames).pop_front();
            }
            self.0.wake.notified().await;
        }
    }

    /// Frames lost to a stalled uplink.
    pub fn dropped(&self) -> u64 {
        self.0.dropped.load(Ordering::Relaxed)
    }

    fn counter(&self) -> Arc<Queue> {
        Arc::clone(&self.0)
    }
}

pub type OnText = Arc<dyn Fn(&str) + Send + Sync>;
pub type OnStatus = Arc<dyn Fn() + Send + Sync>;

struct State {
    state: &'static str,
    error: Option<String>,
    fatal: bool,
    last_delta_ts: Option<f64>,
    connected_at: Option<f64>,
    /// When the open connection was made; `None` while there is none.
    up_since: Option<Instant>,
    reconnects: u64,
    audio_s: f64,
    /// How long the connections that have ended were open.
    open_s: f64,
    /// The offline engine reads slower than people speak.
    behind: bool,
}

impl State {
    fn warning(&self) -> Option<&'static str> {
        (self.behind && self.up_since.is_some()).then_some(BEHIND)
    }

    /// The connection has ended. How long it was open.
    fn ended(&mut self) -> Duration {
        let up = self.up_since.take().map_or(Duration::ZERO, |t| t.elapsed());
        self.open_s += up.as_secs_f64();
        up
    }

    /// The seconds the provider charges for.
    fn billed_s(&self, spec: &SessionSpec) -> f64 {
        if spec.bills_connection {
            self.open_s + self.up_since.map_or(0.0, |t| t.elapsed().as_secs_f64())
        } else {
            self.audio_s
        }
    }
}

struct Shared {
    name: String,
    spec: SessionSpec,
    connector: Arc<dyn Connect>,
    on_delta: OnText,
    on_final: OnText,
    on_status: OnStatus,
    on_turn: Option<OnTurn>,
    on_merge: Option<OnMerge>,
    state: Mutex<State>,
    dropped: Mutex<Option<Arc<Queue>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub struct Session {
    shared: Arc<Shared>,
    stop: watch::Sender<bool>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Session {
    pub fn new(name: &str, spec: SessionSpec, connector: Arc<dyn Connect>, on_delta: OnText, on_final: OnText, on_status: OnStatus) -> Self {
        let (stop, _) = watch::channel(false);
        Self {
            shared: Arc::new(Shared {
                name: name.to_owned(),
                spec,
                connector,
                on_delta,
                on_final,
                on_status,
                on_turn: None,
                on_merge: None,
                state: Mutex::new(State { state: "idle", error: None, fatal: false, last_delta_ts: None, connected_at: None, up_since: None, reconnects: 0, audio_s: 0.0, open_s: 0.0, behind: false }),
                dropped: Mutex::new(None),
            }),
            stop,
            task: Mutex::new(None),
        }
    }

    /// Where speaker turns and merges go, for a backend that tells voices apart. Set before [`Session::start`].
    #[must_use]
    pub fn speakers(mut self, on_turn: Option<OnTurn>, on_merge: Option<OnMerge>) -> Self {
        if let Some(shared) = Arc::get_mut(&mut self.shared) {
            shared.on_turn = on_turn;
            shared.on_merge = on_merge;
        }
        self
    }

    pub fn name(&self) -> &str {
        &self.shared.name
    }

    pub fn state(&self) -> &'static str {
        lock(&self.shared.state).state
    }

    pub fn fatal(&self) -> bool {
        lock(&self.shared.state).fatal
    }

    /// The connection has stayed up long enough to count as working ([`HEALTHY`]).
    pub fn steady(&self) -> bool {
        lock(&self.shared.state).up_since.is_some_and(|t| t.elapsed() >= HEALTHY)
    }

    pub fn error(&self) -> Option<String> {
        lock(&self.shared.state).error.clone()
    }

    /// What is wrong while the session still works, for the operator.
    pub fn warning(&self) -> Option<&'static str> {
        lock(&self.shared.state).warning()
    }

    pub fn start(&self, audio: AudioFeed) {
        lock(&self.shared.state).fatal = false;
        *lock(&self.shared.dropped) = Some(audio.counter());
        let _ = self.stop.send(false);
        let shared = Arc::clone(&self.shared);
        let stop = self.stop.subscribe();
        let handle = tokio::spawn(run(shared, audio, stop));
        if let Some(old) = lock(&self.task).replace(handle) {
            old.abort();
        }
    }

    pub async fn stop(&self) {
        let _ = self.stop.send(true);
        let task = lock(&self.task).take();
        if let Some(mut task) = task {
            // The loop closes its socket and commits the open line on the way out; a stuck one is cut short.
            let wait = if self.shared.spec.url.starts_with(SCHEME) { LAST_WORDS_WAIT + STOP_WAIT } else { STOP_WAIT };
            if tokio::time::timeout(wait, &mut task).await.is_err() {
                tracing::warn!("[{}] did not stop in time", self.shared.name);
                task.abort();
                lock(&self.shared.state).ended();
            }
        }
        self.shared.set_state("idle", None);
    }

    pub fn health(&self) -> Value {
        let s = lock(&self.shared.state);
        let spec = &self.shared.spec;
        json!({
            "name": self.shared.name,
            "kind": "transcribe",
            "state": s.state,
            "error": s.error,
            "warning": s.warning(),
            "model": spec.model,
            "last_delta_ts": s.last_delta_ts,
            "connected_at": s.connected_at,
            "reconnects": s.reconnects,
            "fatal": s.fatal,
            "backend": spec.backend,
            "audio_s": (s.audio_s * 10.0).round() / 10.0,
            "price_per_hour": spec.price_per_hour,
            "cost_usd": spec.price_per_hour.map(|p| (s.billed_s(spec) / 3600.0 * p * 10_000.0).round() / 10_000.0),
            // Frames this session lost to a stalled uplink (see the capture).
            "dropped_audio": lock(&self.shared.dropped).as_ref().map_or(0, |q| q.dropped.load(Ordering::Relaxed)),
        })
    }
}

impl Shared {
    fn set_state(&self, state: &'static str, error: Option<String>) {
        {
            let mut s = lock(&self.state);
            s.state = state;
            s.error = error;
        }
        (self.on_status)();
    }

    fn emit(&self, emits: Vec<Emit>) {
        for e in emits {
            match e {
                Emit::Delta(t) => (self.on_delta)(&t),
                Emit::Final(t) => (self.on_final)(&t),
                Emit::Turn(turn) => {
                    if let Some(on_turn) = &self.on_turn {
                        on_turn(turn);
                    }
                }
                Emit::Merged { from, into } => {
                    if let Some(on_merge) = &self.on_merge {
                        on_merge(&from, &into);
                    }
                }
            }
        }
    }
}

/// How one connection ended.
enum End {
    /// The socket closed, cleanly or not, and the loop may reconnect.
    Closed(Option<String>),
    /// Stop was pressed.
    Stopped,
    /// The API reported an error retrying will not fix.
    Fatal,
}

async fn run(shared: Arc<Shared>, mut audio: AudioFeed, mut stop: watch::Receiver<bool>) {
    let epoch = Instant::now();
    let mut transcript = Transcript::new(shared.spec.dialect, shared.spec.idle_s, shared.spec.max_idle_s);
    let mut backoff = 1.0_f64;
    let request = WsRequest { url: shared.spec.url.clone(), subprotocols: shared.spec.subprotocols.clone(), headers: shared.spec.headers.clone() };
    loop {
        if *stop.borrow() {
            break;
        }
        let first = lock(&shared.state).reconnects == 0;
        shared.set_state(if first { "connecting" } else { "reconnecting" }, None);
        let opened = tokio::select! {
            r = shared.connector.open(&request) => Some(r),
            _ = stop.changed() => None,
        };
        let end = match opened {
            None => End::Stopped,
            Some(Err(msg)) => {
                tracing::warn!("[{}] {msg}", shared.name);
                fail(&shared, &msg);
                End::Closed(Some(msg))
            }
            Some(Ok(conn)) => {
                let ended = connection(&shared, conn, &mut transcript, &mut audio, &mut stop, epoch).await;
                let up = lock(&shared.state).ended();
                if up >= HEALTHY {
                    // A connection that stayed up starts the backoff again at a second.
                    backoff = 1.0;
                }
                if let End::Closed(Some(msg)) = &ended {
                    tracing::warn!("[{}] {msg}", shared.name);
                    // The API already said why in an error event; the close that follows is less useful. Keep the first.
                    fail(&shared, msg);
                }
                ended
            }
        };
        // Whatever the socket had in flight when it died is a line.
        shared.emit(transcript.flush());
        if matches!(end, End::Stopped | End::Fatal) || *stop.borrow() || lock(&shared.state).fatal {
            break;
        }
        let error = {
            let mut s = lock(&shared.state);
            s.reconnects += 1;
            s.error.clone()
        };
        shared.set_state("reconnecting", error);
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs_f64(backoff)) => {}
            _ = stop.changed() => break,
        }
        backoff = (backoff * 2.0).min(MAX_BACKOFF);
    }
    let (fatal, error) = {
        let s = lock(&shared.state);
        (s.fatal, s.error.clone())
    };
    if fatal {
        shared.set_state("error", error);
    } else {
        shared.set_state("idle", None);
    }
}

/// A failure of the connection itself: the first error text wins when the API already named a fatal one.
fn fail(shared: &Shared, msg: &str) {
    let keep = {
        let s = lock(&shared.state);
        s.fatal && s.error.is_some()
    };
    if keep {
        let error = lock(&shared.state).error.clone();
        shared.set_state("error", error);
        return;
    }
    shared.set_state("error", Some(msg.to_owned()));
    if is_fatal(msg) {
        lock(&shared.state).fatal = true;
    }
}

async fn connection(
    shared: &Shared,
    mut conn: Conn,
    transcript: &mut Transcript,
    audio: &mut AudioFeed,
    stop: &mut watch::Receiver<bool>,
    epoch: Instant,
) -> End {
    transcript.connected();
    if !shared.spec.start.is_null() && conn.out.send(Outgoing::Text(shared.spec.start.to_string())).await.is_err() {
        return End::Closed(Some("The connection closed before it was ready.".to_owned()));
    }
    {
        let mut s = lock(&shared.state);
        s.connected_at = Some(clock::wall());
        s.up_since = Some(Instant::now());
        // A new engine has not been timed yet.
        s.behind = false;
    }
    shared.set_state("connected", None);
    let mut tick = tokio::time::interval(SEGMENT_TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // OpenAI: when the current turn began, and when the last frame went, for the commit on a pause.
    let mut turn_started: Option<Instant> = None;
    let mut last_audio = Instant::now();
    // ElevenLabs: whether silence has followed the last audio, and when anything last went.
    let mut tailed = true;
    let mut last_sent = Instant::now();
    loop {
        let commit_at = match (&shared.spec.audio, turn_started) {
            (Audio::OpenAiAppend { commit_gap_s, .. }, Some(_)) => Some(last_audio + Duration::from_secs_f64(*commit_gap_s)),
            _ => None,
        };
        tokio::select! {
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    // The offline engine reads whole phrases, so the one being spoken is not text yet. A service sends it as it
                    // hears it, and is not waited for.
                    if shared.spec.url.starts_with(SCHEME) {
                        last_words(shared, conn, transcript, audio, epoch).await;
                    }
                    return End::Stopped;
                }
            }
            msg = conn.inc.recv() => match msg {
                None | Some(Incoming::Closed(None)) => return End::Closed(None),
                Some(Incoming::Closed(Some(why))) => return End::Closed(Some(why)),
                Some(Incoming::Behind(behind)) => {
                    if behind {
                        tracing::warn!("[{}] {BEHIND}", shared.name);
                    } else {
                        tracing::info!("[{}] offline speech keeps up again", shared.name);
                    }
                    lock(&shared.state).behind = behind;
                    (shared.on_status)();
                }
                Some(Incoming::Text(raw)) => {
                    let Ok(evt) = serde_json::from_str::<Value>(&raw) else {
                        return End::Closed(Some("The server sent something that was not JSON.".to_owned()));
                    };
                    let now = epoch.elapsed().as_secs_f64();
                    let (emits, fault) = transcript.handle(&evt, now, clock::wall());
                    if let Some(ts) = transcript.last_delta_ts {
                        lock(&shared.state).last_delta_ts = Some(ts);
                    }
                    shared.emit(emits);
                    if fault.is_none() {
                        // A good frame after a recoverable error: the session works again. The words stay.
                        let recovered = {
                            let s = lock(&shared.state);
                            (s.state == "error" && !s.fatal).then(|| s.error.clone())
                        };
                        if let Some(error) = recovered {
                            shared.set_state("connected", error);
                        }
                    }
                    if let Some(fault) = fault {
                        tracing::error!("[{}] API error: {}", shared.name, fault.message);
                        shared.set_state("error", Some(fault.message));
                        if fault.fatal {
                            lock(&shared.state).fatal = true;
                            return End::Fatal;
                        }
                    }
                }
            },
            frame = audio.recv() => {
                let Some(pcm) = frame else { return End::Closed(None) };
                lock(&shared.state).audio_s += pcm.len() as f64 / PCM_BYTES_PER_S;
                let sent = match &shared.spec.audio {
                    Audio::Binary => send_binary(&conn.out, &pcm).await,
                    Audio::ElevenLabs => {
                        let seconds = pcm.len() as f64 / PCM_BYTES_PER_S;
                        transcript.sent(seconds, clock::wall() - seconds);
                        (last_audio, last_sent, tailed) = (Instant::now(), Instant::now(), false);
                        send_chunk(&conn.out, &pcm).await
                    }
                    Audio::OpenAiAppend { max_turn_s, .. } => {
                        let payload = base64::engine::general_purpose::STANDARD.encode(&pcm);
                        let ok = conn.out.send(Outgoing::Text(json!({"type": "input_audio_buffer.append", "audio": payload}).to_string())).await.is_ok();
                        last_audio = Instant::now();
                        let began = *turn_started.get_or_insert(last_audio);
                        if ok && last_audio.duration_since(began).as_secs_f64() >= *max_turn_s {
                            turn_started = None;
                            commit(&conn.out).await
                        } else {
                            ok
                        }
                    }
                };
                if !sent {
                    return End::Closed(Some("The connection closed while audio was being sent.".to_owned()));
                }
            }
            () = async { tokio::time::sleep_until(commit_at.unwrap_or_else(Instant::now)).await }, if commit_at.is_some() => {
                turn_started = None;
                if !commit(&conn.out).await {
                    return End::Closed(Some("The connection closed while audio was being sent.".to_owned()));
                }
            }
            _ = tick.tick() => {
                if shared.spec.audio == Audio::ElevenLabs {
                    let seconds = if !tailed && last_audio.elapsed() >= TAIL_AFTER {
                        Some(TAIL_S)
                    } else {
                        (last_sent.elapsed() >= KEEPALIVE_AFTER).then_some(KEEPALIVE_S)
                    };
                    if let Some(seconds) = seconds {
                        (tailed, last_sent) = (true, Instant::now());
                        lock(&shared.state).audio_s += seconds;
                        transcript.sent(seconds, clock::wall());
                        if !send_chunk(&conn.out, &vec![0; (seconds * PCM_BYTES_PER_S) as usize]).await {
                            return End::Closed(Some("The connection closed while audio was being sent.".to_owned()));
                        }
                    }
                }
                shared.emit(transcript.commit_idle(epoch.elapsed().as_secs_f64()));
            }
        }
    }
}

/// Send what audio is still waiting, close the sending end, and read what comes back until the engine is done or
/// [`LAST_WORDS_WAIT`] has passed.
async fn last_words(shared: &Shared, conn: Conn, transcript: &mut Transcript, audio: &mut AudioFeed, epoch: Instant) {
    let Conn { out, mut inc } = conn;
    let heard = async {
        let send = async {
            while let Some(pcm) = audio.try_recv() {
                lock(&shared.state).audio_s += pcm.len() as f64 / PCM_BYTES_PER_S;
                if !send_binary(&out, &pcm).await {
                    break;
                }
            }
            drop(out);
        };
        let read = async {
            while let Some(msg) = inc.recv().await {
                let raw = match msg {
                    Incoming::Text(raw) => raw,
                    Incoming::Behind(_) => continue,
                    Incoming::Closed(_) => break,
                };
                if let Ok(evt) = serde_json::from_str::<Value>(&raw) {
                    let (emits, _) = transcript.handle(&evt, epoch.elapsed().as_secs_f64(), clock::wall());
                    shared.emit(emits);
                }
            }
        };
        tokio::join!(send, read);
    };
    if tokio::time::timeout(LAST_WORDS_WAIT, heard).await.is_err() {
        tracing::warn!("[{}] the last words were not read in time", shared.name);
    }
}

async fn send_binary(out: &mpsc::Sender<Outgoing>, pcm: &Bytes) -> bool {
    for chunk in pcm.chunks(MAX_AUDIO_FRAME_BYTES) {
        if out.send(Outgoing::Binary(pcm.slice_ref(chunk))).await.is_err() {
            return false;
        }
    }
    true
}

/// ElevenLabs' audio message, split so none holds more than a second.
async fn send_chunk(out: &mpsc::Sender<Outgoing>, pcm: &[u8]) -> bool {
    for chunk in pcm.chunks(PCM_BYTES_PER_S as usize) {
        let payload = base64::engine::general_purpose::STANDARD.encode(chunk);
        let message = json!({"message_type": "input_audio_chunk", "audio_base_64": payload, "commit": false, "sample_rate": 24000});
        if out.send(Outgoing::Text(message.to_string())).await.is_err() {
            return false;
        }
    }
    true
}

async fn commit(out: &mpsc::Sender<Outgoing>) -> bool {
    out.send(Outgoing::Text(json!({"type": "input_audio_buffer.commit"}).to_string())).await.is_ok()
}

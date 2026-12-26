//! One OBS computer (`service.py`'s `Machine`): its held connection, what it last said, its health and its caption queue.
//!
//! Each machine keeps a single obs-websocket connection for everything Relay does with it: following the scene and the outputs, switching scenes (directly
//! or through studio mode), starting and stopping the stream, recording and replay buffer, audio meters and mute, the admin preview and the caption
//! sender. It reconnects with a growing wait, polls the stream, record and stats every `poll`, publishes its own entry in the shared stream status and,
//! when scenes are mapped to camera numbers, in the shared tally.
//!
//! Health, per machine (fixed, not settings):
//! * error: OBS cannot be reached; the stream or the recording stopped without anyone stopping it (it went from live to stopped without passing
//!   through "stopping", also while the connection was away), shown for `unexpected_s` unless it starts again; or OBS did not start or stop an output
//!   with Relay's Start or Stop, until the output does or Stop is pressed;
//! * warn: the stream is reconnecting, over 1% of frames were dropped (network), skipped while encoding or lagged while rendering over the last minute,
//!   a watched audio input marked "warn if muted" is muted while streaming, captions are refused, a tally scene is not in OBS, or the recording disk
//!   is nearly full;
//! * ok: streaming or recording with none of the above;
//! * idle: connected and neither streaming nor recording.
//!
//! A machine can raise one of the operator's alert buttons when it turns error, and another when it turns warn: once per problem, never repeated while it
//! lasts. "Cannot be reached" raises only after the machine was connected in this run, so a record PC that is switched off all week does not alert at every
//! start. The stream key is never read into Relay: of OBS's stream settings only the service's name and YouTube's broadcast id are kept.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use futures_util::StreamExt;
use relay_core::caps::{AlertButtonsCap, EncoderSeen, StreamEntry, StreamsCap, TallyCap, ALERT_BUTTONS, STREAMS, TALLY};
use relay_core::text::same_name;
use relay_core::Host;
use serde_json::{json, Value};
use tokio::sync::{Mutex as AsyncMutex, Notify, Semaphore};
use tokio::task::JoinSet;

use crate::proto::{Connection, ObsError, OnEvent, EVENTS, METERS};
use crate::settings::{caption_lines, clean_settings, text, CAPTION_LINE, SOURCE_LANGUAGE};
use crate::KEY;

pub const MAX_INPUTS: usize = 64;
/// The most inputs of every kind that are asked whether they have audio.
const MAX_ASKED: usize = 512;
/// Free space under this, in MB, on a computer that records: warn.
pub const LOW_DISK_MB: f64 = 5000.0;
/// This many captions refused in a row: warn.
const CAPTIONS_REFUSED: u32 = 3;
/// Polls OBS may refuse in a row (it is "not ready" while it changes scene collection) before the connection is opened again.
const POLLS_REFUSED: u32 = 30;
/// The most sources of one scene that are listed.
const MAX_ITEMS: usize = 100;
pub const CAPTION_QUEUE: usize = 20;
/// Lines that may be waiting out the caption delay at once.
const DELAYED_LINES: usize = 200;
/// How many inputs are asked for their mute at once.
const INPUTS_AT_ONCE: usize = 8;
pub const PREVIEW_WIDTH: u32 = 480;
pub const HISTORY_S: f64 = 15.0 * 60.0;
pub const METER_HOLD_S: f64 = 1.0;
pub const FLOOR_DB: f64 = -60.0;
/// More than 1% dropped or skipped frames: warn.
pub const DROP_WARN: f64 = 0.01;

/// One audio input, for the signal path.
pub struct PathInput {
    pub name: String,
    pub muted: bool,
    pub capture: bool,
}

/// One source of the scene on air; `nests` when it is a scene or a group, whose own sources are not read.
pub struct SceneItem {
    pub source: String,
    pub visible: bool,
    pub nests: bool,
}

/// What the signal path reads of a computer (`trace.obs`). `items` is `None` when OBS did not say.
pub struct PathState {
    pub connected: bool,
    pub program: String,
    pub inputs: Vec<PathInput>,
    pub items: Option<Vec<SceneItem>>,
    /// The audio devices heard in every scene.
    pub everywhere: Vec<String>,
    pub streaming: bool,
    pub recording: bool,
}

/// An OBS input kind that captures from a device (`coreaudio_input_capture`, `wasapi_input_capture`, `dshow_input`, …).
fn is_capture(kind: &str) -> bool {
    kind.contains("input_capture") || ["dshow_input", "av_capture", "v4l2_input", "decklink-input"].iter().any(|k| kind.starts_with(k))
}

/// The waits, shortened by a test so it takes milliseconds, not minutes.
#[derive(Clone, Debug)]
pub struct Timing {
    pub poll: Duration,
    pub retry: Vec<Duration>,
    pub caption_gap: Duration,
    pub pause_check: Duration,
    /// Frames are judged over this long.
    pub window: Duration,
    /// How long an unexpected stop stays an error.
    pub unexpected: Duration,
    /// A screenshot is taken at most this often, however many pages ask.
    pub preview_min: Duration,
    /// How long after Start a reconnect may still begin what OBS did not: later than this, going live would surprise.
    pub start_retry: Duration,
    /// How often OBS is asked again which service and event it streams to: it sends no event when that is changed.
    pub service_every: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(2),
            retry: [2, 4, 8, 15, 30].map(Duration::from_secs).to_vec(),
            caption_gap: Duration::from_millis(400),
            pause_check: Duration::from_millis(400),
            window: Duration::from_secs(60),
            unexpected: Duration::from_secs(600),
            preview_min: Duration::from_millis(500),
            start_retry: Duration::from_mins(15),
            service_every: Duration::from_secs(30),
        }
    }
}

/// What a computer's saved settings say, in a form the code reads without digging in JSON.
#[derive(Clone, Debug)]
pub struct Cfg {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub captions: bool,
    pub caption_lang: String,
    pub caption_delay: f64,
    pub start_record: bool,
    pub start_stream: bool,
    pub preview: bool,
    pub alert_error: String,
    pub alert_warn: String,
    pub tally: Vec<(i64, String)>,
    pub audio: Vec<(String, bool)>,
}

impl Cfg {
    pub fn from(v: &Value) -> Self {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_owned();
        Self {
            id: s("id"),
            name: s("name"),
            host: s("host"),
            port: v["port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(crate::settings::DEFAULT_PORT),
            captions: v["captions"] == Value::Bool(true),
            caption_lang: s("caption_lang"),
            caption_delay: v["caption_delay"].as_f64().unwrap_or(0.0),
            start_record: v["start_record"] == Value::Bool(true),
            start_stream: v["start_stream"] == Value::Bool(true),
            preview: v["preview"] == Value::Bool(true),
            alert_error: s("alert_error"),
            alert_warn: s("alert_warn"),
            tally: v["tally"].as_array().into_iter().flatten().filter_map(|t| Some((t["n"].as_i64()?, t["scene"].as_str()?.to_owned()))).collect(),
            audio: v["audio"].as_array().into_iter().flatten().filter_map(|a| Some((a["name"].as_str()?.to_owned(), a["warn_muted"] == Value::Bool(true)))).collect(),
        }
    }
}

fn epoch() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn int(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)).unwrap_or(0)
}

fn float(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn flag(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Null => false,
        _ => true,
    }
}

fn db(mul: f64) -> f64 {
    if mul > 0.0 { (20.0 * mul.log10()).max(FLOOR_DB) } else { FLOOR_DB }
}

fn round1(f: f64) -> f64 {
    (f * 10.0).round() / 10.0
}

/// The kinds of request each output takes.
pub fn output_request(which: &str, action: &str) -> Option<&'static str> {
    Some(match (which, action) {
        ("stream", "start") => "StartStream",
        ("stream", "stop") => "StopStream",
        ("record", "start") => "StartRecord",
        ("record", "stop") => "StopRecord",
        ("record", "pause") => "PauseRecord",
        ("record", "resume") => "ResumeRecord",
        ("replay", "start") => "StartReplayBuffer",
        ("replay", "stop") => "StopReplayBuffer",
        ("replay", "save") => "SaveReplayBuffer",
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Connecting,
    Connected,
    Unreachable,
}

impl Link {
    fn word(self) -> &'static str {
        match self {
            Link::Connecting => "connecting",
            Link::Connected => "connected",
            Link::Unreachable => "unreachable",
        }
    }
}

struct State {
    link: Link,
    ever_connected: bool,
    error: String,
    version: String,
    scenes: Vec<String>,
    program: String,
    studio: bool,
    preview_scene: String,
    stream: Value,
    record: Value,
    stats: Value,
    replay_available: bool,
    replay_active: bool,
    replay_last: String,
    service: String,
    youtube: String,
    /// When `service` and `youtube` were last read.
    service_at: Option<Instant>,
    inputs: Vec<String>,
    /// The inputs that capture from a device, which a cable can reach.
    captures: BTreeSet<String>,
    muted: HashMap<String, bool>,
    /// name -> (dB now, peak dB held, when the peak was held)
    levels: HashMap<String, (f64, f64, Option<Instant>)>,
    stream_state: String,
    unexpected_at: f64,
    record_state: String,
    record_unexpected_at: f64,
    /// (seconds since the machine began, skipped, total, render skipped, render total, encode skipped, encode total)
    samples: VecDeque<[f64; 7]>,
    history: VecDeque<(f64, i64, f64, f64)>,
    last_bytes: Option<(f64, i64, i64, i64)>,
    alerted: &'static str,
    captions_sent: u64,
    caption_error: String,
    captions_refused: u32,
    started_by_start: BTreeSet<&'static str>,
    /// What Start asked for and OBS has not begun, and when Start was pressed.
    start_failed: BTreeSet<&'static str>,
    start_pressed: Option<Instant>,
    /// What Stop asked to end and OBS has not ended.
    stop_failed: BTreeSet<&'static str>,
    /// OBS is changing scene collection: its scenes are not all there.
    switching: bool,
    shot: Option<(Instant, Vec<u8>)>,
}

impl State {
    fn new() -> Self {
        Self {
            link: Link::Connecting,
            ever_connected: false,
            error: String::new(),
            version: String::new(),
            scenes: Vec::new(),
            program: String::new(),
            studio: false,
            preview_scene: String::new(),
            stream: json!({}),
            record: json!({}),
            stats: json!({}),
            replay_available: false,
            replay_active: false,
            replay_last: String::new(),
            service: String::new(),
            youtube: String::new(),
            service_at: None,
            inputs: Vec::new(),
            captures: BTreeSet::new(),
            muted: HashMap::new(),
            levels: HashMap::new(),
            stream_state: String::new(),
            unexpected_at: 0.0,
            record_state: String::new(),
            record_unexpected_at: 0.0,
            samples: VecDeque::new(),
            history: VecDeque::new(),
            last_bytes: None,
            alerted: "",
            captions_sent: 0,
            caption_error: String::new(),
            captions_refused: 0,
            started_by_start: BTreeSet::new(),
            start_failed: BTreeSet::new(),
            start_pressed: None,
            stop_failed: BTreeSet::new(),
            switching: false,
            shot: None,
        }
    }
}

pub struct Machine {
    id: String,
    /// Replaced in place when settings that do not touch the connection are saved.
    cfg: RwLock<Arc<Cfg>>,
    password: String,
    /// The scene screen: whether it is on, and its key.
    screen: Mutex<(bool, String)>,
    host: Host,
    timing: Timing,
    me: Weak<Machine>,
    base: Instant,
    state: Mutex<State>,
    conn: Mutex<Option<Arc<Connection>>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    captions: Mutex<VecDeque<String>>,
    caption_ready: Notify,
    /// One place for each line being held for the caption delay.
    delayed: Arc<Semaphore>,
    shot_lock: AsyncMutex<()>,
}

impl Machine {
    pub fn new(host: Host, cfg: &Value, password: String, timing: Timing) -> Arc<Self> {
        let screen = (cfg["screen_on"] == Value::Bool(true), cfg["key"].as_str().unwrap_or("").to_owned());
        let cfg = Cfg::from(cfg);
        Arc::new_cyclic(|me| Self {
            id: cfg.id.clone(),
            cfg: RwLock::new(Arc::new(cfg)),
            password,
            screen: Mutex::new(screen),
            host,
            timing,
            me: std::sync::Weak::clone(me),
            base: Instant::now(),
            state: Mutex::new(State::new()),
            conn: Mutex::new(None),
            task: Mutex::new(None),
            captions: Mutex::new(VecDeque::new()),
            caption_ready: Notify::new(),
            delayed: Arc::new(Semaphore::new(DELAYED_LINES)),
            shot_lock: AsyncMutex::new(()),
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn cfg(&self) -> Arc<Cfg> {
        Arc::clone(&self.cfg.read().unwrap_or_else(PoisonError::into_inner))
    }

    fn set_cfg(&self, cfg: Cfg) {
        *self.cfg.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(cfg);
    }

    /// Whether `cfg` and `password` can be taken on without connecting again: the same computer, and the same need for audio meters.
    pub fn same_connection(&self, cfg: &Value, password: &str) -> bool {
        let (old, new) = (self.cfg(), Cfg::from(cfg));
        !new.host.is_empty() && (old.host.as_str(), old.port, old.audio.is_empty()) == (new.host.as_str(), new.port, new.audio.is_empty()) && self.password == password
    }

    /// Take on saved settings, keeping the connection and everything heard over it.
    pub fn apply(self: &Arc<Self>, cfg: &Value) {
        let new = Cfg::from(cfg);
        let audio_changed = self.cfg().audio != new.audio;
        self.set_screen(cfg["screen_on"] == Value::Bool(true), cfg["key"].as_str().unwrap_or(""));
        self.set_cfg(new);
        if audio_changed {
            self.later(Later::Inputs);
        }
        self.publish();
    }

    /// Carry over from the machine this one replaces what Start began and what went wrong. What OBS was doing is carried too when it is the same
    /// computer, so a stop while the connection is away is still noticed.
    pub fn inherit(&self, old: &Machine) {
        let same = {
            let (a, b) = (self.cfg(), old.cfg());
            (a.host.as_str(), a.port) == (b.host.as_str(), b.port)
        };
        let before = lock(&old.state);
        let mut st = lock(&self.state);
        st.started_by_start.clone_from(&before.started_by_start);
        st.start_failed.clone_from(&before.start_failed);
        st.stop_failed.clone_from(&before.stop_failed);
        st.start_pressed = before.start_pressed;
        st.captions_sent = before.captions_sent;
        if same {
            st.stream.clone_from(&before.stream);
            st.record.clone_from(&before.record);
            st.stream_state.clone_from(&before.stream_state);
            st.record_state.clone_from(&before.record_state);
            st.unexpected_at = before.unexpected_at;
            st.record_unexpected_at = before.record_unexpected_at;
        }
    }

    /// The module id the stream status and tally know this computer by.
    pub fn source(&self) -> String {
        format!("obs_{}", self.id)
    }

    pub fn screen(&self) -> (bool, String) {
        lock(&self.screen).clone()
    }

    pub fn set_screen(&self, on: bool, key: &str) {
        *lock(&self.screen) = (on, key.to_owned());
    }

    fn mono(&self) -> f64 {
        self.base.elapsed().as_secs_f64()
    }

    pub fn connected_conn(&self) -> Option<Arc<Connection>> {
        lock(&self.conn).clone()
    }

    pub fn is_connected(&self) -> bool {
        lock(&self.state).link == Link::Connected
    }

    pub fn has_connection(&self) -> bool {
        lock(&self.conn).is_some()
    }

    pub fn scenes(&self) -> Vec<String> {
        lock(&self.state).scenes.clone()
    }

    pub fn program(&self) -> String {
        lock(&self.state).program.clone()
    }

    pub fn streaming(&self) -> bool {
        flag(&lock(&self.state).stream["outputActive"])
    }

    pub fn recording(&self) -> bool {
        flag(&lock(&self.state).record["outputActive"])
    }

    pub fn preview_scene(&self) -> String {
        lock(&self.state).preview_scene.clone()
    }

    pub fn captions_sent(&self) -> u64 {
        lock(&self.state).captions_sent
    }

    pub fn caption_error(&self) -> String {
        lock(&self.state).caption_error.clone()
    }

    // ---------------------------------------------------------------------------------------------------------- life cycle
    pub fn start(self: &Arc<Self>) {
        let mut task = lock(&self.task);
        if self.cfg().host.is_empty() || task.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        *task = Some(tokio::spawn(Arc::clone(self).run()));
    }

    pub async fn stop(&self) {
        self.halt().await;
        if let Some(s) = self.host.using::<StreamsCap>(STREAMS) {
            s.0.clear(&self.source());
        }
        if let Some(t) = self.host.using::<TallyCap>(TALLY) {
            t.0.clear(&self.source());
        }
    }

    /// End the connection and leave what this computer last published, for the machine that replaces it: cleared, it would read as off air.
    pub async fn halt(&self) {
        let task = lock(&self.task).take();
        if let Some(t) = task {
            t.abort();
            let _ = t.await;
        }
        let conn = lock(&self.conn).take();
        if let Some(c) = conn {
            c.close().await;
        }
    }

    async fn run(self: Arc<Self>) {
        let mut attempt = 0usize;
        let events = EVENTS | if self.cfg().audio.is_empty() { 0 } else { METERS };
        loop {
            let hear: OnEvent = {
                let me = std::sync::Weak::clone(&self.me);
                Arc::new(move |kind: &str, data: Value| {
                    if let Some(m) = me.upgrade() {
                        m.event(kind, &data);
                    }
                })
            };
            let cfg = self.cfg();
            let outcome = match Connection::open(self.host.net(), &cfg.host, cfg.port, &self.password, Some(hear), events).await {
                Ok(conn) => {
                    *lock(&self.conn) = Some(Arc::clone(&conn));
                    attempt = 0;
                    let r = self.session(&conn).await;
                    conn.close().await;
                    r
                }
                Err(e) => Err(e),
            };
            {
                let mut st = lock(&self.state);
                st.error = outcome.err().map_or_else(|| "The connection to OBS closed.".to_owned(), |e| e.0);
                st.link = Link::Unreachable;
                st.service_at = None;
                st.samples.clear();
                st.last_bytes = None;
            }
            *lock(&self.conn) = None;
            lock(&self.captions).clear(); // a line that waited for a reconnect would be long past
            self.publish();
            tokio::time::sleep(self.timing.retry[attempt.min(self.timing.retry.len() - 1)]).await;
            attempt += 1;
        }
    }

    /// Everything while one connection lasts: read it all once, then poll until it closes. `Ok` is a closed connection; `Err` a failed first read.
    async fn session(self: &Arc<Self>, conn: &Arc<Connection>) -> Result<(), ObsError> {
        self.first_read(conn).await?;
        {
            let mut st = lock(&self.state);
            st.link = Link::Connected;
            st.error.clear();
            st.ever_connected = true;
            st.captions_refused = 0;
            st.switching = false;
        }
        self.publish();
        // Dropped with this session, also when the machine is stopped in the middle of it.
        let mut sender = JoinSet::new();
        sender.spawn(Arc::clone(self).send_captions(Arc::clone(conn)));
        self.retry_outputs().await;
        let result = async {
            let (mut refused, mut asked) = (0, Instant::now());
            while !conn.is_closed() {
                if asked.elapsed() >= self.timing.service_every {
                    asked = Instant::now();
                    self.read_service(conn).await;
                }
                match self.poll(conn, false).await {
                    Ok(()) => refused = 0,
                    Err(e) if e.is_refusal() && refused < POLLS_REFUSED => refused += 1,
                    Err(e) => return Err(e),
                }
                self.publish();
                tokio::select! {
                    () = conn.closed() => {}
                    () = tokio::time::sleep(self.timing.poll) => {}
                }
            }
            Ok(())
        }
        .await;
        sender.shutdown().await;
        result
    }

    // ---------------------------------------------------------------------------------------------------------- reading
    async fn first_read(&self, conn: &Connection) -> Result<(), ObsError> {
        let v = conn.request("GetVersion", None).await?;
        lock(&self.state).version = text(&v["obsVersion"], 20);
        self.read_scenes(conn).await?;
        if let Ok(d) = conn.request("GetStudioModeEnabled", None).await {
            lock(&self.state).studio = flag(&d["studioModeEnabled"]);
        }
        self.read_replay(conn).await;
        self.read_service(conn).await;
        self.read_inputs(conn).await?;
        self.poll(conn, true).await
    }

    async fn read_scenes(&self, conn: &Connection) -> Result<(), ObsError> {
        let d = conn.request("GetSceneList", None).await?;
        let mut scenes: Vec<(i64, String)> = d["scenes"].as_array().into_iter().flatten().filter_map(|s| Some((int(&s["sceneIndex"]), s["sceneName"].as_str()?.to_owned()))).collect();
        // OBS gives the top scene the highest index: show them in OBS's own order, top first.
        scenes.sort_by_key(|s| std::cmp::Reverse(s.0));
        {
            let mut st = lock(&self.state);
            st.scenes = scenes.into_iter().map(|s| s.1).take(200).collect();
            d["currentProgramSceneName"].as_str().unwrap_or("").clone_into(&mut st.program);
            d["currentPreviewSceneName"].as_str().unwrap_or("").clone_into(&mut st.preview_scene);
        }
        Ok(())
    }

    async fn read_replay(&self, conn: &Connection) {
        let r = conn.request("GetReplayBufferStatus", None).await;
        let mut st = lock(&self.state);
        // Not switched on in OBS's output settings: the call fails, and the replay buffer is not available.
        (st.replay_available, st.replay_active) = match r {
            Ok(d) => (true, flag(&d["outputActive"])),
            Err(_) => (false, false),
        };
    }

    /// Only the service's name and YouTube's broadcast id: the key and server never leave this function.
    async fn read_service(&self, conn: &Connection) {
        let Ok(d) = conn.request("GetStreamServiceSettings", None).await else { return };
        let kind = d["streamServiceType"].as_str().unwrap_or("");
        let ss = &d["streamServiceSettings"];
        let name = if kind == "rtmp_common" { text(&ss["service"], 40) } else if kind.is_empty() { String::new() } else { "Custom server".to_owned() };
        let bid = ss["broadcast_id"].as_str().filter(|b| b.len() == 11 && b.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')).unwrap_or("");
        let mut st = lock(&self.state);
        st.youtube = if name.to_lowercase().contains("youtube") { bid.to_owned() } else { String::new() };
        st.service = name;
        st.service_at = Some(Instant::now());
    }

    /// Whether it is sending and the event it is set to, for a module that compares the event with the one it expects. Without a connection neither is known.
    pub fn encoder(&self) -> EncoderSeen {
        let st = lock(&self.state);
        let on = st.link == Link::Connected;
        EncoderSeen {
            id: self.source(),
            name: self.cfg().name.clone(),
            sending: on.then(|| flag(&st.stream["outputActive"])),
            event: if on { st.youtube.clone() } else { String::new() },
            heard: st.service_at.filter(|_| on).map(|at| at.elapsed()),
        }
    }

    /// Every input that has audio (`GetInputMute` answers only for those), and the mute of each. The watched ones are always asked for and kept.
    async fn read_inputs(&self, conn: &Connection) -> Result<(), ObsError> {
        let d = conn.request("GetInputList", None).await?;
        let cfg = self.cfg();
        let watched = |n: &str| cfg.audio.iter().any(|a| a.0 == n);
        let (mut names, mut captures) = (Vec::new(), BTreeSet::new());
        for (at, i) in d["inputs"].as_array().into_iter().flatten().enumerate() {
            let Some(name) = i["inputName"].as_str() else { continue };
            if at < MAX_ASKED || watched(name) {
                names.push(name.to_owned());
                if is_capture(i["inputKind"].as_str().unwrap_or("")) {
                    captures.insert(name.to_owned());
                }
            }
        }
        let (mut audio, mut muted) = (Vec::new(), HashMap::new());
        let asked = names.into_iter().map(|n| async move {
            let got = conn.request("GetInputMute", Some(json!({"inputName": n}))).await;
            (n, got)
        });
        let answers: Vec<_> = futures_util::stream::iter(asked).buffered(INPUTS_AT_ONCE).collect().await;
        let mut room = MAX_INPUTS.saturating_sub(answers.iter().filter(|(n, got)| got.is_ok() && watched(n)).count());
        for (n, got) in answers {
            let Ok(m) = got else { continue };
            if !watched(&n) {
                if room == 0 {
                    continue;
                }
                room -= 1;
            }
            muted.insert(n.clone(), flag(&m["inputMuted"]));
            audio.push(n);
        }
        let mut st = lock(&self.state);
        st.inputs = audio;
        st.captures = captures;
        st.muted = muted;
        Ok(())
    }

    /// `resumed`: the first look after connecting, when an output that was live and is not has stopped while nobody could hear.
    async fn poll(&self, conn: &Connection, resumed: bool) -> Result<(), ObsError> {
        let (st_, rec, stats) = tokio::try_join!(conn.request("GetStreamStatus", None), conn.request("GetRecordStatus", None), conn.request("GetStats", None))?;
        let (now, mono) = (epoch(), self.mono());
        let mut st = lock(&self.state);
        let (live, recording) = (flag(&st_["outputActive"]), flag(&rec["outputActive"]));
        let (was_live, was_recording) = (flag(&st.stream["outputActive"]), flag(&st.record["outputActive"]));
        st.stream = st_.clone();
        st.record = rec;
        st.stats = stats.clone();
        if was_live && !live {
            st.started_by_start.remove("stream");
        }
        if was_recording && !recording {
            st.started_by_start.remove("record");
        }
        if resumed {
            if !live && is_going(&st.stream_state) {
                st.unexpected_at = now;
                STOPPED.clone_into(&mut st.stream_state);
            }
            if !recording && is_going(&st.record_state) {
                st.record_unexpected_at = now;
                STOPPED.clone_into(&mut st.record_state);
            }
        }
        st.settle();
        if live && (st.stream_state.is_empty() || st.stream_state == STOPPED) {
            STARTED.clone_into(&mut st.stream_state);
        }
        if recording && (st.record_state.is_empty() || st.record_state == STOPPED) {
            STARTED.clone_into(&mut st.record_state);
        }
        while st.history.front().is_some_and(|h| now - h.0 > HISTORY_S) {
            st.history.pop_front();
        }
        if !live {
            st.last_bytes = None;
        }
        if !live && !recording {
            st.samples.clear();
            return Ok(());
        }
        // A recording alone is judged by the render and encode counters; the stream's own are 0.
        let (nbytes, skipped, total) = if live { (int(&st_["outputBytes"]), int(&st_["outputSkippedFrames"]), int(&st_["outputTotalFrames"])) } else { (0, 0, 0) };
        if live {
            if let Some(last) = st.last_bytes {
                if mono > last.0 && nbytes >= last.1 && total >= last.3 {
                    let frames = total - last.3;
                    let kbps = ((nbytes - last.1) as f64 * 8.0 / 1000.0 / (mono - last.0)).round() as i64;
                    let drop = if frames > 0 { ((skipped - last.2) as f64 * 100.0 / frames as f64 * 100.0).round() / 100.0 } else { 0.0 };
                    let row = (now, kbps, round1(float(&st_["outputCongestion"]) * 100.0), drop);
                    st.history.push_back(row);
                }
            }
            st.last_bytes = Some((mono, nbytes, skipped, total));
        }
        let row = [mono, skipped as f64, total as f64, int(&stats["renderSkippedFrames"]) as f64, int(&stats["renderTotalFrames"]) as f64, int(&stats["outputSkippedFrames"]) as f64, int(&stats["outputTotalFrames"]) as f64];
        if st.samples.back().is_some_and(|last| (1..7).any(|i| row[i] < last[i])) {
            st.samples.clear(); // counters reset: a new stream
        }
        st.samples.push_back(row);
        let window = self.timing.window.as_secs_f64();
        while st.samples.len() > 2 && row[0] - st.samples[1][0] >= window {
            st.samples.pop_front();
        }
        Ok(())
    }

    /// One event from OBS, on the reader's task.
    pub fn event(self: &Arc<Self>, kind: &str, data: &Value) {
        if kind == "InputVolumeMeters" {
            self.meters(data);
            return; // 20 a second: never publish from here
        }
        let mut later: Option<Later> = None;
        let mut renamed = None;
        // Only OBS's own word of a change: what is read on connecting is not a switch.
        if kind == "CurrentProgramSceneChanged" {
            if let Some(n) = data["sceneName"].as_str().filter(|n| !n.is_empty()) {
                relay_core::automation::event(&self.host, "obs.scene", n);
            }
        }
        {
            let mut st = lock(&self.state);
            match kind {
                "CurrentProgramSceneChanged" => {
                    if let Some(n) = data["sceneName"].as_str().filter(|n| !n.is_empty()) {
                        n.clone_into(&mut st.program);
                    }
                }
                "CurrentPreviewSceneChanged" => data["sceneName"].as_str().unwrap_or("").clone_into(&mut st.preview_scene),
                "StudioModeStateChanged" => {
                    st.studio = flag(&data["studioModeEnabled"]);
                    if st.studio {
                        later = Some(Later::Scenes);
                    } else {
                        st.preview_scene.clear();
                    }
                }
                "SceneListChanged" | "SceneCreated" | "SceneRemoved" => {
                    later = Some(Later::Scenes);
                }
                "SceneNameChanged" => {
                    if let (Some(old), Some(new)) = (data["oldSceneName"].as_str(), data["sceneName"].as_str().filter(|n| !n.is_empty())) {
                        for s in st.scenes.iter_mut().filter(|s| *s == old) {
                            new.clone_into(s);
                        }
                        if st.program == old {
                            new.clone_into(&mut st.program);
                        }
                        if st.preview_scene == old {
                            new.clone_into(&mut st.preview_scene);
                        }
                        renamed = Some((old.to_owned(), new.to_owned()));
                    }
                    later = Some(Later::Scenes);
                }
                "CurrentSceneCollectionChanging" => st.switching = true,
                "CurrentSceneCollectionChanged" => {
                    st.switching = false;
                    later = Some(Later::All);
                }
                "CurrentProfileChanged" => later = Some(Later::Profile),
                "InputCreated" | "InputRemoved" | "InputNameChanged" => {
                    later = Some(Later::Inputs);
                }
                "InputMuteStateChanged" => {
                    if let Some(n) = data["inputName"].as_str() {
                        if let Some(m) = st.muted.get_mut(n) {
                            *m = flag(&data["inputMuted"]);
                        }
                    }
                }
                "StreamStateChanged" => {
                    let new = data["outputState"].as_str().unwrap_or("").to_owned();
                    if stopped_alone(&st.stream_state, &new) {
                        st.unexpected_at = epoch();
                    } else if new == STARTING || new == STARTED {
                        st.unexpected_at = 0.0;
                        if new == STARTING {
                            later = Some(Later::Service); // the broadcast OBS picked may have changed
                        }
                    }
                    if new == STOPPED {
                        st.started_by_start.remove("stream");
                    }
                    st.stream_state = new;
                    st.stream["outputActive"] = json!(flag(&data["outputActive"]));
                    st.settle();
                }
                "RecordStateChanged" => {
                    let new = data["outputState"].as_str().unwrap_or("").to_owned();
                    if stopped_alone(&st.record_state, &new) {
                        st.record_unexpected_at = epoch();
                    } else if new == STARTING || new == STARTED {
                        st.record_unexpected_at = 0.0;
                    }
                    if new == STOPPED {
                        st.started_by_start.remove("record");
                    }
                    st.record["outputActive"] = json!(flag(&data["outputActive"]));
                    st.record["outputPaused"] = json!(new == "OBS_WEBSOCKET_OUTPUT_PAUSED");
                    st.record_state = new;
                    st.settle();
                }
                "ReplayBufferStateChanged" => (st.replay_available, st.replay_active) = (true, flag(&data["outputActive"])),
                "ReplayBufferSaved" => {
                    if let Some(p) = data["savedReplayPath"].as_str() {
                        st.replay_last = p.replace('\\', "/").rsplit('/').next().unwrap_or("").chars().take(120).collect();
                    }
                }
                _ => {}
            }
        }
        if let Some((old, new)) = renamed {
            self.follow_rename(&old, &new);
        }
        if let Some(l) = later {
            self.later(l);
        }
        self.publish();
    }

    /// A scene renamed in OBS stays its camera's scene: here at once, and in the saved settings.
    fn follow_rename(&self, old: &str, new: &str) {
        let mut cfg = (*self.cfg()).clone();
        if !cfg.tally.iter().any(|t| t.1 == old) {
            return;
        }
        for t in cfg.tally.iter_mut().filter(|t| t.1 == old) {
            new.clone_into(&mut t.1);
        }
        self.set_cfg(cfg);
        let saved = self.host.update_settings(KEY, |s| {
            let mut clean = clean_settings(s);
            for m in clean["machines"].as_array_mut().into_iter().flatten().filter(|m| m["id"] == json!(self.id)) {
                for t in m["tally"].as_array_mut().into_iter().flatten().filter(|t| t["scene"] == json!(old)) {
                    t["scene"] = json!(new);
                }
            }
            *s = clean;
            Ok::<_, ()>(())
        });
        if saved.is_err() {
            tracing::warn!("OBS {}: a renamed tally scene could not be saved", self.cfg().name);
        }
    }

    fn meters(&self, data: &Value) {
        let cfg = self.cfg();
        let now = Instant::now();
        let mut st = lock(&self.state);
        for i in data["inputs"].as_array().into_iter().flatten() {
            let Some(name) = i["inputName"].as_str().filter(|n| cfg.audio.iter().any(|a| a.0 == *n)) else { continue };
            let peak = i["inputLevelsMul"].as_array().into_iter().flatten().filter_map(|c| c.as_array().filter(|c| c.len() >= 2).and_then(|c| c[1].as_f64())).fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))));
            let level = peak.map_or(FLOOR_DB, db);
            let (_, mut held, mut at) = st.levels.get(name).copied().unwrap_or((FLOOR_DB, FLOOR_DB, None));
            if level >= held || at.is_none_or(|a| now.duration_since(a).as_secs_f64() > METER_HOLD_S) {
                (held, at) = (level, Some(now));
            }
            st.levels.insert(name.to_owned(), (level, held, at));
        }
    }

    fn later(self: &Arc<Self>, what: Later) {
        if lock(&self.conn).is_none() {
            return;
        }
        let me = Arc::clone(self);
        tokio::spawn(async move {
            let Some(conn) = me.connected_conn() else { return };
            match what {
                Later::Scenes => {
                    if me.read_scenes(&conn).await.is_ok() {
                        me.publish();
                    }
                }
                Later::Inputs => {
                    let _ = me.read_inputs(&conn).await;
                }
                Later::Service => me.read_service(&conn).await,
                Later::Profile => {
                    me.read_service(&conn).await;
                    me.read_replay(&conn).await;
                }
                Later::All => {
                    // What is refused now is read again at the next change.
                    let _ = me.read_scenes(&conn).await;
                    let _ = me.read_inputs(&conn).await;
                    me.read_service(&conn).await;
                    me.read_replay(&conn).await;
                    me.publish();
                }
            }
        });
    }

    // ---------------------------------------------------------------------------------------------------------- health
    pub fn rates(&self) -> (f64, f64, f64) {
        let st = lock(&self.state);
        (rate(&st.samples, 1), rate(&st.samples, 3), rate(&st.samples, 5))
    }

    pub fn health(&self) -> (&'static str, String) {
        self.health_at(epoch())
    }

    pub fn health_at(&self, now: f64) -> (&'static str, String) {
        let cfg = self.cfg();
        let where_ = &cfg.name;
        if cfg.host.is_empty() {
            return ("warn", format!("{where_}: no address"));
        }
        let rates = self.rates();
        let st = lock(&self.state);
        let missed = st.missed();
        if st.link != Link::Connected {
            let why = match st.link {
                Link::Connecting => "connecting",
                _ if st.error.is_empty() => "OBS cannot be reached.",
                _ => &st.error,
            };
            return match missed {
                Some(missed) => ("error", format!("{where_}: {missed} ({why})")),
                None if st.link == Link::Connecting => ("idle", format!("{where_}: connecting")),
                None => ("error", format!("{where_}: {why}")),
            };
        }
        if let Some(missed) = missed {
            return ("error", format!("{where_}: {missed}"));
        }
        let (live, recording) = (flag(&st.stream["outputActive"]), flag(&st.record["outputActive"]));
        for (active, at, what) in [(live, st.unexpected_at, "stream"), (recording, st.record_unexpected_at, "recording")] {
            if !active && at > 0.0 && now - at < self.timing.unexpected.as_secs_f64() {
                let mins = ((now - at) / 60.0).floor() as i64;
                return ("error", format!("{where_}: the {what} stopped by itself {}", if mins < 1 { "a moment ago".to_owned() } else { format!("{mins} min ago") }));
            }
        }
        if live && flag(&st.stream["outputReconnecting"]) {
            return ("warn", format!("{where_}: the stream is reconnecting"));
        }
        if live {
            let muted: Vec<&str> = cfg.audio.iter().filter(|a| a.1 && st.muted.get(&a.0) == Some(&true)).map(|a| a.0.as_str()).collect();
            if !muted.is_empty() {
                return ("warn", format!("{where_}: {} {} muted while live", muted.join(", "), if muted.len() == 1 { "is" } else { "are" }));
            }
            if cfg.captions && st.captions_refused >= CAPTIONS_REFUSED {
                return ("warn", format!("{where_}: OBS is refusing the captions"));
            }
        }
        if (recording || cfg.start_record) && st.stats["availableDiskSpace"].as_f64().is_some_and(|mb| mb < LOW_DISK_MB) {
            return ("warn", format!("{where_}: the recording disk is nearly full"));
        }
        if !st.switching && !st.scenes.is_empty() {
            if let Some((n, scene)) = cfg.tally.iter().find(|t| !st.scenes.contains(&t.1)) {
                return ("warn", format!("{where_}: camera {n}'s tally scene \"{scene}\" is not in OBS"));
            }
        }
        if live || recording {
            let (net, render, encode) = rates;
            let bad: Vec<String> = [("network", net, "dropped (network)"), ("encode", encode, "skipped (encoding)"), ("render", render, "lagged (rendering)")]
                .iter()
                .filter(|(_, r, _)| *r > DROP_WARN)
                .map(|(_, r, w)| format!("{:.1}% of frames {w}", r * 100.0))
                .collect();
            if !bad.is_empty() {
                return ("warn", format!("{where_}: {} in the last minute", bad.join(", ")));
            }
            return ("ok", format!("{where_}: {}", if live { "streaming" } else { "recording" }));
        }
        ("idle", format!("{where_}: connected, not streaming"))
    }

    pub fn publish(&self) {
        let cfg = self.cfg();
        if cfg.host.is_empty() {
            return;
        }
        let (health, detail) = self.health();
        let (live, since) = {
            let st = lock(&self.state);
            let live = if st.link == Link::Connected { Some(flag(&st.stream["outputActive"])) } else { None };
            (live, (live == Some(true)).then(|| epoch() - int(&st.stream["outputDuration"]) as f64 / 1000.0))
        };
        if let Some(s) = self.host.using::<StreamsCap>(STREAMS) {
            let _ = s.0.publish(&self.source(), StreamEntry { label: cfg.name.clone(), on_air: live, health: health.to_owned(), live_since: since, viewers: None, detail });
        }
        self.publish_tally();
        self.alert(health);
    }

    fn publish_tally(&self) {
        let Some(t) = self.host.using::<TallyCap>(TALLY) else { return };
        let cfg = self.cfg();
        let st = lock(&self.state);
        if cfg.tally.is_empty() || st.link != Link::Connected {
            t.0.clear(&self.source()); // unknown is not "off air"
            return;
        }
        // A camera whose scene is not in OBS is left out: unknown, not "off air".
        let cams = cfg.tally.iter().filter(|c| st.scenes.contains(&c.1)).map(|(n, scene)| json!({"n": n, "name": scene, "program": *scene == st.program, "preview": st.studio && *scene == st.preview_scene})).collect();
        t.0.publish(&self.source(), cams);
    }

    /// Raise the operator's chosen alert button once when this machine turns error (or warn).
    fn alert(&self, health: &str) {
        let rank = |h: &str| match h {
            "warn" => 1,
            "error" => 2,
            _ => 0,
        };
        let cfg = self.cfg();
        let bid = {
            let mut st = lock(&self.state);
            if health == "ok" || health == "idle" {
                st.alerted = "";
                return;
            }
            if health == "error" && st.link == Link::Unreachable && !st.ever_connected && st.missed().is_none() {
                return;
            }
            if rank(health) <= rank(st.alerted) {
                return;
            }
            st.alerted = if health == "error" { "error" } else { "warn" };
            if health == "error" { cfg.alert_error.clone() } else { cfg.alert_warn.clone() }
        };
        let Some(buttons) = self.host.using::<AlertButtonsCap>(ALERT_BUTTONS) else { return };
        if bid.is_empty() || !buttons.0.exists(&bid) || buttons.0.is_on(&bid) {
            return;
        }
        buttons.0.press(&bid, &format!("OBS ({})", cfg.name));
    }

    // ---------------------------------------------------------------------------------------------------------- acting
    fn connected(&self) -> Result<Arc<Connection>, ObsError> {
        lock(&self.conn).clone().ok_or_else(|| ObsError::new("OBS is not connected."))
    }

    /// OBS's own spelling of the scene called `name`, exact first, then any case; `""` when there is none.
    pub fn scene_named(&self, name: &str) -> String {
        let st = lock(&self.state);
        if st.scenes.iter().any(|s| s == name) {
            return name.to_owned();
        }
        st.scenes.iter().find(|s| same_name(s, name)).cloned().unwrap_or_default()
    }

    pub async fn set_scene(&self, scene: &str) -> Result<(), ObsError> {
        let conn = self.connected()?;
        if !lock(&self.state).scenes.iter().any(|s| s == scene) {
            return Err(ObsError::new("OBS has no scene with that name."));
        }
        conn.request("SetCurrentProgramScene", Some(json!({"sceneName": scene}))).await?;
        scene.clone_into(&mut lock(&self.state).program);
        self.publish();
        Ok(())
    }

    pub async fn set_preview(&self, scene: &str) -> Result<(), ObsError> {
        let conn = self.connected()?;
        let known = {
            let st = lock(&self.state);
            if !st.studio {
                return Err(ObsError::new("Studio mode is off in OBS."));
            }
            st.scenes.iter().any(|s| s == scene)
        };
        if !known {
            return Err(ObsError::new("OBS has no scene with that name."));
        }
        conn.request("SetCurrentPreviewScene", Some(json!({"sceneName": scene}))).await?;
        scene.clone_into(&mut lock(&self.state).preview_scene);
        self.publish();
        Ok(())
    }

    pub async fn take(&self) -> Result<(), ObsError> {
        let conn = self.connected()?;
        if !lock(&self.state).studio {
            return Err(ObsError::new("Studio mode is off in OBS."));
        }
        conn.request("TriggerStudioModeTransition", None).await.map(|_| ())
    }

    pub async fn set_studio(&self, on: bool) -> Result<(), ObsError> {
        let conn = self.connected()?;
        conn.request("SetStudioModeEnabled", Some(json!({"studioModeEnabled": on}))).await?;
        lock(&self.state).studio = on;
        if on {
            self.read_scenes(&conn).await?;
        } else {
            lock(&self.state).preview_scene.clear();
        }
        self.publish();
        Ok(())
    }

    /// Start, stop, pause or resume an output, or save the replay buffer. Sent once, never retried.
    pub async fn output(&self, which: &str, action: &str) -> Result<(), ObsError> {
        let Some(req) = output_request(which, action) else { return Err(ObsError::new("That is not something OBS can do.")) };
        if which == "replay" && !lock(&self.state).replay_available {
            return Err(ObsError::new("The replay buffer is off in OBS: switch it on under Settings > Output."));
        }
        let conn = self.connected()?;
        // An operator's stop is not "stopped by itself".
        let stopping = (action == "stop" && which != "replay").then(|| std::mem::replace(lock(&self.state).state_of(which), STOPPING.to_owned()));
        if let Err(e) = conn.request(req, None).await {
            if let Some(before) = stopping {
                *lock(&self.state).state_of(which) = before;
            }
            return Err(e);
        }
        if which == "record" && action == "pause" {
            // OBS accepts PauseRecord and does nothing when the recording cannot pause (Simple output mode with recording quality "Same as stream"), so
            // look before saying it worked.
            tokio::time::sleep(self.timing.pause_check).await;
            let rec = conn.request("GetRecordStatus", None).await?;
            let stuck = flag(&rec["outputActive"]) && !flag(&rec["outputPaused"]);
            lock(&self.state).record = rec;
            if stuck {
                return Err(ObsError::new("OBS did not pause the recording. In OBS's Simple output mode, set Recording Quality to anything but \"Same as stream\", or use Advanced mode."));
            }
        }
        Ok(())
    }

    /// Relay's Start was pressed: begin the outputs this computer is set to begin with it, if OBS is not already doing them. What OBS does not begin is
    /// an error in this computer's health, tried again when it reconnects; Start itself goes ahead without it.
    pub async fn follow_start(&self) {
        let cfg = self.cfg();
        if cfg.host.is_empty() {
            return;
        }
        {
            let mut st = lock(&self.state);
            st.stop_failed.clear();
            st.start_pressed = Some(Instant::now());
        }
        for (which, wanted) in [("record", cfg.start_record), ("stream", cfg.start_stream)] {
            if wanted {
                self.begin(which).await;
            }
        }
        self.publish();
    }

    async fn begin(&self, which: &'static str) {
        let busy = flag(&lock(&self.state).active(which)["outputActive"]);
        if self.is_connected() {
            if busy {
                lock(&self.state).start_failed.remove(which);
                return;
            }
            if self.output(which, "start").await.is_ok() {
                {
                    let mut st = lock(&self.state);
                    st.started_by_start.insert(which);
                    st.start_failed.remove(which);
                }
                self.host.record("obs.start", &format!("OBS ({}): started the {which} because Start was pressed", self.cfg().name), self.id()).await;
                return;
            }
        }
        tracing::warn!("OBS {}: could not start the {which} with Start", self.cfg().name);
        lock(&self.state).start_failed.insert(which);
    }

    /// Relay's Stop was pressed: end only what Start began here, never an output the operator started by hand.
    pub async fn follow_stop(&self) {
        let began: Vec<&'static str> = {
            let mut st = lock(&self.state);
            st.start_failed.clear();
            st.started_by_start.union(&st.stop_failed).copied().collect()
        };
        for which in began {
            self.end(which).await;
        }
        self.publish();
    }

    async fn end(&self, which: &'static str) {
        let done = self.is_connected() && self.output(which, "stop").await.is_ok();
        {
            let mut st = lock(&self.state);
            if done {
                st.started_by_start.remove(which);
                st.stop_failed.remove(which);
            } else {
                st.stop_failed.insert(which);
            }
        }
        if done {
            self.host.record("obs.stop", &format!("OBS ({}): stopped the {which} because Stop was pressed", self.cfg().name), self.id()).await;
        } else {
            tracing::warn!("OBS {}: could not stop the {which} with Stop", self.cfg().name);
        }
    }

    /// Back again: try what Start or Stop could not do.
    async fn retry_outputs(&self) {
        let (start, stop): (Vec<&'static str>, Vec<&'static str>) = {
            let st = lock(&self.state);
            let fresh = st.start_pressed.is_some_and(|at| at.elapsed() < self.timing.start_retry);
            (st.start_failed.iter().copied().filter(|_| fresh).collect(), st.stop_failed.iter().copied().collect())
        };
        for which in start {
            self.begin(which).await;
        }
        for which in stop {
            self.end(which).await;
        }
        self.publish();
    }

    /// The sources of `scene`, top first: each one's name and whether it is shown.
    pub async fn sources(&self, scene: &str) -> Result<Vec<Value>, ObsError> {
        let conn = self.connected()?;
        if !lock(&self.state).scenes.iter().any(|s| s == scene) {
            return Err(ObsError::new("OBS has no scene with that name."));
        }
        let d = conn.request("GetSceneItemList", Some(json!({"sceneName": scene}))).await?;
        let items = d["sceneItems"].as_array().into_iter().flatten().rev().take(MAX_ITEMS);
        Ok(items.filter_map(|i| Some(json!({"source": i["sourceName"].as_str()?, "visible": flag(&i["sceneItemEnabled"])}))).collect())
    }

    /// The names of the audio inputs a cable can reach.
    pub fn captures(&self) -> Vec<String> {
        let st = lock(&self.state);
        st.inputs.iter().filter(|n| st.captures.contains(*n)).cloned().collect()
    }

    /// What the signal path needs of this computer now. The scene on air is asked for as this is read.
    pub async fn path(&self) -> PathState {
        let mut got = {
            let st = lock(&self.state);
            PathState {
                connected: st.link == Link::Connected,
                program: st.program.clone(),
                inputs: st.inputs.iter().map(|n| PathInput { name: n.clone(), muted: st.muted.get(n) == Some(&true), capture: st.captures.contains(n) }).collect(),
                items: None,
                everywhere: Vec::new(),
                streaming: flag(&st.stream["outputActive"]),
                recording: flag(&st.record["outputActive"]),
            }
        };
        let Ok(conn) = self.connected() else { return got };
        if let Ok(d) = conn.request("GetSceneItemList", Some(json!({"sceneName": got.program}))).await {
            let items = d["sceneItems"].as_array().into_iter().flatten().take(MAX_ITEMS);
            got.items = Some(items.map(|i| SceneItem {
                source: i["sourceName"].as_str().unwrap_or("").to_owned(),
                visible: flag(&i["sceneItemEnabled"]),
                nests: i["sourceType"] == "OBS_SOURCE_TYPE_SCENE" || flag(&i["isGroup"]),
            }).collect());
        }
        // The desktop and microphone devices set in OBS's audio settings are heard in every scene.
        if let Ok(Value::Object(d)) = conn.request("GetSpecialInputs", None).await {
            got.everywhere = d.values().filter_map(Value::as_str).map(str::to_owned).collect();
        }
        got
    }

    /// Show or hide one source of a scene.
    pub async fn set_source(&self, scene: &str, source: &str, visible: bool) -> Result<(), ObsError> {
        let conn = self.connected()?;
        if !self.sources(scene).await?.iter().any(|s| s["source"] == source) {
            return Err(ObsError::new("That scene has no source with that name."));
        }
        let found = conn.request("GetSceneItemId", Some(json!({"sceneName": scene, "sourceName": source}))).await?;
        let id = int(&found["sceneItemId"]);
        conn.request("SetSceneItemEnabled", Some(json!({"sceneName": scene, "sceneItemId": id, "sceneItemEnabled": visible}))).await?;
        Ok(())
    }

    /// Set an audio input's volume in dB, and answer what OBS then holds.
    pub async fn set_volume(&self, name: &str, db: f64) -> Result<f64, ObsError> {
        let conn = self.connected()?;
        if !lock(&self.state).inputs.iter().any(|i| i == name) {
            return Err(ObsError::new("OBS has no audio input with that name."));
        }
        conn.request("SetInputVolume", Some(json!({"inputName": name, "inputVolumeDb": db}))).await?;
        let now = conn.request("GetInputVolume", Some(json!({"inputName": name}))).await?;
        Ok(round1(float(&now["inputVolumeDb"])))
    }

    pub async fn set_mute(&self, name: &str, muted: bool) -> Result<(), ObsError> {
        let conn = self.connected()?;
        if !lock(&self.state).inputs.iter().any(|i| i == name) {
            return Err(ObsError::new("OBS has no audio input with that name."));
        }
        conn.request("SetInputMute", Some(json!({"inputName": name, "inputMuted": muted}))).await?;
        lock(&self.state).muted.insert(name.to_owned(), muted);
        self.publish();
        Ok(())
    }

    /// The watched inputs' meters and mutes.
    pub fn audio(&self) -> Vec<Value> {
        let (now, st) = (Instant::now(), lock(&self.state));
        self.cfg()
            .audio
            .iter()
            .map(|(name, _)| {
                let (level, held, at) = st.levels.get(name).copied().unwrap_or((FLOOR_DB, FLOOR_DB, None));
                let fresh = at.is_some_and(|a| now.duration_since(a).as_secs_f64() <= METER_HOLD_S * 2.0);
                json!({"name": name, "present": st.muted.contains_key(name), "muted": st.muted.get(name) == Some(&true), "db": round1(level), "peak": round1(if fresh { held } else { level })})
            })
            .collect()
    }

    /// A small JPEG of the program scene, shared by every page asking within `preview_min`.
    pub async fn screenshot(&self) -> Result<Vec<u8>, ObsError> {
        let _one = self.shot_lock.lock().await;
        if let Some((at, img)) = lock(&self.state).shot.as_ref() {
            if !img.is_empty() && at.elapsed() < self.timing.preview_min {
                return Ok(img.clone());
            }
        }
        let conn = self.connected()?;
        let program = lock(&self.state).program.clone();
        if program.is_empty() {
            return Err(ObsError::new("OBS is not connected."));
        }
        let d = conn.request("GetSourceScreenshot", Some(json!({"sourceName": program, "imageFormat": "jpg", "imageWidth": PREVIEW_WIDTH, "imageCompressionQuality": 60}))).await?;
        let data = d["imageData"].as_str().unwrap_or("");
        let unreadable = || ObsError::new("OBS sent a picture Relay could not read.");
        let img = STANDARD.decode(data.split_once(',').map_or(data, |p| p.1)).map_err(|_| unreadable())?;
        if !img.starts_with(&[0xff, 0xd8]) {
            return Err(unreadable());
        }
        lock(&self.state).shot = Some((Instant::now(), img.clone()));
        Ok(img)
    }

    // ---------------------------------------------------------------------------------------------------------- captions
    pub fn wants(&self, stream: &str, lang: &str) -> bool {
        let cfg = self.cfg();
        if !cfg.captions {
            return false;
        }
        if cfg.caption_lang == SOURCE_LANGUAGE {
            return stream == "transcription";
        }
        stream == "translation" && lang == cfg.caption_lang
    }

    /// A finished line, held for the caption delay (to line up with a delayed stream) before it is queued.
    pub fn caption_line(self: &Arc<Self>, line: String) {
        let delay = self.cfg().caption_delay;
        if delay > 0.0 {
            // More lines than a delay could ever hold is a runaway source: the newest is dropped.
            let Ok(place) = Arc::clone(&self.delayed).try_acquire_owned() else { return };
            let me = Arc::clone(self);
            let wait = Duration::from_secs_f64(delay);
            tokio::spawn(async move {
                let _place = place;
                tokio::time::sleep(wait).await;
                me.queue_caption(line);
            });
        } else {
            self.queue_caption(line);
        }
    }

    pub fn queue_caption(&self, line: String) {
        if lock(&self.conn).is_none() || !self.streaming() {
            return; // nothing to caption: OBS refuses captions while not streaming
        }
        {
            let mut q = lock(&self.captions);
            while q.len() >= CAPTION_QUEUE {
                q.pop_front(); // behind: drop the oldest rather than fall further behind
            }
            q.push_back(line);
        }
        self.caption_ready.notify_one();
    }

    async fn send_captions(self: Arc<Self>, conn: Arc<Connection>) {
        loop {
            let next = lock(&self.captions).pop_front();
            let Some(text) = next else {
                self.caption_ready.notified().await;
                continue;
            };
            for line in caption_lines(&text, CAPTION_LINE) {
                let r = conn.request("SendStreamCaption", Some(json!({"captionText": line}))).await;
                {
                    let mut st = lock(&self.state);
                    match r {
                        Ok(_) => (st.captions_sent, st.captions_refused, st.caption_error) = (st.captions_sent + 1, 0, String::new()),
                        Err(e) => (st.captions_refused, st.caption_error) = (st.captions_refused.saturating_add(1), e.0),
                    }
                }
                tokio::time::sleep(self.timing.caption_gap).await;
            }
        }
    }

    // ---------------------------------------------------------------------------------------------------------- the channels core lists
    /// This computer's scenes as the channels it reports: each OBS scene is a video source channel in core, so a scene and the camera it shows can be named once.
    pub fn channels(&self) -> Vec<Value> {
        lock(&self.state).scenes.iter().map(|n| json!({"key": format!("{}:{n}", self.id), "kind": "video", "direction": "source", "gear_name": n})).collect()
    }

    // ---------------------------------------------------------------------------------------------------------- admin view
    pub fn snapshot(&self) -> Value {
        let (health, detail) = self.health();
        let (net, render, encode) = self.rates();
        let st = lock(&self.state);
        let (s, r, stats) = (&st.stream, &st.record, &st.stats);
        let yt = &st.youtube;
        json!({
            "id": self.id, "state": st.link.word(), "error": st.error, "health": health, "detail": detail,
            "version": st.version, "scenes": st.scenes, "program": st.program,
            "studio": st.studio, "preview_scene": st.preview_scene,
            "stream": {"active": flag(&s["outputActive"]), "reconnecting": flag(&s["outputReconnecting"]), "duration_ms": int(&s["outputDuration"]),
                       "bytes": int(&s["outputBytes"]), "congestion": float(&s["outputCongestion"]), "skipped": int(&s["outputSkippedFrames"]), "total": int(&s["outputTotalFrames"])},
            "record": {"active": flag(&r["outputActive"]), "paused": flag(&r["outputPaused"]), "duration_ms": int(&r["outputDuration"]), "bytes": int(&r["outputBytes"])},
            "replay": {"available": st.replay_available, "active": st.replay_active, "last": st.replay_last},
            "stats": {"cpu": round1(float(&stats["cpuUsage"])), "memory_mb": float(&stats["memoryUsage"]).round() as i64, "fps": round1(float(&stats["activeFps"])),
                      "render_ms": round1(float(&stats["averageFrameRenderTime"])), "disk_mb": float(&stats["availableDiskSpace"]).round() as i64,
                      "render_skipped": int(&stats["renderSkippedFrames"]), "render_total": int(&stats["renderTotalFrames"]),
                      "encode_skipped": int(&stats["outputSkippedFrames"]), "encode_total": int(&stats["outputTotalFrames"])},
            "minute": {"network": (net * 10000.0).round() / 100.0, "render": (render * 10000.0).round() / 100.0, "encode": (encode * 10000.0).round() / 100.0},
            "history": st.history.iter().map(|h| json!([h.0, h.1, h.2, h.3])).collect::<Vec<_>>(),
            "service": st.service,
            "youtube": if yt.is_empty() { Value::Null } else { json!({"id": yt, "watch": format!("https://www.youtube.com/watch?v={yt}"), "studio": format!("https://studio.youtube.com/video/{yt}/livestreaming")}) },
            "inputs": st.inputs,
            "captions_sent": st.captions_sent, "caption_error": st.caption_error,
        })
    }
}

enum Later {
    Scenes,
    Inputs,
    Service,
    Profile,
    All,
}

const STARTING: &str = "OBS_WEBSOCKET_OUTPUT_STARTING";
const STARTED: &str = "OBS_WEBSOCKET_OUTPUT_STARTED";
const STOPPING: &str = "OBS_WEBSOCKET_OUTPUT_STOPPING";
const STOPPED: &str = "OBS_WEBSOCKET_OUTPUT_STOPPED";

/// Whether an output last heard in `state` was running and nobody had asked it to stop.
fn is_going(state: &str) -> bool {
    !matches!(state, "" | STOPPING | STOPPED)
}

/// Stopped without passing through "stopping". An output never heard of counts: its end is all that was seen.
fn stopped_alone(before: &str, new: &str) -> bool {
    new == STOPPED && !matches!(before, STOPPING | STOPPED)
}

impl State {
    fn active(&self, which: &str) -> &Value {
        if which == "record" { &self.record } else { &self.stream }
    }

    fn state_of(&mut self, which: &str) -> &mut String {
        if which == "record" { &mut self.record_state } else { &mut self.stream_state }
    }

    /// Forget a failed Start once the output runs, and a failed Stop once it does not.
    fn settle(&mut self) {
        let (live, recording) = (flag(&self.stream["outputActive"]), flag(&self.record["outputActive"]));
        let on = |w: &str| if w == "record" { recording } else { live };
        self.start_failed.retain(|w| !on(w));
        self.stop_failed.retain(|w| on(w));
    }

    /// What Start or Stop asked of OBS that it has not done.
    fn missed(&self) -> Option<String> {
        let name = |w: &str| if w == "record" { "recording" } else { "stream" };
        if let Some(w) = self.start_failed.iter().next() {
            return Some(format!("OBS did not start the {} with Start", name(w)));
        }
        self.stop_failed.iter().next().map(|w| format!("OBS did not stop the {} with Stop", name(w)))
    }
}

/// Skipped over total for counter pair `i` between the oldest and newest sample in the window.
fn rate(samples: &VecDeque<[f64; 7]>, i: usize) -> f64 {
    if samples.len() < 2 {
        return 0.0;
    }
    let (a, b) = (samples[0], samples[samples.len() - 1]);
    let total = b[i + 1] - a[i + 1];
    if total > 0.0 { (b[i] - a[i]) / total } else { 0.0 }
}

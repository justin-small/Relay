//! One REAPER computer in the service (`service.py`'s `Machine`): its link, auto-record, the checks that guard the recording and the alarm they raise.
//!
//! Once a second the service asks each computer to [`Machine::tick`]:
//!
//! - **follow the service**: when "record while the stream is on air" is set and any stream source reports on air, "record during schedule windows" is
//!   set and a schedule window is open, or "record when Start is pressed" is set and it was, it starts REAPER recording; when none holds any more it stops,
//!   after the computer's stop delay, a recording it started itself. A recording someone stopped (from Relay or in REAPER) while it should run is not
//!   started again until the reason ends and comes back, and it is an error ("stopped while the service is live");
//! - **check the recording**: no track armed, an expected track not armed, or an armed track silent for the silence time while recording are warnings;
//!   REAPER not answering (after it answered once in this run) and a recording that should be running but is not are errors. A problem raises the
//!   operator's chosen alert button once.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use relay_core::caps::{AlertButtonsCap, ALERT_BUTTONS};
use relay_core::text::same_name;
use relay_core::Host;
use serde_json::{json, Value};
use tokio::task::JoinHandle;

use crate::client::{wall, Handler, Link, Timing, Track};
use crate::osc::Message;

/// REAPER's meter (0..1) below this is silence; about -60 dB (0.5 read -27 dB live).
pub const SILENT_VU: f64 = 0.1;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A computer's saved settings, read from the cleaned JSON.
#[derive(Clone, Debug, Default)]
pub struct Cfg {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub listen_port: u16,
    pub tracks: u32,
    pub follow_stream: bool,
    pub follow_start: bool,
    pub follow_schedule: bool,
    pub stop_delay: f64,
    pub song_markers: bool,
    pub message_markers: bool,
    pub check_armed: bool,
    pub expect: Vec<String>,
    pub silent_s: f64,
    pub alert_error: String,
    pub alert_warn: String,
}

impl Cfg {
    /// From one entry of the cleaned `machines`.
    pub fn from_json(m: &Value) -> Self {
        let s = |k: &str| m[k].as_str().unwrap_or("").to_owned();
        let n = |k: &str| m[k].as_i64().unwrap_or(0);
        Self {
            id: s("id"),
            name: s("name"),
            host: s("host"),
            port: u16::try_from(n("port")).unwrap_or(8000),
            listen_port: u16::try_from(n("listen_port")).unwrap_or(9001),
            tracks: u32::try_from(n("tracks")).unwrap_or(16),
            follow_stream: m["follow_stream"] == Value::Bool(true),
            follow_start: m["follow_start"] == Value::Bool(true),
            follow_schedule: m["follow_schedule"] == Value::Bool(true),
            stop_delay: n("stop_delay") as f64,
            song_markers: m["song_markers"] == Value::Bool(true),
            message_markers: m["message_markers"] == Value::Bool(true),
            check_armed: m["check_armed"] == Value::Bool(true),
            expect: m["expect"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(str::to_owned)).collect(),
            silent_s: n("silent_s") as f64,
            alert_error: s("alert_error"),
            alert_warn: s("alert_warn"),
        }
    }
}

/// What the machine remembers between ticks.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// A fixed sentence when the socket could not be opened.
    pub error: String,
    pub ever_reached: bool,
    /// The service says record.
    pub wanted: bool,
    pub wanted_since: f64,
    pub unwanted_since: f64,
    /// Relay's auto-record started the recording that is running.
    pub ours: bool,
    /// Relay sent `/record` at this time and waits for REAPER to say so (0: not waiting).
    pub asked_at: f64,
    /// Someone stopped while wanted: do not start again until wanted ends.
    pub held: bool,
    /// Relay sent `/stop`.
    pub stopping: bool,
    /// When, until REAPER says it stopped (0: not waiting).
    pub stop_sent_at: f64,
    pub unexpected_at: f64,
    pub alerted: &'static str,
}

/// `m:ss` or `h:mm:ss`.
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as i64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub struct Machine {
    host: Host,
    cfg: Mutex<Cfg>,
    pub link: Link,
    run: Mutex<Run>,
    timing: Timing,
    task: Mutex<Option<JoinHandle<()>>>,
    me: Weak<Machine>,
}

impl Machine {
    pub fn new(host: Host, cfg: &Value, timing: Timing) -> Arc<Self> {
        let c = Cfg::from_json(cfg);
        Arc::new_cyclic(|me| Self {
            link: Link::new(host.net().clone(), &c.host, c.port, c.listen_port, SILENT_VU, c.tracks, timing.clone()),
            host,
            cfg: Mutex::new(c),
            run: Mutex::new(Run::default()),
            timing,
            task: Mutex::new(None),
            me: std::sync::Weak::clone(me),
        })
    }

    pub fn id(&self) -> String {
        lock(&self.cfg).id.clone()
    }

    pub fn cfg(&self) -> Cfg {
        lock(&self.cfg).clone()
    }

    /// Change a setting of the running computer (a test; the page saves settings and restarts the service).
    pub fn with_cfg<R>(&self, f: impl FnOnce(&mut Cfg) -> R) -> R {
        f(&mut lock(&self.cfg))
    }

    /// What the machine remembers between ticks.
    pub fn run(&self) -> MutexGuard<'_, Run> {
        lock(&self.run)
    }

    pub fn error(&self) -> String {
        lock(&self.run).error.clone()
    }

    pub fn reached(&self) -> bool {
        self.link.reached(wall())
    }

    /// Recording, as far as anyone can tell: REAPER said so and still answers.
    pub fn recording(&self) -> bool {
        self.reached() && self.link.state().recording
    }

    /// REAPER answers and has said whether it records: only then may `/record`, which toggles, be sent.
    pub fn known(&self, now: f64) -> bool {
        self.link.reached(now) && self.link.state().record_heard
    }

    /// Carry over what the machine before this one (the same computer, before a restart) remembered.
    pub fn take_over(&self, old: Run, now: f64) {
        let mut r = lock(&self.run);
        *r = Run { error: std::mem::take(&mut r.error), ever_reached: false, wanted_since: now, ..old };
    }

    // -- life ------------------------------------------------------------------------------------------------------------------------
    pub async fn start(&self) {
        if self.cfg().host.is_empty() {
            "Set REAPER's address.".clone_into(&mut lock(&self.run).error);
            return;
        }
        let Some(me) = self.me.upgrade() else { return };
        // Looking REAPER's name up may take a while: the module is on without waiting for it.
        *lock(&self.task) = Some(tokio::spawn(async move { me.keep_open().await }));
    }

    fn handler(&self) -> Handler {
        let me = std::sync::Weak::clone(&self.me);
        Arc::new(move |msgs: Vec<Message>| {
            let me = std::sync::Weak::clone(&me);
            Box::pin(async move {
                if let Some(m) = me.upgrade() {
                    m.apply(&msgs, wall()).await;
                }
            })
        })
    }

    async fn open(&self) -> bool {
        match self.link.open(self.handler()).await {
            Ok(()) => {
                lock(&self.run).error.clear();
                true
            }
            Err(e) => {
                lock(&self.run).error = e;
                false
            }
        }
    }

    /// Open the socket. If the listen port is taken (often by a Relay that is still closing), try again until it is free. Then keep the state fresh.
    async fn keep_open(&self) {
        while !self.open().await {
            tokio::time::sleep(self.timing.retry).await;
        }
        self.heartbeat().await;
    }

    pub async fn stop(&self) {
        let task = lock(&self.task).take();
        if let Some(t) = task {
            t.abort();
            let _ = t.await;
        }
        self.link.close();
    }

    /// Ask for the whole state only when REAPER has been quiet: a refresh delays its live answers.
    async fn heartbeat(&self) {
        let mut last = wall();
        loop {
            tokio::time::sleep(self.timing.heartbeat).await;
            let now = wall();
            let (heard, unknown) = {
                let st = self.link.state();
                (st.heard_at, !st.record_heard)
            };
            // Also while REAPER talks (a rolling one sends the time) but has not yet said whether it records.
            if now - last >= self.timing.quiet && (unknown || now - heard >= self.timing.quiet) {
                last = now;
                self.link.refresh();
            }
        }
    }

    // -- what REAPER reports ---------------------------------------------------------------------------------------------------------
    /// Take in what REAPER sent and act on what changed.
    pub async fn apply(&self, msgs: &[Message], now: f64) {
        for kind in self.link.apply(msgs, now) {
            self.changed(kind, now).await;
        }
    }

    async fn changed(&self, kind: &str, now: f64) {
        let recording = self.link.state().recording;
        let mut said = None;
        {
            let mut r = lock(&self.run);
            r.ever_reached = true;
            if kind != "record" && kind != "record_first" {
                return;
            }
            if recording {
                r.asked_at = 0.0;
                r.unexpected_at = 0.0;
                r.held = false;
                r.stopping = false;
                r.stop_sent_at = 0.0;
                // Silence is counted from the start of the take.
                for t in self.link.state().tracks.values_mut() {
                    t.loud_at = t.loud_at.max(now);
                }
            } else {
                r.stop_sent_at = 0.0;
                // A first word of "not recording" is a stop only for a recording Relay had running, not one it still waits for.
                let pending = kind == "record_first" && r.asked_at != 0.0;
                if r.wanted && !r.stopping && !pending && (kind == "record" || r.ours) {
                    r.unexpected_at = now;
                    r.held = true;
                    said = Some(format!("REAPER ({}): recording stopped while the service is live", lock(&self.cfg).name));
                }
                r.ours = r.ours && pending;
                r.stopping = false;
            }
        }
        if let Some(s) = said {
            self.host.record("reaper.stopped", &s, &self.id()).await;
        }
    }

    // -- the service -----------------------------------------------------------------------------------------------------------------
    /// Start and stop recording as the service asks. `started`: Relay's Start has been pressed.
    pub async fn tick(&self, on_air: bool, window: bool, now: f64, started: bool) {
        let cfg = self.cfg();
        let known = self.known(now);
        let recording = self.link.state().recording;
        let mut said: Vec<(&str, String)> = Vec::new();
        {
            let mut r = lock(&self.run);
            let want = (cfg.follow_stream && on_air) || (cfg.follow_schedule && window) || (cfg.follow_start && started);
            if want != r.wanted {
                r.wanted = want;
                if want {
                    r.wanted_since = now;
                    r.held = false;
                } else {
                    r.unwanted_since = now;
                    r.stopping = false;
                }
            }
            if !known {
                return;
            }
            let why = if cfg.follow_stream && on_air {
                "the stream is on air"
            } else if cfg.follow_start && started {
                "Start was pressed"
            } else {
                "a schedule window is open"
            };
            if want && !recording && !r.held && r.asked_at == 0.0 && self.link.record() {
                r.asked_at = now;
                r.ours = true;
                said.push(("reaper.record", format!("REAPER ({}): started recording because {why}", cfg.name)));
            }
            if r.asked_at != 0.0 && now - r.asked_at > self.timing.start_grace && !recording {
                r.asked_at = 0.0;
                r.held = true; // it did not start: say so and do not keep pressing record
                r.unexpected_at = now;
            }
            if !want && r.ours && recording && !r.stopping && now - r.unwanted_since >= cfg.stop_delay && self.link.stop() {
                r.stopping = true;
                r.stop_sent_at = now;
                said.push(("reaper.stop", format!("REAPER ({}): stopped recording, the service is over", cfg.name)));
            }
            if r.unexpected_at != 0.0 && (!want || now - r.unexpected_at > self.timing.unexpected) {
                r.unexpected_at = 0.0;
            }
        }
        for (action, summary) in said {
            self.host.record(action, &summary, &cfg.id).await;
        }
    }

    // -- health ----------------------------------------------------------------------------------------------------------------------
    /// The tracks REAPER really has (not its empty slots).
    pub fn tracks(&self) -> Vec<Value> {
        self.link.state().tracks.values().filter(|t| t.real()).map(|t| json!({"n": t.n, "name": t.name, "armed": t.armed, "muted": t.muted, "vu": (t.vu * 1000.0).round() / 1000.0})).collect()
    }

    /// `[(level, sentence)]`, worst first. Sentences are fixed apart from names the operator gave.
    pub fn problems(&self, now: f64) -> Vec<(&'static str, String)> {
        let cfg = self.cfg();
        let r = lock(&self.run);
        if !r.error.is_empty() {
            return vec![("error", r.error.clone())];
        }
        if r.stop_sent_at != 0.0 && now - r.stop_sent_at > self.timing.stop_confirm {
            return vec![("warn", "REAPER has not confirmed the stop. It may be waiting on its prompt to save, delete or rename the new files: answer it in REAPER, and turn it off under Settings > Recording.".to_owned())];
        }
        // A recording is wanted and REAPER has had its time to say whether it records.
        let missed = r.wanted && now - r.wanted_since >= self.timing.start_grace && !self.known(now);
        if missed && !r.ever_reached {
            return vec![("error", "REAPER has not answered, so the service is not being recorded.".to_owned())];
        }
        if !self.link.reached(now) {
            return if r.ever_reached {
                vec![("error", "REAPER stopped answering. Is it running, with the OSC surface on?".to_owned())]
            } else {
                vec![("idle", "Waiting for REAPER to answer. Check the OSC surface's device IP and port.".to_owned())]
            };
        }
        let mut out: Vec<(&'static str, String)> = Vec::new();
        if missed {
            out.push(("error", "REAPER has not said whether it is recording.".to_owned()));
        }
        if r.unexpected_at != 0.0 {
            out.push(("error", "REAPER is not recording while the service is live.".to_owned()));
        }
        let st = self.link.state();
        let real: Vec<&Track> = st.tracks.values().filter(|t| t.real()).collect();
        let armed: Vec<&Track> = real.iter().copied().filter(|t| t.armed).collect();
        if cfg.check_armed && armed.is_empty() {
            out.push(("warn", "No track is armed to record.".to_owned()));
        }
        for name in &cfg.expect {
            let hit: Vec<&&Track> = real.iter().filter(|t| same_name(&t.name, name)).collect();
            if hit.is_empty() {
                out.push(("warn", format!("There is no track called {name}.")));
            } else if !hit.iter().any(|t| t.armed) {
                out.push(("warn", format!("{name} is not armed.")));
            }
        }
        if st.recording && cfg.silent_s != 0.0 {
            for t in &armed {
                let since = if t.loud_at == 0.0 { st.record_since.unwrap_or(now) } else { t.loud_at };
                let quiet = now - since;
                if quiet >= cfg.silent_s {
                    let who = if t.name.is_empty() { format!("Track {}", t.n) } else { t.name.clone() };
                    out.push(("warn", format!("{who} has been silent for {} s.", quiet as i64)));
                }
            }
        }
        out
    }

    pub fn health_at(&self, now: f64) -> (&'static str, String) {
        let probs = self.problems(now);
        for level in ["error", "warn", "idle"] {
            let hit: Vec<&str> = probs.iter().filter(|p| p.0 == level).map(|p| p.1.as_str()).collect();
            if !hit.is_empty() {
                return (level, hit.join(" "));
            }
        }
        let st = self.link.state();
        if st.recording {
            return ("ok", format!("Recording, {}.", clock(wall() - st.record_since.unwrap_or_else(wall))));
        }
        ("idle", "Connected, not recording.".to_owned())
    }

    pub fn health(&self) -> (&'static str, String) {
        self.health_at(wall())
    }

    /// Raise the operator's chosen alert button once when this computer turns error (or warn).
    pub fn alarm(&self, now: f64) {
        let (level, _) = self.health_at(now);
        let cfg = self.cfg();
        let mut r = lock(&self.run);
        if level == "ok" || level == "idle" {
            r.alerted = "";
            return;
        }
        let rank = |l: &str| match l {
            "warn" => 1,
            "error" => 2,
            _ => 0,
        };
        if rank(level) <= rank(r.alerted) {
            return;
        }
        r.alerted = level;
        drop(r);
        let bid = if level == "error" { cfg.alert_error } else { cfg.alert_warn };
        let Some(buttons) = self.host.using::<AlertButtonsCap>(ALERT_BUTTONS) else { return };
        if bid.is_empty() || !buttons.0.exists(&bid) || buttons.0.is_on(&bid) {
            return;
        }
        buttons.0.press(&bid, &format!("REAPER ({})", cfg.name));
    }

    pub fn snapshot(&self) -> Value {
        let (level, detail) = self.health();
        let (wanted, ours) = {
            let r = lock(&self.run);
            (r.wanted, r.ours)
        };
        let recording = self.recording();
        let st = self.link.state().clone();
        json!({
            "id": self.id(), "name": self.cfg().name, "reached": self.reached(), "health": level, "detail": detail,
            "recording": recording, "playing": st.playing, "time": (st.time * 100.0).round() / 100.0,
            "record_since": st.record_since.filter(|_| recording), "marker": st.marker_name, "tracks": self.tracks(),
            "wanted": wanted, "auto": ours,
        })
    }
}

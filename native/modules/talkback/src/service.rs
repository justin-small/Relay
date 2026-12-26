//! The talkback engine (`service.py`): the crew's talkback mics, each transcribed on a session of its own.
//!
//! Talkback runs more than one lane (#842): a [`Service`] holds one [`Lane`] for each lane in the settings. A lane has its own bus lane tap, its own
//! transcription session (opened through core's `core.transcription`), its own start, stop and restart, its own error state, ring of text, status and
//! cost. They share only what must be shared: the people listening for text (`talkback.lines`), the epoch that names this run of the server, and the two
//! rules that look across lanes: at most as many sessions at once as the transcription seam allows, and no two lanes on one bus lane unless the operator
//! confirmed it.
//!
//! It is separate from the caption feed. It never translates and never touches the hub: the text lives here, in a short ring for each lane and a list of
//! listeners, so none of it can reach the transcription or translation feeds, a recording or an export.

use std::cmp::Ordering as Cmp;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use relay_core::caps::{
    AlertButtonsCap, BoardWidgets, Cues, Ear, Session, SessionRefused, SessionRequest, TagAction, TalkbackHits, TalkbackLines, TranscriptionCap, Turn, ALERT_BUTTONS,
    BOARD_WIDGETS, CUES, CUE_HEARD, TAG_ACTION, TALKBACK_HIT, TALKBACK_HITS, TALKBACK_LINES, TRANSCRIPTION,
};
use bytes::Bytes;
use relay_core::fanout::Fanout;
use relay_core::{Health, HealthState, Host};
use serde_json::{json, Value};
use tokio::sync::broadcast;

use crate::access::{self, Access};
use crate::alerts::{self, Alert, Found, Rule, Tracker, MAX_HITS};
use crate::feed::{LiveFrame, QUEUE};
use crate::follow::Follower;
use crate::heard::{Heard, Tape};
use crate::outward::{self, Action, Guard};
use crate::ring::{Catchup, Ring};
use crate::roster::{NotTaken, Roster};
use crate::settings::{self, LaneSettings, FIRST_ID, MAX_TALK_LANES};
use crate::speakers::{self, Speakers};
use crate::voice::{self, Model};
use crate::KEY;

/// How much new speech a speaker needs before a print is made from it: to look for a match for a name not yet given, to make the first print of a speaker just
/// named, and to refine the print of one already named (rarely, so one bad stretch cannot move it far).
const SPEECH_TO_MATCH: f64 = 3.0;
const SPEECH_TO_LEARN: f64 = voice::MIN_SECONDS;
const SPEECH_TO_REFINE: f64 = 8.0;
/// The file the operator installs for voice matching, in the module's folder.
pub const MODEL_FILE: &str = "voice/model.onnx";

/// The most a line's first words trail the speech itself, in seconds.
const HEARD_LAG_S: f64 = 3.0;

pub const MAX_LINES: usize = 200;
pub const MAX_LINE_CHARS: usize = 2000;

pub const CAPTURE_SENTENCE: &str = "The talkback lane could not be opened. Check the audio bus is on and a mic is patched to it.";

/// The fixed sentence for each way a start is refused, by key (`START_MESSAGES`: the captions' own, then Talkback's).
pub fn start_message(key: &str) -> Option<&'static str> {
    Some(match key {
        "rehearsal" => "Rehearsal mode: capture is disabled so nothing is billed. The viewer pages are showing canned captions. Restart Relay without RELAY_DEMO=1 to go live.",
        "no_key" => "No OpenAI API key set. Add one in the admin panel.",
        "no_vercel_key" => "No Vercel AI Gateway API key set. Add one in the admin panel, or pick OpenAI to transcribe.",
        "no_openrouter_key" => "No OpenRouter API key set. Add one in the admin panel, or pick another way to transcribe.",
        "no_elevenlabs_key" => "No ElevenLabs API key set. Add one in the admin panel, or pick another way to transcribe.",
        "no_translation_key" => "Captions are running, but translating them needs a Vercel AI Gateway, OpenRouter or OpenAI key. Add one in the admin panel.",
        "no_backend_key" => "The transcription backend needs a key that is not set. Add it in the admin panel.",
        "no_lane" => "Pick the audio bus lane that carries the talkback mic.",
        "no_loop" => "Talkback is not running yet. Try again in a moment.",
        "too_many" => "That is as many talkback lanes as may listen at once. Stop one first.",
        "lane_taken" => "Another talkback lane is already listening to that audio bus lane. Confirm that they may share it, or pick another lane.",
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

/// The text an alert fired in.
struct Said<'a> {
    lane_name: &'a str,
    line: &'a str,
    from: f64,
    ts: f64,
    /// Still being said.
    partial: bool,
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn round(x: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (x * k).round() / k
}

/// A hit just kept: the event that says so, and the action its alert carries.
struct Fired {
    hit: Value,
    action: Option<Action>,
}

/// What every lane shares.
pub(crate) struct Shared {
    pub(crate) host: Host,
    /// What starting and stopping with the schedule has done and shows (#841).
    pub(crate) follower: Follower,
    /// Names this run of the server: line ids restart from 1 with it, so a client that kept ids from another epoch must start over.
    epoch: String,
    listeners: Mutex<Vec<(u64, Listener)>>,
    /// The open feeds of each lane, by lane id: an event is written out once for all of them.
    readers: Mutex<HashMap<String, broadcast::Sender<Arc<LiveFrame>>>>,
    next_listener: AtomicU64,
    next_gen: AtomicU64,
    next_hit: AtomicU64,
    /// Those told each shared hit (`talkback.hits`).
    hit_listeners: Mutex<Vec<(u64, Listener)>>,
    /// What has gone out to the rest of Relay lately (#840).
    guard: Mutex<Guard>,
    /// Where an alert's action runs: text arrives on threads of its own.
    runtime: Mutex<Option<tokio::runtime::Handle>>,
    bound: AtomicBool,
    /// Every lane there is, so one can see the others (the cap on sessions, a bus lane in use) without owning them.
    peers: Mutex<Vec<Weak<Lane>>>,
    /// One start or restart's checks and open at a time, so two lanes cannot both pass a check that only one of them may.
    gate: tokio::sync::Mutex<()>,
    /// Seconds sent and cost of lanes taken out of the settings, so deleting a lane does not lower what the operator is billed.
    retired: Mutex<(f64, f64)>,
    /// The saved names and voice prints (#96): one for every lane, since a person can be on several.
    roster: Mutex<Roster>,
    /// Whether the operator has voice matching on.
    fingerprint: AtomicBool,
    /// The speaker model, once it has been read.
    model: Mutex<Slot>,
}

/// The speaker model: not read yet, read, or why it could not be.
enum Slot {
    Unread,
    Ready(Arc<Model>),
    Failed(String),
}

impl Shared {
    fn folder(&self) -> PathBuf {
        self.roster.lock().unwrap_or_else(PoisonError::into_inner).folder().to_path_buf()
    }

    fn roster(&self) -> MutexGuard<'_, Roster> {
        self.roster.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn model_path(&self) -> PathBuf {
        self.folder().join(MODEL_FILE)
    }

    /// Whether audio is to be kept and compared: the operator turned voice matching on and a model is installed.
    fn voice_wanted(&self) -> bool {
        self.fingerprint.load(Ordering::SeqCst) && self.model_path().is_file()
    }

    /// The model, read the first time it is asked for (this takes about a second, so only a worker thread asks).
    fn model(&self) -> Option<Arc<Model>> {
        let mut slot = self.model.lock().unwrap_or_else(PoisonError::into_inner);
        if let Slot::Unread = *slot {
            *slot = match Model::load(&self.model_path()) {
                Ok(m) => Slot::Ready(Arc::new(m)),
                Err(e) => Slot::Failed(e),
            };
        }
        match &*slot {
            Slot::Ready(m) => Some(Arc::clone(m)),
            _ => None,
        }
    }

    /// `(state, sentence)`: `ready`, `installed` (there, not read yet), `missing` or `failed`.
    fn model_state(&self) -> (&'static str, String) {
        // The lock is held for as long as a load takes; the status, made every second, does not wait for that.
        let slot = match self.model.try_lock() {
            Ok(slot) => slot,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return ("installed", "The voice model is being loaded.".to_owned()),
        };
        match &*slot {
            Slot::Ready(_) => ("ready", "The voice model is loaded.".to_owned()),
            Slot::Failed(e) => ("failed", e.clone()),
            Slot::Unread if self.model_path().is_file() => ("installed", "The voice model is installed.".to_owned()),
            Slot::Unread => ("missing", format!("No voice model is installed. Put the model file at {}.", self.model_path().display())),
        }
    }
}

impl Shared {
    fn cap(&self) -> Option<Arc<TranscriptionCap>> {
        self.host.using::<TranscriptionCap>(TRANSCRIPTION)
    }

    fn entries(&self) -> Vec<LaneSettings> {
        settings::lanes(&self.host.settings(KEY).unwrap_or_default())
    }

    fn peers(&self) -> Vec<Arc<Lane>> {
        self.peers.lock().unwrap_or_else(PoisonError::into_inner).iter().filter_map(Weak::upgrade).collect()
    }

    fn tell(&self, event: &Value) {
        call(&self.listeners, event);
        self.to_readers(event);
    }

    fn to_readers(&self, event: &Value) {
        let Some(lane) = event["lane_id"].as_str() else { return };
        if !matches!(event["type"].as_str(), Some("line" | "delta" | "label" | "speakers")) {
            return;
        }
        let mut readers = self.readers.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tx) = readers.get(lane) {
            if tx.receiver_count() == 0 {
                readers.remove(lane);
            } else {
                // One that falls behind finds out itself and is let go.
                tx.send(Arc::new(LiveFrame::new(event, &self.epoch))).ok();
            }
        }
    }

    fn guard(&self) -> MutexGuard<'_, Guard> {
        self.guard.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Say that alerts fired: to Talkback's own listeners, to the rest of Relay where the alert is shared, and by running its action. No lock of Talkback's
    /// is held here, so a listener may read from it.
    fn publish(&self, fired: Vec<Fired>) {
        for Fired { hit, action } in fired {
            self.tell(&hit);
            if !self.bound.load(Ordering::SeqCst) {
                continue;
            }
            if hit["shared"] == json!(true) {
                let out = outward::payload(&hit);
                let said = out.to_string();
                if catch_unwind(AssertUnwindSafe(|| self.host.announce(TALKBACK_HIT, &said))).is_err() {
                    tracing::error!("talkback: a listener for keyword hits failed");
                }
                call(&self.hit_listeners, &out);
                let cue = crate::cues::heard(&out).to_string();
                if catch_unwind(AssertUnwindSafe(|| self.host.announce(CUE_HEARD, &cue))).is_err() {
                    tracing::error!("talkback: a listener for cues failed");
                }
            }
            if let Some(action) = action {
                self.act(action, &hit);
            }
        }
    }

    /// Run an alert's action, once in a while at most, and write down what it did. The words that were said are not written down.
    fn act(&self, action: Action, hit: &Value) {
        let id = hit["alert_id"].as_str().unwrap_or_default().to_owned();
        if !self.guard().may_act(&id, now()) {
            return;
        }
        let Some(runtime) = self.runtime.lock().unwrap_or_else(PoisonError::into_inner).clone() else { return };
        let host = self.host.clone();
        let about = format!("{} on {}", hit["alert"].as_str().unwrap_or_default(), hit["lane_name"].as_str().unwrap_or_default());
        runtime.spawn(async move {
            let done = action.run(&host, "Talkback").await;
            host.record("talkback.alert_action", &format!("Keyword alert {about}: {done}"), &id).await;
        });
    }
}

fn call(listeners: &Mutex<Vec<(u64, Listener)>>, event: &Value) {
    let ears: Vec<Listener> = listeners.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(_, f)| Arc::clone(f)).collect();
    for f in ears {
        // A listener's fault never stops a session.
        if catch_unwind(AssertUnwindSafe(|| f(event))).is_err() {
            tracing::error!("talkback listener failed");
        }
    }
}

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
    /// When the line being said began (its first words), so the turn it was said in can be found.
    line_from: Option<f64>,
    /// When the last line was done.
    last_line: Option<f64>,
    lines: Ring,
    /// Who the session says is speaking. A new session starts with nobody: its ids mean its own voices.
    speakers: Speakers,
    /// What the lane just heard and what each speaker has said, while voice matching is on (#96). Memory only; empty when it is off.
    /// A lock of its own, shared with [`Lane`], so keeping audio never waits for the rest of the state.
    tape: Arc<Mutex<Tape>>,
    heard: Heard,
    /// A saved person a new speaker sounds like, by speaker id: `(name, how alike)`. Only ever a suggestion: the operator accepts or rejects it.
    suggestions: BTreeMap<String, (String, f32)>,
    /// Names the operator turned down for a speaker this session; not suggested for that speaker again.
    rejected: BTreeMap<String, Vec<String>>,
    /// Named speakers whose voice has been learned this session, so refining it waits for more speech.
    learned: BTreeSet<String>,
    /// What keyword alerts (#839) have fired in the line being said, and the newest hits, oldest first.
    tracker: Tracker,
    hits: VecDeque<Value>,
    /// The hits of the line being said, to be given its finished words.
    open_hits: Vec<u64>,
    /// Goes up with every piece of text, so a match waiting for its last word knows whether more came.
    tick: u64,
    /// Which session's text is kept: a restart opens the new session before closing the old one, and the old one's late words are dropped.
    /// Shared with [`Lane`], to be read without the state.
    gen: Arc<AtomicU64>,
}

/// Put who said a line on it: `speaker`, `name` (`null` when none was given) and `confidence`. Whether anything changed.
fn label(line: &mut Value, who: Option<(String, f64)>, speakers: &Speakers) -> bool {
    let Some((id, confidence)) = who else { return false };
    let name = speakers.name_of(&id);
    let name = if name.is_empty() { Value::Null } else { json!(name) };
    if line["speaker"] == json!(id) && line["name"] == name && line["confidence"] == json!(confidence) {
        return false;
    }
    line["speaker"] = json!(id);
    line["name"] = name;
    line["confidence"] = json!(confidence);
    true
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
            line_from: None,
            last_line: None,
            lines: Ring::new(MAX_LINES),
            speakers: Speakers::default(),
            tape: Arc::default(),
            heard: Heard::default(),
            suggestions: BTreeMap::new(),
            rejected: BTreeMap::new(),
            learned: BTreeSet::new(),
            tracker: Tracker::default(),
            hits: VecDeque::new(),
            open_hits: Vec::new(),
            tick: 0,
            gen: Arc::default(),
        }
    }

    /// A new session's speakers are its own voices: nobody, and nothing heard, carries over.
    fn new_session(&mut self) {
        self.speakers = Speakers::default();
        self.forget_voices();
        self.tracker.reset();
        self.open_hits.clear();
        self.tick += 1;
    }

    /// Drop everything kept of the sound of voices: the tape, the speech and the suggestions made from it.
    fn forget_voices(&mut self) {
        self.tape.lock().unwrap_or_else(PoisonError::into_inner).clear();
        self.heard.clear();
        self.suggestions.clear();
        self.rejected.clear();
        self.learned.clear();
    }
}

/// Change who said what, in the kept lines and in the alert hits taken from them. The lines that changed.
fn amend(lines: &mut Ring, hits: &mut VecDeque<Value>, mut f: impl FnMut(&mut Value) -> bool) -> Vec<Value> {
    for hit in hits.iter_mut() {
        f(hit);
    }
    lines.amend(f)
}

/// One Talkback lane: a session, its text and its cost, apart from every other lane's.
pub struct Lane {
    id: String,
    shared: Arc<Shared>,
    state: Mutex<State>,
    /// The state's tape and generation, reached without the state's lock: audio arrives on a real-time path.
    tape: Arc<Mutex<Tape>>,
    gen: Arc<AtomicU64>,
    /// One start, stop or restart of this lane at a time.
    op: tokio::sync::Mutex<()>,
}

impl Lane {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// The lane as saved now (a lane taken out of the settings reads as an unset one until it is removed).
    pub fn entry(&self) -> LaneSettings {
        self.shared.entries().into_iter().find(|l| l.id == self.id).unwrap_or_else(|| LaneSettings::blank(&self.id, &self.id))
    }

    pub fn name(&self) -> String {
        self.entry().name
    }

    /// The session's name in the logs: the old one-lane name for the lane an older config became.
    fn session_name(&self) -> String {
        if self.id == FIRST_ID { "talkback".to_owned() } else { format!("talkback-{}", self.id) }
    }

    /// The three keys a one-lane page read.
    pub fn settings(&self) -> Value {
        self.entry().legacy()
    }

    // -- text -----------------------------------------------------------------------------------------------------
    /// The newest `limit` lines, oldest first.
    pub fn recent(&self, limit: usize) -> Vec<Value> {
        self.lock().lines.recent(limit)
    }

    /// The id of the newest line said so far (0 before the first).
    pub fn last_seq(&self) -> u64 {
        self.lock().lines.last()
    }

    /// Names this run of the server; see [`Catchup`] and the contract in `docs/rust-server.md`.
    pub fn epoch(&self) -> String {
        self.shared.epoch.clone()
    }

    /// What a client missed: the lines after id `since`, each once, in order. `epoch` is the one the client last saw, if it kept it; a different one means
    /// the server restarted and the client starts over (`reset`). `lost` counts lines that left the ring before the client asked.
    pub fn since(&self, since: u64, epoch: Option<&str>) -> Catchup {
        self.lock().lines.since(since, epoch.is_some_and(|e| e != self.shared.epoch))
    }

    /// An event of this lane's, with who said it.
    fn event(&self, kind: &str) -> Value {
        json!({"type": kind, "lane_id": self.id, "lane_name": self.name()})
    }

    /// The keyword alerts this lane listens for. Nothing, and no matching work, while none is set up.
    fn rules(&self) -> Vec<Rule> {
        let saved = self.shared.host.settings(KEY).unwrap_or_default();
        alerts::rules(&settings::alerts(&saved), &self.id)
    }

    /// Keep a hit for each alert that fired, taken from `said`, and give the events that say so.
    fn record(&self, st: &mut State, found: Vec<Found>, said: &Said<'_>) -> Vec<Fired> {
        let mut events = Vec::new();
        for f in found {
            // Relay's own words do not set an alert off (the loop guard).
            if self.shared.guard().is_own(&f.matched, now()) {
                continue;
            }
            let shared = f.share && self.shared.guard().may_send(now());
            let id = self.shared.next_hit.fetch_add(1, Ordering::SeqCst);
            let mut hit = json!({
                "id": id, "alert_id": f.alert_id, "alert": f.alert, "lane_id": self.id, "lane_name": said.lane_name, "matched": f.matched, "line": said.line,
                "partial": said.partial, "at": now(), "from": said.from, "ts": said.ts, "speaker": null, "name": null, "confidence": null,
                "shared": shared,
            });
            let who = st.speakers.who(said.from, said.ts);
            label(&mut hit, who, &st.speakers);
            if said.partial {
                st.open_hits.push(id);
            }
            if st.hits.len() == MAX_HITS {
                st.hits.pop_front();
            }
            st.hits.push_back(hit.clone());
            hit["type"] = json!("alert");
            events.push(Fired { hit, action: f.action });
        }
        events
    }

    /// The newest alert hits of this lane, oldest first.
    pub fn hits(&self) -> Vec<Value> {
        self.lock().hits.iter().cloned().collect()
    }

    fn on_delta(self: &Arc<Self>, text: &str) {
        let rules = self.rules();
        let mut event = self.event("delta");
        let name = event["lane_name"].as_str().unwrap_or_default().to_owned();
        let (partial, hits, wait) = {
            let mut st = self.lock();
            let from = *st.line_from.get_or_insert_with(now);
            st.tick += 1;
            let all: Vec<char> = st.partial.chars().chain(text.chars()).collect();
            let kept: String = all[all.len().saturating_sub(MAX_LINE_CHARS)..].iter().collect();
            if all.len() > MAX_LINE_CHARS && !rules.is_empty() {
                st.tracker.cut(&rules, &all.iter().collect::<String>(), &kept);
            }
            st.partial.clone_from(&kept);
            let (found, waiting) = st.tracker.partial(&rules, &kept, false, now());
            let hits = self.record(&mut st, found, &Said { lane_name: &name, line: &kept, from, ts: now(), partial: true });
            let wait = waiting.then_some((st.gen.load(Ordering::SeqCst), st.tick));
            (kept, hits, wait)
        };
        let marks = alerts::marks(&rules, &partial);
        if !marks.is_empty() {
            event["marks"] = json!(marks);
        }
        event["text"] = json!(partial);
        self.shared.tell(&event);
        self.shared.publish(hits);
        if let Some((gen, tick)) = wait {
            self.settle(gen, tick);
        }
    }

    /// A match ends the text so far. If nothing follows it for a moment, its last word was whole: fire it.
    fn settle(self: &Arc<Self>, gen: u64, tick: u64) {
        let me = Arc::downgrade(self);
        let spawned = std::thread::Builder::new().name("talkback-alert".to_owned()).spawn(move || {
            std::thread::sleep(alerts::SETTLE);
            let Some(lane) = me.upgrade() else { return };
            let (rules, name) = (lane.rules(), lane.name());
            let hits = {
                let mut st = lane.lock();
                if st.gen.load(Ordering::SeqCst) != gen || st.tick != tick {
                    return;
                }
                let (partial, from) = (st.partial.clone(), st.line_from.unwrap_or_else(now));
                let (found, _) = st.tracker.partial(&rules, &partial, true, now());
                lane.record(&mut st, found, &Said { lane_name: &name, line: &partial, from, ts: now(), partial: true })
            };
            lane.shared.publish(hits);
        });
        if spawned.is_err() {
            tracing::error!("talkback: an alert could not be checked");
        }
    }

    fn on_final(&self, text: &str) {
        let text: String = text.trim().chars().take(MAX_LINE_CHARS).collect();
        let rules = self.rules();
        let mut event = self.event("line");
        let name = event["lane_name"].as_str().unwrap_or_default().to_owned();
        let done = {
            let mut st = self.lock();
            let st = &mut *st;
            let partial = std::mem::take(&mut st.partial);
            st.tick += 1;
            let ts = now();
            let heard = st.line_from.take().unwrap_or(ts).min(ts);
            // The words were being said before they came back, though not before the last line was done. A turn is matched to this span.
            let from = st.last_line.replace(ts).map_or(heard, |done| (heard - HEARD_LAG_S).max(done).min(heard));
            if text.is_empty() {
                st.tracker.reset();
                st.open_hits.clear();
                Err(!partial.is_empty())
            } else {
                // A turn that ended before the line did already says who spoke it; otherwise the label comes with the turn (`on_turn`).
                let mut extra = json!({"lane_id": event["lane_id"], "lane_name": event["lane_name"], "from": from, "speaker": null, "name": null, "confidence": null});
                let marks = alerts::marks(&rules, &text);
                if !marks.is_empty() {
                    extra["marks"] = json!(marks);
                }
                let who = st.speakers.who(from, ts);
                label(&mut extra, who, &st.speakers);
                let line = st.lines.push_with(ts, &text, &extra);
                // A hit that fired as the words were spoken takes the finished line, unless the engine corrected the words away: then it keeps what was heard.
                let open = std::mem::take(&mut st.open_hits);
                for hit in st.hits.iter_mut().filter(|h| h["id"].as_u64().is_some_and(|id| open.contains(&id))) {
                    if hit["matched"].as_str().is_some_and(|m| alerts::contains(&text, m)) {
                        hit["line"] = json!(text);
                        hit["from"] = json!(from);
                        hit["ts"] = json!(ts);
                        let who = st.speakers.who(from, ts);
                        label(hit, who, &st.speakers);
                    }
                }
                let found = st.tracker.finish(&rules, &text, &partial, ts);
                Ok((line, self.record(st, found, &Said { lane_name: &name, line: &text, from, ts, partial: false })))
            }
        };
        let (line, hits) = match done {
            Ok(done) => done,
            Err(unsaid) => {
                if unsaid {
                    self.unsay();
                }
                return;
            }
        };
        event["epoch"] = json!(self.shared.epoch);
        if let (Some(e), Some(l)) = (event.as_object_mut(), line.as_object()) {
            e.extend(l.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        self.shared.tell(&event);
        self.shared.publish(hits);
    }

    /// Tell readers to take down the words of a line that will not be finished (#877): a `delta` with no text.
    fn unsay(&self) {
        let mut event = self.event("delta");
        event["text"] = json!("");
        self.shared.tell(&event);
    }

    /// A line somebody said into a panel (#827), labelled with the panel's name. It does not touch the lane's own
    /// session, so it lands whether or not the lane is listening; alerts see it as they see any line.
    pub fn panel_line(&self, who: &str, text: &str) {
        let text: String = text.trim().chars().take(MAX_LINE_CHARS).collect();
        if text.is_empty() {
            return;
        }
        let rules = self.rules();
        let mut event = self.event("line");
        let name = event["lane_name"].as_str().unwrap_or_default().to_owned();
        let ts = now();
        let mut extra = json!({"lane_id": event["lane_id"], "lane_name": event["lane_name"], "from": ts, "speaker": "panel", "name": who, "confidence": null});
        let marks = alerts::marks(&rules, &text);
        if !marks.is_empty() {
            extra["marks"] = json!(marks);
        }
        let (line, hits) = {
            let mut st = self.lock();
            let line = st.lines.push_with(ts, &text, &extra);
            let found = st.tracker.aside(&rules, &text, ts);
            let hits = self.record(&mut st, found, &Said { lane_name: &name, line: &text, from: ts, ts, partial: false });
            (line, hits)
        };
        event["epoch"] = json!(self.shared.epoch);
        if let (Some(e), Some(l)) = (event.as_object_mut(), line.as_object()) {
            e.extend(l.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        self.shared.tell(&event);
        self.shared.publish(hits);
    }

    /// Nothing more is coming of the line being said, because its session ended. A match that was waiting for its last word fires now.
    fn drop_partial(&self) {
        let (rules, name) = (self.rules(), self.name());
        let hits = {
            let mut st = self.lock();
            let partial = std::mem::take(&mut st.partial);
            if partial.is_empty() {
                return;
            }
            st.tick += 1;
            let from = st.line_from.take().unwrap_or_else(now);
            let (found, _) = st.tracker.partial(&rules, &partial, true, now());
            let hits = self.record(&mut st, found, &Said { lane_name: &name, line: &partial, from, ts: now(), partial: true });
            st.tracker.reset();
            st.open_hits.clear();
            hits
        };
        self.unsay();
        self.shared.publish(hits);
    }

    /// A speaker turn ended: remember who spoke, and label the lines said in it. Viewers saw the words first; they hear the name now (`label`).
    fn on_turn(self: &Arc<Self>, turn: &Turn) {
        let (grew, changed, roster) = {
            let mut st = self.lock();
            let before = st.speakers.len();
            if !st.speakers.note(turn) {
                return;
            }
            let st = &mut *st;
            let changed = amend(&mut st.lines, &mut st.hits, |l| {
                let (from, to) = (l["from"].as_f64().unwrap_or(0.0), l["ts"].as_f64().unwrap_or(0.0));
                label(l, st.speakers.who(from, to), &st.speakers)
            });
            (st.speakers.len() != before, changed, st.speakers.view())
        };
        if grew {
            self.shared.tell(&self.speakers_event(roster, None));
        }
        for l in changed {
            let mut event = self.event("label");
            event["epoch"] = json!(self.shared.epoch);
            for k in ["id", "seq", "speaker", "name", "confidence"] {
                event[k] = l[k].clone();
            }
            self.shared.tell(&event);
        }
        self.listen_to(turn);
    }

    /// The backend heard two speakers as one. An operator may have merged either already, so both are looked up first.
    fn on_merge(&self, from: &str, into: &str) {
        let (from, into) = {
            let st = self.lock();
            (st.speakers.resolve(from), st.speakers.resolve(into))
        };
        // Refused only when they are one already, or one did not fit in the roster: nothing to change either way.
        let _ = self.merge_speakers(&from, &into);
    }

    // -- voices (#96)---------------------------------------------------------------------------------------------
    /// A turn ended: keep what was said in it as the speaker's speech, and make a print from it when there is enough. Does nothing while voice matching is off.
    fn listen_to(self: &Arc<Self>, turn: &Turn) {
        if !self.shared.voice_wanted() {
            return;
        }
        let Some(id) = speakers::clean_id(&turn.speaker) else { return };
        let job = {
            let mut st = self.lock();
            let id = st.speakers.resolve(&id);
            if !st.speakers.knows(&id) {
                return;
            }
            let speech = st.tape.lock().unwrap_or_else(PoisonError::into_inner).between(turn.start, turn.end);
            st.heard.add(&id, &speech);
            self.next_print(&mut st, &id).map(|s| (id, s))
        };
        if let Some((id, speech)) = job {
            self.make_print(id, speech);
        }
    }

    /// The speech to make `id`'s next print from, if one is due.
    fn next_print(&self, st: &mut State, id: &str) -> Option<Vec<f32>> {
        let named = !st.speakers.name_of(id).is_empty();
        let seconds = if !named {
            if st.suggestions.contains_key(id) {
                return None; // already has a name to offer; the operator decides
            }
            SPEECH_TO_MATCH
        } else if st.learned.contains(id) {
            SPEECH_TO_REFINE
        } else {
            SPEECH_TO_LEARN
        };
        let speech = st.heard.take(id, seconds)?;
        if named {
            st.learned.insert(id.to_owned());
        }
        Some(speech)
    }

    /// Make a print from `speech` on a thread of its own (about a quarter second of work), and act on it when it is made.
    fn make_print(self: &Arc<Self>, id: String, speech: Vec<f32>) {
        let me = Arc::downgrade(self);
        let mine = id.clone();
        let spawned = std::thread::Builder::new().name("talkback-voice".to_owned()).spawn(move || {
            let Some(lane) = me.upgrade() else { return };
            let voice = lane.shared.model().and_then(|m| catch_unwind(AssertUnwindSafe(|| m.embed(&speech))).ok().flatten());
            lane.print_made(&mine, voice);
        });
        if spawned.is_err() {
            self.lock().heard.done(&id);
        }
    }

    /// A print was made for `id` (or could not be). A named speaker's refines their saved voice; an unnamed one's is looked for among the saved ones and, if
    /// it is close to exactly one, that person is suggested. Nothing is saved for a speaker who has no name.
    fn print_made(&self, id: &str, voice: Option<Vec<f32>>) {
        let name = {
            let mut st = self.lock();
            st.heard.done(id);
            if !self.shared.fingerprint.load(Ordering::SeqCst) || !st.speakers.knows(id) {
                return;
            }
            st.speakers.name_of(id).to_owned()
        };
        let Some(voice) = voice else { return };
        if !name.is_empty() {
            self.shared.roster().learn(&name, &voice);
            return;
        }
        let rejected = self.lock().rejected.get(id).cloned().unwrap_or_default();
        let found = voice::best(&voice, self.shared.roster().voices(), &rejected);
        if let Some((who, score)) = found {
            let mut st = self.lock();
            if st.speakers.knows(id) && st.speakers.name_of(id).is_empty() {
                st.suggestions.insert(id.to_owned(), (who, score));
            }
        }
    }

    /// Whom each speaker sounds like, as the operator is shown it: `[{"speaker", "name", "score"}]`.
    pub fn suggestions(&self) -> Vec<Value> {
        self.lock().suggestions.iter().map(|(s, (n, score))| json!({"speaker": s, "name": n, "score": (f64::from(*score) * 100.0).round() / 100.0})).collect()
    }

    /// The operator took (`accept`) or turned down the name suggested for `id`. Taking it names the speaker; turning it down means it is not suggested for them
    /// again this session. `Unknown` when nothing was suggested.
    pub fn answer_suggestion(self: &Arc<Self>, id: &str, accept: bool) -> Result<Vec<Value>, speakers::Refused> {
        let (name, _) = self.lock().suggestions.get(id).cloned().ok_or(speakers::Refused::Unknown)?;
        if accept {
            return self.rename_speaker(id, &name);
        }
        let mut st = self.lock();
        st.suggestions.remove(id);
        st.rejected.entry(id.to_owned()).or_default().push(name);
        Ok(st.speakers.view())
    }

    /// Name the speakers who have no name the way the last session on this audio input named them (`Speaker 1` was Dana, `Speaker 2` was Sam). How many were named.
    pub fn apply_last(self: &Arc<Self>) -> usize {
        let input = self.lock().lane;
        let rows = self.shared.roster().last(input);
        let mut done = 0;
        for (id, name) in rows {
            let free = {
                let st = self.lock();
                st.speakers.knows(&id) && st.speakers.name_of(&id).is_empty()
            };
            if free && self.rename_speaker(&id, &name).is_ok() {
                done += 1;
            }
        }
        done
    }

    /// Take `name` off every speaker who has it (the person was forgotten): their lines are unnamed too, and viewers are told. Whether any had it.
    fn unname(&self, name: Option<&str>) -> bool {
        let (roster, changed) = {
            let mut st = self.lock();
            let st = &mut *st;
            let ids = match name {
                Some(n) => st.speakers.called(n),
                None => st.speakers.named(),
            };
            for id in &ids {
                let _ = st.speakers.rename(id, "");
                amend(&mut st.lines, &mut st.hits, |l| {
                    let mine = l["speaker"] == json!(id);
                    if mine {
                        l["name"] = Value::Null;
                    }
                    mine
                });
                st.learned.remove(id);
            }
            st.suggestions.retain(|_, (n, _)| name.is_some_and(|f| !relay_core::text::same_name(n, f)));
            (st.speakers.view(), !ids.is_empty())
        };
        if changed {
            self.shared.tell(&self.speakers_event(roster, None));
        }
        changed
    }

    /// Everyone here called `from` is now called `to`: their lines too, and viewers are told.
    fn recall(&self, from: &str, to: &str) {
        let (roster, changed) = {
            let mut st = self.lock();
            let st = &mut *st;
            let ids = st.speakers.called(from);
            for id in &ids {
                if st.speakers.rename(id, to).is_ok() {
                    amend(&mut st.lines, &mut st.hits, |l| {
                        let mine = l["speaker"] == json!(id);
                        if mine {
                            l["name"] = json!(to);
                        }
                        mine
                    });
                }
            }
            for (suggested, _) in st.suggestions.values_mut() {
                if relay_core::text::same_name(suggested, from) {
                    to.clone_into(suggested);
                }
            }
            (st.speakers.view(), !ids.is_empty())
        };
        if changed {
            self.shared.tell(&self.speakers_event(roster, None));
        }
    }

    /// `{"type": "speakers", "speakers": [{"id", "name"}], "merged"?: {"from", "into"}}`: who is speaking now and what they are called. Sent when a speaker
    /// first speaks, is renamed or is merged into another, so a viewer can relabel the lines it already has.
    fn speakers_event(&self, roster: Vec<Value>, merged: Option<(&str, &str)>) -> Value {
        let mut event = self.event("speakers");
        event["epoch"] = json!(self.shared.epoch);
        event["speakers"] = json!(roster);
        if let Some((from, into)) = merged {
            event["merged"] = json!({"from": from, "into": into});
        }
        event
    }

    /// Who is speaking on this lane and what they are called (`[{"id", "name"}]`).
    pub fn speakers(&self) -> Vec<Value> {
        self.lock().speakers.view()
    }

    /// The `speakers` message a viewer is given on connecting.
    pub fn speakers_message(&self) -> Value {
        self.speakers_event(self.speakers(), None)
    }

    /// Give speaker `id` a name (`""` takes it away). The lines already said take it too, and viewers are told.
    ///
    /// The name goes in the roster, which is saved and shared by every lane: a person who is there already (the same name by `same_name`) is that person, in
    /// the spelling the roster has. With voice matching on, the voice of a speaker just named is learned.
    pub fn rename_speaker(self: &Arc<Self>, id: &str, name: &str) -> Result<Vec<Value>, speakers::Refused> {
        if !self.lock().speakers.knows(id) {
            return Err(speakers::Refused::Unknown);
        }
        let named = speakers::clean_name(name);
        let named = if named.is_empty() {
            named
        } else {
            self.shared.roster().add(&named).map_err(|e| match e {
                NotTaken::Full => speakers::Refused::Full,
                NotTaken::Empty => speakers::Refused::Unknown,
            })?
        };
        let (roster, job, mapped) = {
            let mut st = self.lock();
            let st = &mut *st;
            let kept = st.speakers.rename(id, &named)?;
            st.suggestions.remove(id);
            let name = if kept.is_empty() { Value::Null } else { json!(kept) };
            amend(&mut st.lines, &mut st.hits, |l| {
                let mine = l["speaker"] == json!(id);
                if mine {
                    l["name"] = name.clone();
                }
                mine
            });
            let job = if kept.is_empty() { None } else { self.next_print(st, id) };
            (st.speakers.view(), job, (st.lane, kept))
        };
        // Written with the lane's lock let go: saving flushes two files, and the lane's words wait on that lock.
        if !mapped.1.is_empty() {
            self.shared.roster().remember(mapped.0, id, &mapped.1);
        }
        self.shared.tell(&self.speakers_event(roster.clone(), None));
        if let Some(speech) = job {
            self.make_print(id.to_owned(), speech);
        }
        Ok(roster)
    }

    /// Fold speaker `from` into `into`: the lines `from` said become `into`'s and viewers are told. What was heard of `from` counts as `into`'s.
    pub fn merge_speakers(&self, from: &str, into: &str) -> Result<Vec<Value>, speakers::Refused> {
        let roster = {
            let mut st = self.lock();
            let st = &mut *st;
            st.speakers.merge(from, into)?;
            st.heard.merge(from, into);
            st.suggestions.remove(from);
            if let Some(turned) = st.rejected.remove(from) {
                st.rejected.entry(into.to_owned()).or_default().extend(turned);
            }
            st.learned.remove(from);
            let name = st.speakers.name_of(into);
            let name = if name.is_empty() { Value::Null } else { json!(name) };
            amend(&mut st.lines, &mut st.hits, |l| {
                let mine = l["speaker"] == json!(from);
                if mine {
                    l["speaker"] = json!(into);
                    l["name"] = name.clone();
                }
                mine
            });
            st.speakers.view()
        };
        self.shared.tell(&self.speakers_event(roster.clone(), Some((from, into))));
        Ok(roster)
    }

    // -- control --------------------------------------------------------------------------------------------------
    /// What a start would run on, or [`Refused`]: the lane, the sentence for the backend, the language.
    fn plan(&self, cap: &TranscriptionCap) -> Result<(usize, Value, String), Refused> {
        let mine = self.entry();
        if mine.lane == 0 {
            return Err(Refused::of("no_lane"));
        }
        let planned = cap.0.plan(&mine.backend, &mine.source_language).map_err(Refused::from)?;
        Ok((usize::try_from(mine.lane).unwrap_or(0), planned, mine.source_language))
    }

    /// The rules that look across lanes: no more sessions at once than the seam allows (a start only), and no bus lane another lane is listening to unless
    /// both lanes say they may share it.
    fn guard(&self, cap: &TranscriptionCap, starting: bool) -> Result<(), Refused> {
        let mine = self.entry();
        let others: Vec<Arc<Lane>> = self.shared.peers().into_iter().filter(|l| l.id != self.id && l.running()).collect();
        if starting && others.len() >= cap.0.max_sessions() {
            return Err(Refused::of("too_many"));
        }
        for other in others {
            let theirs = other.entry();
            if theirs.lane == mine.lane && !(mine.shared_ok && theirs.shared_ok) {
                return Err(Refused::of("lane_taken"));
            }
        }
        Ok(())
    }

    pub async fn start(self: &Arc<Self>) -> Result<Value, Refused> {
        let Some(cap) = self.shared.cap().filter(|_| self.shared.bound.load(Ordering::SeqCst)) else {
            // Rehearsal opens no billed session, and talkback is a billed one: it refuses like the main engine, but a module with no engine behind it just is not ready.
            return Err(Refused::of("no_loop"));
        };
        // Rehearsal opens no billed session, and talkback is a billed session: refuse like the main engine.
        if cap.0.demo() {
            self.lock().last_error = None;
            return Err(Refused::of("rehearsal"));
        }
        let _gate = self.shared.gate.lock().await;
        let _op = self.op.lock().await;
        let (lane, _planned, language) = match self.plan(&cap).and_then(|p| self.guard(&cap, true).map(|()| p)) {
            Ok(p) => p,
            Err(e) => {
                self.lock().last_error = Some(e.message.clone());
                return Err(e);
            }
        };
        self.stop_session().await;
        self.drop_partial();
        let gen = self.shared.next_gen.fetch_add(1, Ordering::SeqCst);
        // Text from here on is this session's; anything an older one still says is dropped.
        self.gen.store(gen, Ordering::SeqCst);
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
                st.line_from = None;
                // A new session's speaker ids are its own voices: nobody carries over (lines already said keep the name they had).
                st.new_session();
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
        let (d, t, g, a, f) = (Weak::clone(&me), Weak::clone(&me), Weak::clone(&me), Weak::clone(&me), me);
        let request = SessionRequest {
            name: self.session_name(),
            lane,
            backend: self.entry().backend,
            language: language.to_owned(),
            on_delta: Arc::new(move |t| {
                if let Some(s) = d.upgrade().filter(|s| s.gen.load(Ordering::SeqCst) == gen) {
                    s.on_delta(t);
                }
            }),
            on_final: Arc::new(move |t| {
                if let Some(s) = f.upgrade().filter(|s| s.gen.load(Ordering::SeqCst) == gen) {
                    s.on_final(t);
                }
            }),
            on_turn: Some(Arc::new(move |turn| {
                if let Some(s) = t.upgrade().filter(|s| s.gen.load(Ordering::SeqCst) == gen) {
                    s.on_turn(&turn);
                }
            })),
            on_merge: Some(Arc::new(move |from, into| {
                if let Some(s) = g.upgrade().filter(|s| s.gen.load(Ordering::SeqCst) == gen) {
                    s.on_merge(from, into);
                }
            })),
            on_audio: Some(Arc::new(move |pcm, began| {
                if let Some(s) = a.upgrade().filter(|s| s.shared.voice_wanted()) {
                    // Checked under the tape's lock: a new session clears the tape after it takes over.
                    let mut tape = s.tape.lock().unwrap_or_else(PoisonError::into_inner);
                    if s.gen.load(Ordering::SeqCst) == gen {
                        tape.push(began, pcm);
                    }
                }
            })),
        };
        cap.0.open(request).await.map_err(Refused::from)
    }

    pub async fn stop(&self) -> Value {
        let _op = self.op.lock().await;
        self.stop_session().await;
        self.drop_partial();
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
        let Some(cap) = self.shared.cap().filter(|_| self.shared.bound.load(Ordering::SeqCst)) else {
            return Err(Refused::of("no_loop"));
        };
        if cap.0.demo() {
            return Err(Refused::of("rehearsal"));
        }
        let _gate = self.shared.gate.lock().await;
        let _op = self.op.lock().await;
        if !self.lock().running {
            // Stopped while this waited its turn: restarting what is stopped does not start it.
            return Ok(self.status());
        }
        let (lane, _planned, language) = self.plan(&cap)?;
        self.guard(&cap, false)?;
        let gen = self.shared.next_gen.fetch_add(1, Ordering::SeqCst);
        let session = self.open_session(&cap, lane, &language, gen).await?;
        let (old, unsaid) = {
            let mut st = self.lock();
            st.gen.store(gen, Ordering::SeqCst);
            st.backend = session.backend();
            st.language = session.language();
            st.lane = i64::try_from(lane).unwrap_or(0);
            st.started_at = Some(now());
            st.last_error = None;
            let unsaid = !std::mem::take(&mut st.partial).is_empty();
            st.line_from = None;
            st.new_session();
            (st.session.replace(session), unsaid)
        };
        if unsaid {
            self.unsay();
        }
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
    /// Whether what is said on this lane is being written down now: it is running and its session is neither connecting nor failed.
    pub fn listening(&self) -> bool {
        let (running, session) = {
            let st = self.lock();
            (st.running, st.session.clone())
        };
        running && session.is_some_and(|s| !matches!(s.state().0, "error" | "connecting" | "reconnecting"))
    }

    /// Running, on a session that will not try again: only a new one can hear.
    pub(crate) fn gave_up(&self) -> bool {
        let (running, session) = {
            let st = self.lock();
            (st.running, st.session.clone())
        };
        running && session.is_some_and(|s| s.health()["fatal"] == true)
    }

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
        self.shared.cap().map_or_else(|| json!({"running": false, "audio_s": 0.0, "cost_usd": null}), |c| c.0.main_billed())
    }

    pub fn status(&self) -> Value {
        let mine = self.entry();
        let (running, started_at, error, lane, language, backend, session, partial) = {
            let st = self.lock();
            (st.running, st.started_at, st.last_error.clone(), st.lane, st.language.clone(), st.backend.clone(), st.session.clone(), st.partial.clone())
        };
        let partial_marks = if partial.is_empty() { Vec::new() } else { alerts::marks(&self.rules(), &partial) };
        json!({
            "partial_marks": partial_marks,
            "id": self.id,
            "name": mine.name,
            "running": running,
            "started_at": started_at,
            "error": error,
            "lane": if running { json!(lane) } else { json!(mine.lane) },
            "language": language,
            "backend": if running && !backend.is_null() { backend } else { Value::Null },
            "session": session.as_ref().map_or(Value::Null, |s| s.health()),
            "audio": session.as_ref().map_or_else(|| self.shared.cap().map_or_else(|| json!({}), |c| c.0.idle_audio()), |s| s.audio()),
            "billed": self.billed(),
            "main_billed": self.main_billed(),
            "partial": partial,
        })
    }

    /// What the page shows of one lane: what it is set to, its status and its newest lines.
    pub fn view(&self) -> Value {
        // Never the roster's lock first: a rename takes the lane's, then the roster's.
        let input = self.lock().lane;
        let has_last = !self.shared.roster().last(input).is_empty();
        let saved = self.shared.host.settings(KEY).unwrap_or_default();
        let members = settings::members(&saved).remove(&self.id).unwrap_or_default();
        let pin_set = settings::lane_pins(&saved).contains_key(&self.id);
        json!({"id": self.id, "name": self.name(), "settings": self.entry().to_value(), "status": self.status(), "lines": self.recent(50), "last_seq": self.last_seq(), "speakers": self.speakers(), "suggestions": self.suggestions(), "has_last": has_last, "schedule": self.shared.follower.view(&self.id), "members": members, "pin_set": pin_set})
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
        let (state, err) = session.as_ref().map_or(("idle", None), |s| s.state());
        match state {
            // It listens, but something is wrong: an offline engine that cannot keep up (#1216).
            "connected" => match session.and_then(|s| s.health()["warning"].as_str().map(str::to_owned)) {
                Some(warning) => Health::owned(HealthState::Warn, warning),
                None => Health::new(HealthState::Ok, "Listening to the talkback mic"),
            },
            "error" => Health::owned(HealthState::Error, err.unwrap_or_else(|| "The transcription session failed.".to_owned())),
            _ => Health::new(HealthState::Warn, "Connecting to the transcription service"),
        }
    }

    /// The connection test for this lane: ready, or why not.
    pub fn test(&self) -> Value {
        let Some(cap) = self.shared.cap() else { return json!({"ok": false, "detail": start_message("no_loop").unwrap_or_default()}) };
        match self.plan(&cap) {
            Err(e) => json!({"ok": false, "detail": e.message}),
            Ok((lane, planned, _)) => {
                let warning = planned["warning"].as_str().filter(|w| !w.is_empty()).map_or_default(|w| format!(" {w}"));
                json!({"ok": true, "detail": format!("Ready: lane {lane} through {}.{warning}", planned["label"].as_str().unwrap_or(""))})
            }
        }
    }
}

/// Why a change of settings did not happen.
#[derive(Debug, PartialEq, Eq)]
pub enum ChangeRefused {
    /// The settings could not be written.
    NotSaved,
    /// A lane that is running could not run on its new settings: nothing was saved, and what was running still is.
    Lane(Refused),
}

/// All the lanes.
pub struct Service {
    /// Who may read on the viewer port (#97).
    pub access: Access,
    pub(crate) shared: Arc<Shared>,
    lanes: Mutex<Vec<Arc<Lane>>>,
    /// One read and write of the settings at a time, so a change of members or PIN is never undone by another save.
    writes: Mutex<()>,
    /// Whether each watched lane is listening, asked once for all its readers. Keyed by the lane itself too: a lane made again is another.
    pub(crate) looks: Arc<Fanout<(String, usize), (bool, Bytes)>>,
}

fn rank(s: HealthState) -> u8 {
    match s {
        HealthState::Error => 3,
        HealthState::Warn => 2,
        HealthState::Ok => 1,
        HealthState::Idle => 0,
    }
}

fn by_ts(a: &Value, b: &Value) -> Cmp {
    a["ts"].as_f64().partial_cmp(&b["ts"].as_f64()).unwrap_or(Cmp::Equal)
}

impl Service {
    /// A service that keeps its names, voice prints and model in `<state folder>/talkback`.
    pub fn new(host: Host) -> Arc<Self> {
        Self::in_folder(host, &relay_core::paths::state_dir().join("talkback"))
    }

    /// A service that keeps its names, voice prints and model in `dir`.
    pub fn in_folder(host: Host, dir: &std::path::Path) -> Arc<Self> {
        let epoch = format!("{:x}", SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis()));
        let shared = Arc::new(Shared {
            host,
            follower: Follower::default(),
            epoch,
            listeners: Mutex::new(Vec::new()),
            readers: Mutex::new(HashMap::new()),
            next_listener: AtomicU64::new(1),
            next_gen: AtomicU64::new(1),
            next_hit: AtomicU64::new(1),
            hit_listeners: Mutex::new(Vec::new()),
            guard: Mutex::new(Guard::default()),
            runtime: Mutex::new(None),
            bound: AtomicBool::new(false),
            peers: Mutex::new(Vec::new()),
            gate: tokio::sync::Mutex::new(()),
            retired: Mutex::new((0.0, 0.0)),
            roster: Mutex::new(Roster::open(dir)),
            fingerprint: AtomicBool::new(false),
            model: Mutex::new(Slot::Unread),
        });
        Arc::new(Self { access: Access::default(), shared, lanes: Mutex::new(Vec::new()), writes: Mutex::new(()), looks: Arc::default() })
    }

    fn cap(&self) -> Option<Arc<TranscriptionCap>> {
        self.shared.cap()
    }

    /// The settings as they are now, cleaned: `{"lanes": [...]}`.
    pub fn settings(&self) -> Value {
        settings::clean_settings(&self.shared.host.settings(KEY).unwrap_or_default())
    }

    /// The lanes as saved now.
    pub fn entries(&self) -> Vec<LaneSettings> {
        self.shared.entries()
    }

    /// Every lane in the settings, in their order, made if it is new.
    pub fn lanes(&self) -> Vec<Arc<Lane>> {
        let entries = self.shared.entries();
        let mut have = self.lanes.lock().unwrap_or_else(PoisonError::into_inner);
        for e in &entries {
            if !have.iter().any(|l| l.id == e.id) {
                let state = State::new();
            let (tape, gen) = (Arc::clone(&state.tape), Arc::clone(&state.gen));
            let lane = Arc::new(Lane { id: e.id.clone(), shared: Arc::clone(&self.shared), state: Mutex::new(state), tape, gen, op: tokio::sync::Mutex::new(()) });
                self.shared.peers.lock().unwrap_or_else(PoisonError::into_inner).push(Arc::downgrade(&lane));
                have.push(lane);
            }
        }
        entries.iter().filter_map(|e| have.iter().find(|l| l.id == e.id).cloned()).collect()
    }

    pub fn lane(&self, id: &str) -> Option<Arc<Lane>> {
        self.lanes().into_iter().find(|l| l.id == id)
    }

    /// The first lane: the one an older, one-lane page and config mean.
    pub fn first(&self) -> Arc<Lane> {
        // `settings::lanes` never answers with none, so there is always a first.
        self.lanes().swap_remove(0)
    }

    /// Stop and forget the lanes that are no longer in the settings, keeping what they were billed.
    pub async fn reap(&self) {
        let keep: Vec<String> = self.shared.entries().into_iter().map(|e| e.id).collect();
        let gone: Vec<Arc<Lane>> = {
            let mut have = self.lanes.lock().unwrap_or_else(PoisonError::into_inner);
            let (stay, gone): (Vec<_>, Vec<_>) = have.drain(..).partition(|l| keep.contains(&l.id));
            *have = stay;
            gone
        };
        for lane in gone {
            lane.stop().await;
            let billed = lane.billed();
            let mut r = self.shared.retired.lock().unwrap_or_else(PoisonError::into_inner);
            r.0 += billed["audio_s"].as_f64().unwrap_or(0.0);
            r.1 += billed["cost_usd"].as_f64().unwrap_or(0.0);
            drop(r);
            self.shared.peers.lock().unwrap_or_else(PoisonError::into_inner).retain(|w| w.upgrade().is_some_and(|l| l.id != lane.id));
        }
    }

    // -- module life ----------------------------------------------------------------------------------------------
    /// Offer what a later screen needs to show the text: the newest lines, and a way to hear each new one.
    pub fn provide(self: &Arc<Self>) {
        let (recent, listen) = (Arc::clone(self), Arc::clone(self));
        let (lanes, follow) = (Arc::clone(self), Arc::clone(self));
        self.shared.host.provide(
            KEY,
            TALKBACK_LINES,
            Arc::new(TalkbackLines {
                recent: Box::new(move |limit| recent.recent(limit)),
                subscribe: Box::new(move |ear| listen.subscribe(ear)),
                lanes_of: Box::new(move |user| {
                    let me = Arc::clone(&lanes);
                    Box::pin(async move { crate::member::lanes_for(&me, user).await })
                }),
                follow: Box::new(move |user, lane, headers| {
                    let me = Arc::clone(&follow);
                    Box::pin(async move { crate::member::follow(&me, user, &lane, &headers).await })
                }),
            }),
        );
        let (recent, listen, own) = (Arc::clone(self), Arc::clone(self), Arc::clone(self));
        self.shared.host.provide(
            KEY,
            TALKBACK_HITS,
            Arc::new(TalkbackHits {
                recent: Box::new(move |limit| recent.shared_hits(limit)),
                subscribe: Box::new(move |ear| listen.subscribe_hits(ear)),
                own_words: Box::new(move |text| own.shared.guard().own_words(text, now())),
            }),
        );
        // What the schedules, the rundown and the boards can pick (#883): the alerts the operator shares.
        let offer = Arc::clone(self);
        self.shared.host.provide(KEY, &format!("{CUES}{KEY}"), Arc::new(Cues(Box::new(move || crate::cues::offered(&offer.alerts())))));
        let (defs, data) = (Arc::clone(self), Arc::clone(self));
        self.shared.host.provide(
            KEY,
            &format!("{BOARD_WIDGETS}{KEY}"),
            Arc::new(BoardWidgets {
                definitions: Box::new(move || crate::cues::widgets(&defs.alerts())),
                data: Box::new(move |items: &[Value]| crate::cues::board_data(items, &data.alerts(), &data.shared_hits(MAX_LINES), now())),
            }),
        );
    }

    /// The newest `limit` hits that were told to the rest of Relay, oldest first. An alert no longer shared, or off, takes its hits with it.
    pub fn shared_hits(&self, limit: usize) -> Vec<Value> {
        let open: BTreeSet<String> = self.alerts().into_iter().filter(|a| a.enabled && a.share).map(|a| a.id).collect();
        let mut all: Vec<Value> = self.lanes().iter().flat_map(|l| l.hits()).filter(|h| h["shared"] == json!(true) && h["alert_id"].as_str().is_some_and(|id| open.contains(id))).collect();
        all.sort_by_key(|h| h["id"].as_u64());
        all.split_off(all.len().saturating_sub(limit)).iter().map(outward::payload).collect()
    }

    /// Call `ear` with each shared hit. Returns the way out.
    pub fn subscribe_hits(self: &Arc<Self>, ear: Ear) -> Box<dyn FnOnce() + Send> {
        let id = self.shared.next_listener.fetch_add(1, Ordering::SeqCst);
        self.shared.hit_listeners.lock().unwrap_or_else(PoisonError::into_inner).push((id, Arc::from(ear)));
        let me = Arc::downgrade(&self.shared);
        Box::new(move || {
            if let Some(s) = me.upgrade() {
                s.hit_listeners.lock().unwrap_or_else(PoisonError::into_inner).retain(|(i, _)| *i != id);
            }
        })
    }

    /// What an alert's action can be, for the operator to pick: `{"buttons": [{"id", "name"}], "messages": [{"id", "name"}], "actions": [name]}`.
    pub fn action_choices(&self) -> Value {
        let rows = |list: Vec<(String, String)>| list.into_iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>();
        let alerts = self.shared.host.using::<AlertButtonsCap>(ALERT_BUTTONS);
        let actions: Vec<String> = self.shared.host.using_all::<TagAction>(TAG_ACTION).into_iter().map(|(name, _)| name).filter(|n| outward::runnable(n)).collect();
        json!({
            "buttons": rows(alerts.as_ref().map_or_else(Vec::new, |a| a.0.buttons())),
            "messages": rows(alerts.as_ref().map_or_else(Vec::new, |a| a.0.messages())),
            "actions": actions,
        })
    }

    /// Save a config from before #842 as the lane list it is now, so its old keys are really gone. Reading it already gives the same lanes; this makes the
    /// file say so. A config that is already current is left alone.
    pub fn migrate(&self) {
        let host = &self.shared.host;
        let Some(raw) = host.settings(KEY) else { return };
        if !settings::is_current(&raw) && host.replace_settings(KEY, &settings::clean_settings(&raw)).is_err() {
            tracing::error!("talkback: the settings could not be saved in their new shape");
        }
    }

    pub fn bind(self: &Arc<Self>) {
        self.migrate();
        // Someone signed out everywhere, was turned off or was removed: their open streams stop at once.
        let me = Arc::downgrade(self);
        self.shared.host.listen(
            KEY,
            relay_core::caps::USER_SIGNED_OUT,
            Arc::new(move |id: &str| {
                if let (Some(me), Ok(id)) = (me.upgrade(), id.parse::<i64>()) {
                    me.access.signed_out(id);
                }
            }),
        );
        // One browser signed out: what that sign-in was reading stops, and the account's others go on.
        let me = Arc::downgrade(self);
        self.shared.host.listen(
            KEY,
            relay_core::caps::SESSION_ENDED,
            Arc::new(move |key: &str| {
                if let Some(me) = me.upgrade() {
                    me.access.session_ended(key);
                }
            }),
        );
        self.shared.fingerprint.store(self.fingerprint_enabled(), Ordering::SeqCst);
        *self.shared.runtime.lock().unwrap_or_else(PoisonError::into_inner) = tokio::runtime::Handle::try_current().ok();
        self.shared.bound.store(true, Ordering::SeqCst);
    }

    // -- the roster and voices (#96) ------------------------------------------------------------------------------
    /// Whether the operator has voice matching on. It is off until they say so.
    pub fn fingerprint_enabled(&self) -> bool {
        self.shared.host.settings(KEY).is_some_and(|s| settings::fingerprint_on(&s))
    }

    /// Turn voice matching on or off. Turning it off drops all audio and suggestions at once and stops every comparison; the prints already saved stay on disk
    /// (until forgotten) but are not used. Whether it was saved.
    pub fn set_fingerprint(&self, on: bool) -> bool {
        let saved = self.edit(|value| {
            if on {
                value["fingerprint"] = json!(true);
            } else if let Some(o) = value.as_object_mut() {
                o.remove("fingerprint");
            }
        });
        if !saved {
            return false;
        }
        self.shared.fingerprint.store(on, Ordering::SeqCst);
        if on {
            // A model that failed to read may have been replaced since.
            // One being loaded now has not failed, so it is left alone rather than waited for.
            if let Ok(mut slot) = self.shared.model.try_lock() {
                if matches!(*slot, Slot::Failed(_)) {
                    *slot = Slot::Unread;
                }
            }
        } else {
            for lane in self.lanes() {
                lane.lock().forget_voices();
            }
        }
        true
    }

    /// Take a person out of the roster: their name and their voice print leave the disk, and every speaker called that is unnamed. Whether they were there.
    pub fn forget(&self, name: &str) -> bool {
        let was = self.shared.roster().forget(name);
        for lane in self.lanes() {
            lane.unname(Some(name));
        }
        was
    }

    /// Take everybody out of the roster, with every voice print. How many people there were.
    pub fn forget_all(&self) -> usize {
        let n = {
            let mut r = self.shared.roster();
            let n = r.people().len();
            r.forget_all();
            n
        };
        for lane in self.lanes() {
            lane.unname(None);
        }
        n
    }

    /// What the page shows of the roster: `{"people": [{"name", "print"}], "prints", "problem", "fingerprint": {"enabled", "model", "detail"}}`. Never a print.
    pub fn roster_view(&self) -> Value {
        let (people, prints, problem) = {
            let r = self.shared.roster();
            (r.people().iter().map(|(n, p)| json!({"name": n, "print": p})).collect::<Vec<_>>(), r.prints(), r.problem().map(str::to_owned))
        };
        let (model, detail) = self.shared.model_state();
        json!({
            "people": people,
            "prints": prints,
            "problem": problem,
            "fingerprint": {"enabled": self.shared.fingerprint.load(Ordering::SeqCst), "model": model, "detail": detail},
        })
    }

    /// Say the operator has seen the roster's [`problem`](Roster::problem).
    pub fn clear_roster_problem(&self) {
        self.shared.roster().clear_problem();
    }

    pub async fn shutdown(&self) {
        self.access.revoke_all();
        self.shared.follower.abort();
        let _ = self.stop_all().await;
        self.shared.bound.store(false, Ordering::SeqCst);
    }

    // -- keyword alerts (#839) ------------------------------------------------------------------------------------
    /// The alerts as saved.
    pub fn alerts(&self) -> Vec<Alert> {
        self.shared.host.settings(KEY).map_or_default(|s| settings::alerts(&s))
    }

    /// Save `list` (an array of alerts) as the alerts. Whether it was saved.
    pub fn set_alerts(&self, list: &Value) -> bool {
        self.edit(|value| value["alerts"] = list.clone())
    }

    /// The newest hits of all lanes together, newest first.
    pub fn hits(&self) -> Vec<Value> {
        let mut all: Vec<Value> = self.lanes().iter().flat_map(|l| l.hits()).collect();
        all.sort_by_key(|h| std::cmp::Reverse(h["id"].as_u64()));
        all.truncate(MAX_HITS);
        all
    }

    // -- who may read (#97, #843) ---------------------------------------------------------------------------------
    /// Change the saved settings: `change` is given them cleaned, and what it leaves is cleaned again and saved. Whether it was saved.
    fn edit(&self, change: impl FnOnce(&mut Value)) -> bool {
        let _one = self.writes.lock().unwrap_or_else(PoisonError::into_inner);
        let host = &self.shared.host;
        let mut value = settings::clean_settings(&host.settings(KEY).unwrap_or_default());
        change(&mut value);
        host.replace_settings(KEY, &settings::clean_settings(&value)).is_ok()
    }

    /// Each lane's guest PIN hash.
    pub fn lane_pins(&self) -> BTreeMap<String, String> {
        self.shared.host.settings(KEY).map_or_default(|s| settings::lane_pins(&s))
    }

    /// The members of each lane.
    pub fn members(&self) -> BTreeMap<String, BTreeSet<i64>> {
        self.shared.host.settings(KEY).map_or_default(|s| settings::members(&s))
    }

    /// The lanes account `user` is a member of, in their order.
    pub fn lanes_of(&self, user: i64) -> Vec<Arc<Lane>> {
        let all = self.lanes();
        let ids: Vec<String> = all.iter().map(|l| l.id.clone()).collect();
        let mine = access::lanes_for(&self.members(), &ids, user);
        all.into_iter().filter(|l| mine.contains(&l.id)).collect()
    }

    /// Set the guest PIN's hash for `lane` (for every lane with `None`), or take it away with a `hash` of `None`. Guests lose the lanes whose PIN changed.
    /// Whether it was saved.
    pub fn set_pin_hash(&self, lane: Option<&str>, hash: Option<&str>) -> bool {
        let ids: Vec<String> = self.entries().into_iter().map(|l| l.id).filter(|id| lane.is_none_or(|only| only == id)).collect();
        let saved = self.edit(|value| {
            let mut pins = settings::lane_pins(value);
            for id in &ids {
                match hash {
                    Some(h) => pins.insert(id.clone(), h.to_owned()),
                    None => pins.remove(id),
                };
            }
            value["lane_pins"] = json!(json!(pins).to_string());
        });
        if saved {
            for id in &ids {
                self.access.revoke_lane(id);
            }
        }
        saved
    }

    /// Set who is on `lane`. Whoever was taken off stops being sent its text at once. Whether it was saved.
    pub fn set_members(&self, lane: &str, ids: &BTreeSet<i64>) -> bool {
        let saved = self.edit(|value| {
            let mut all = settings::members(value);
            all.insert(lane.to_owned(), ids.clone());
            value["members"] = json!(all);
        });
        if saved {
            self.access.members_changed();
        }
        saved
    }

    /// Put one account on `lane`, or take it off, leaving the others as saved, so two changes made at once both stick (#878). The members now, or `None`
    /// when it was not saved: the lane is full, or the settings could not be written.
    pub fn set_member(&self, lane: &str, id: i64, on: bool) -> Option<BTreeSet<i64>> {
        let mut now_on = None;
        let saved = self.edit(|value| {
            let mut all = settings::members(value);
            let ids = all.entry(lane.to_owned()).or_default();
            if on && !ids.contains(&id) && ids.len() >= settings::MAX_MEMBERS {
                return;
            }
            if on {
                ids.insert(id);
            } else {
                ids.remove(&id);
            }
            now_on = Some(ids.clone());
            value["members"] = json!(all);
        });
        let now_on = now_on.filter(|_| saved);
        if now_on.is_some() {
            self.access.members_changed();
        }
        now_on
    }

    /// Rename a saved person everywhere: the roster (with their voice print) and every speaker on every lane who is called that. A new name that is already
    /// saved means they are one person. The name as kept, or `None` when nobody is saved by the old one.
    pub fn rename_person(&self, name: &str, to: &str) -> Option<String> {
        let kept = self.shared.roster().rename(name, to)?;
        for lane in self.lanes() {
            lane.recall(name, &kept);
        }
        Some(kept)
    }

    // -- listeners ------------------------------------------------------------------------------------------------
    /// Every live frame of one lane, from now on.
    pub(crate) fn hear(&self, lane: &str) -> broadcast::Receiver<Arc<LiveFrame>> {
        let mut readers = self.shared.readers.lock().unwrap_or_else(PoisonError::into_inner);
        readers.retain(|_, tx| tx.receiver_count() > 0);
        readers.entry(lane.to_owned()).or_insert_with(|| broadcast::channel(QUEUE).0).subscribe()
    }

    /// Call `ear` for every talkback event of every lane. Returns the way out.
    pub fn subscribe(self: &Arc<Self>, ear: Ear) -> Box<dyn FnOnce() + Send> {
        let id = self.shared.next_listener.fetch_add(1, Ordering::SeqCst);
        self.shared.listeners.lock().unwrap_or_else(PoisonError::into_inner).push((id, Arc::from(ear)));
        let me = Arc::downgrade(&self.shared);
        Box::new(move || {
            if let Some(s) = me.upgrade() {
                s.listeners.lock().unwrap_or_else(PoisonError::into_inner).retain(|(i, _)| *i != id);
            }
        })
    }

    /// The newest `limit` lines of all lanes together, oldest first by the time they were said.
    pub fn recent(&self, limit: usize) -> Vec<Value> {
        let mut all: Vec<Value> = self.lanes().iter().flat_map(|l| l.recent(limit)).collect();
        all.sort_by(by_ts);
        let n = limit.max(1);
        all.split_off(all.len().saturating_sub(n))
    }

    /// Names this run of the server; see [`Catchup`] and the contract in `docs/rust-server.md`.
    pub fn epoch(&self) -> String {
        self.shared.epoch.clone()
    }

    // -- control --------------------------------------------------------------------------------------------------
    /// Whether any lane is listening.
    pub fn running(&self) -> bool {
        self.lanes().iter().any(|l| l.running())
    }

    /// Start every lane that is not already listening. A refusal on one lane does not stop the others; each answer is the lane's own.
    pub async fn start_all(self: &Arc<Self>) -> Vec<(String, Result<Value, Refused>)> {
        let mut out = Vec::new();
        for lane in self.lanes() {
            let done = if lane.running() { Ok(lane.status()) } else { lane.start().await };
            out.push((lane.id.clone(), done));
        }
        out
    }

    pub async fn stop_all(&self) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        for lane in self.lanes() {
            out.push((lane.id.clone(), lane.stop().await));
        }
        out
    }

    /// Restart every lane that is listening, each on its own: one that cannot run on its settings keeps running as it was.
    pub async fn restart_all(self: &Arc<Self>) -> Vec<(String, Result<Value, Refused>)> {
        let mut out = Vec::new();
        for lane in self.lanes().into_iter().filter(|l| l.running()) {
            out.push((lane.id.clone(), lane.restart().await));
        }
        out
    }

    /// Save `new` as the settings and bring what is running in line with it. A lane that is listening and whose bus lane, backend or language changed is
    /// restarted (the new session opens before the old one closes); lanes that were taken out are stopped. If a lane cannot run on its new settings the old
    /// settings are put back, the lanes already restarted go back to them, and nothing that was running has stopped.
    pub async fn change_settings(self: &Arc<Self>, new: &[LaneSettings]) -> Result<(), ChangeRefused> {
        let before = self.shared.host.settings(KEY).unwrap_or_default();
        let old = self.shared.entries();
        let listed = |list: &[LaneSettings]| json!(list.iter().map(LaneSettings::to_value).collect::<Vec<_>>());
        // The lanes this change takes out.
        let gone: Vec<String> = old.iter().filter(|o| !new.iter().any(|n| n.id == o.id)).map(|o| o.id.clone()).collect();
        if !self.edit(|value| value["lanes"] = listed(new)) {
            return Err(ChangeRefused::NotSaved);
        }
        let mut restarted: Vec<Arc<Lane>> = Vec::new();
        for lane in self.lanes() {
            let (was, is) = (old.iter().find(|o| o.id == lane.id), lane.entry());
            let changed = was.is_some_and(|w| (w.lane, &w.backend, &w.source_language) != (is.lane, &is.backend, &is.source_language));
            if !changed || !lane.running() {
                continue;
            }
            match lane.restart().await {
                Ok(_) => restarted.push(lane),
                Err(refused) => {
                    // The old lanes again. Members and PINs stay as they are now, and a lane the change had taken out gets its own back.
                    let put_back = self.edit(|value| {
                        let (mut members, mut pins) = (settings::members(value), settings::lane_pins(value));
                        members.extend(settings::members(&before).into_iter().filter(|(id, _)| gone.contains(id)));
                        pins.extend(settings::lane_pins(&before).into_iter().filter(|(id, _)| gone.contains(id)));
                        value["lanes"] = listed(&old);
                        // An alert that listened only to a lane the change took out was turned off with it.
                        if !gone.is_empty() {
                            value["alerts"] = before["alerts"].clone();
                        }
                        value["members"] = json!(members);
                        value["lane_pins"] = json!(json!(pins).to_string());
                    });
                    if !put_back {
                        tracing::error!("talkback: the settings that could not run could not be put back");
                    }
                    for done in restarted {
                        if done.restart().await.is_err() {
                            tracing::error!("talkback: a lane could not go back to its old settings");
                        }
                    }
                    return Err(ChangeRefused::Lane(refused));
                }
            }
        }
        self.reap().await;
        // A lane that is gone takes its readers with it: its id may be given to another one later.
        for id in &gone {
            self.access.revoke_lane(id);
        }
        self.access.members_changed();
        Ok(())
    }

    // -- status ---------------------------------------------------------------------------------------------------
    /// The input level of each lane that is listening, by id, in dBFS: what the page's meters ask for many times a second.
    pub fn levels(&self) -> Value {
        let levels: serde_json::Map<String, Value> = self
            .lanes()
            .iter()
            .filter_map(|l| {
                let session = l.lock().session.clone()?;
                Some((l.id.clone(), session.audio().get("rms_dbfs")?.clone()))
            })
            .collect();
        json!({ "levels": levels })
    }

    /// The first lane's status: what a one-lane page read.
    pub fn status(&self) -> Value {
        self.first().status()
    }

    /// All the lanes together: how many there are and how many listen, and what they have been billed, retired lanes included.
    pub fn totals(&self) -> Value {
        let lanes = self.lanes();
        let (retired_audio, retired_cost) = *self.shared.retired.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut audio, mut cost, mut any_cost) = (retired_audio, retired_cost, retired_cost != 0.0);
        for l in &lanes {
            let b = l.billed();
            audio += b["audio_s"].as_f64().unwrap_or(0.0);
            if let Some(c) = b["cost_usd"].as_f64() {
                cost += c;
                any_cost = true;
            }
        }
        json!({
            "lanes": lanes.len(),
            "running": lanes.iter().filter(|l| l.running()).count(),
            "audio_s": round(audio, 1),
            "cost_usd": if any_cost { json!(round(cost, 4)) } else { Value::Null },
        })
    }

    /// What adding a lane would cost, shown before the operator adds one: how many may listen at once and what an hour of speech on the captions' backend
    /// costs (`null` when it has no price or cannot run yet). Silence is not sent, so a quiet lane costs nothing.
    pub fn limits(&self) -> Value {
        let cap = self.cap();
        let price = cap.as_ref().and_then(|c| c.0.plan("", "").ok()).and_then(|p| p["price_per_hour"].as_f64());
        json!({
            "max_lanes": MAX_TALK_LANES,
            "max_sessions": cap.as_ref().map_or(0, |c| c.0.max_sessions()),
            "running": self.lanes().iter().filter(|l| l.running()).count(),
            "cost_per_hour": price,
        })
    }

    /// What the admin page shows: the settings, the status, the newest lines, and what to pick from.
    pub fn snapshot(&self) -> Value {
        self.snapshot_since(None, None)
    }

    /// [`Service::snapshot`] for older, one-lane readers, and for a page of lanes (`talk_lanes`). The top level keeps the first lane's (or the lane
    /// `lane_id` names) `settings`, `status`, `lines`, `catchup` and `last_seq`; with `since` (`(id, epoch the client last saw)`) its `lines` are what that
    /// client missed instead of the newest 50, with a `catchup` block: `{since, lost, reset}`. Ids count within a lane.
    pub fn snapshot_since(&self, since: Option<(u64, Option<&str>)>, lane_id: Option<&str>) -> Value {
        let all = self.lanes();
        let picked = lane_id.and_then(|id| all.iter().find(|l| l.id == id)).unwrap_or(&all[0]);
        let env = self.cap().map_or_else(
            || json!({"lanes": [], "max_lane": settings::MAX_LANES, "bus_running": false, "backends": [], "main_backend": "scribe", "source_language": relay_core::languages::SOURCE.name}),
            |c| c.0.environment(),
        );
        let languages: Vec<Value> = relay_core::languages::SOURCES.iter().map(|n| json!({"id": n, "label": relay_core::languages::SOURCE.label})).collect();
        let (lines, catchup) = match since {
            Some((id, epoch)) => {
                let c = picked.since(id, epoch);
                (c.lines, json!({"since": id, "lost": c.lost, "reset": c.reset}))
            }
            None => (picked.recent(50), Value::Null),
        };
        json!({
            "settings": picked.settings(),
            "status": picked.status(),
            "lines": lines,
            "catchup": catchup,
            "epoch": self.epoch(),
            "last_seq": picked.last_seq(),
            "lanes": env["lanes"],
            "max_lane": env["max_lane"],
            "bus_running": env["bus_running"],
            "backends": env["backends"],
            "main_backend": env["main_backend"],
            "languages": languages,
            "source_language": env["source_language"],
            "talk_lanes": all.iter().map(|l| l.view()).collect::<Vec<_>>(),
            "roster": self.roster_view(),
            "totals": self.totals(),
            "limits": self.limits(),
            "pin_set": !self.lane_pins().is_empty(),
            "alerts": self.alerts().iter().map(Alert::to_value).collect::<Vec<_>>(),
            "hits": self.hits(),
            "choices": self.action_choices(),
            "now": now(),
        })
    }

    /// The worst of the lanes: a failed lane is shown even when another listens. With more than one lane the sentence names the lane it is about.
    pub fn health(&self) -> Health {
        let lanes = self.lanes();
        let mut worst: Option<(String, Health)> = None;
        for l in &lanes {
            let h = l.health();
            if worst.as_ref().is_none_or(|(_, w)| rank(h.state) > rank(w.state)) {
                worst = Some((l.name(), h));
            }
        }
        match worst {
            Some((name, h)) if lanes.len() > 1 && h.state != HealthState::Idle => Health::owned(h.state, format!("{name}: {}", h.detail)),
            Some((_, h)) => h,
            None => Health::idle(),
        }
    }

    /// The connection test (`Module.test`): ready, or why not, for every lane.
    pub fn test(&self) -> Value {
        let lanes = self.lanes();
        if lanes.len() == 1 {
            return lanes[0].test();
        }
        let tests: Vec<(String, Value)> = lanes.iter().map(|l| (l.name(), l.test())).collect();
        let ok = tests.iter().all(|(_, t)| t["ok"].as_bool().unwrap_or(false));
        let detail: Vec<String> = tests.iter().map(|(n, t)| format!("{n}: {}", t["detail"].as_str().unwrap_or(""))).collect();
        json!({"ok": ok, "detail": detail.join(" ")})
    }
}

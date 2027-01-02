//! Live captions over HTTP (#659): `app/main.py`'s `/api/admin/status`, `/api/admin/start`, `/api/admin/stop`,
//! `/api/admin/target/{t}`, `/api/targets`, `/api/admin/recordings*`, the caption feeds `/stream` and the admin status stream, on
//! `relay-captions`. The rules and the fixed sentences are the Python routes' own.
//!
//! The room's audio comes from a lane of the audio bus (a tap read at 24 kHz). The modules add their top-bar pills, health and
//! status to the pages and hear `stream.started` and `stream.stopped`. `scheduler.rs` (#723) starts and stops the stream on time.

// axum's `Response` is the error half of every helper here (the answer to send instead): that is the idiom, and each is built once.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use relay_audio::AudioBus;
use relay_captions::capture::{Consumers, Pump, INPUT_LOST_SENTENCE, LOST_AFTER_S, NOT_PATCHED_SENTENCE, TARGET_RATE};
use relay_captions::clock;
use relay_captions::engine::{Captions, Capture, NotSaved, Outside, Parts, Settings, TargetError};
use relay_captions::exporting::{build_exports, zip_bytes_with, Row};
use relay_captions::aimodels::{Catalogue, Get};
use relay_captions::net::{Https, WebSockets};
use relay_captions::offline::Offline;
use relay_captions::recorder::{read_lines, Library, Recorder};
use relay_captions::session::AudioFeed;
use relay_captions::transcribe::Backends;
use relay_core::hub::Hub;
use relay_core::screens::{BuildingsCap, BUILDINGS};
use relay_core::Net;
use serde_json::{json, Map, Value};

use crate::accounts::{detail, Shared};
use crate::campus::{Campus, Maker, Site};
use crate::scheduler::Scheduler;
use crate::serve::Conn;
use crate::show;
use crate::status::Show;
use crate::streams::Streams;

pub(crate) type Ext = Option<axum::Extension<Conn>>;

/// Where Python's `blocklist.txt` and `recordings/` are, and config.json's saved settings, through `relay_config::Settings`.
pub struct ConfigSettings {
    config: Arc<relay_config::Settings>,
    state_dir: PathBuf,
}

impl ConfigSettings {
    pub fn new(config: Arc<relay_config::Settings>, state_dir: PathBuf) -> Self {
        Self { config, state_dir }
    }

    /// What opens a module's sealed secret, to say whether one is saved.
    pub fn secretbox(&self) -> &relay_config::SecretBox {
        self.config.secretbox()
    }

    /// The settings as an admin browser may see them: no key, no token (`config.redacted()` without the modules' own views,
    /// which `settings_routes::redacted` adds).
    pub fn redacted(&self) -> Value {
        self.config.redacted().unwrap_or(Value::Null)
    }

    fn within(&self, p: &str) -> PathBuf {
        let p = PathBuf::from(p);
        if p.is_absolute() {
            p
        } else {
            self.state_dir.join(p)
        }
    }
}

fn env_path(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

impl Settings for ConfigSettings {
    fn get(&self) -> Value {
        self.config.get().map_or(Value::Null, |c| Value::clone(&c))
    }

    fn save(&self, patch: &Value) -> Result<(), NotSaved> {
        let keys: Vec<&str> = patch.as_object().map_or_default(|o| o.keys().map(String::as_str).collect());
        self.config.save(patch, &[]).map(drop).map_err(|e| {
            tracing::error!("the settings {keys:?} were not saved: {e:?}");
            NotSaved
        })
    }

    /// `RELAY_BLOCKLIST` wins over the config key, as in Python; a relative path is in the state folder.
    fn blocklist_path(&self) -> PathBuf {
        self.blocklist_path_for(&self.get())
    }

    /// `RELAY_RECORDINGS` wins over the config key.
    fn recordings_path(&self) -> PathBuf {
        self.recordings_path_for(&self.get())
    }
}

impl ConfigSettings {
    /// The settings as they are now.
    pub fn get_value(&self) -> Arc<Value> {
        self.config.get().unwrap_or_default()
    }

    /// As [`Settings::save`], saying whether it was saved, and what the settings are now.
    pub fn save_checked(&self, patch: &Value) -> Result<Arc<Value>, relay_core::AppError> {
        self.config.save(patch, &[]).inspect_err(|e| tracing::error!("the settings were not saved: {e:?}"))
    }

    /// [`relay_config::Settings::update`]: read, change and save as one step.
    pub fn update<T, E>(&self, change: impl FnOnce(&mut Value) -> Result<T, E>) -> Result<Result<(T, Arc<Value>), E>, relay_core::AppError> {
        self.config.update(change).inspect_err(|e| tracing::error!("the settings were not saved: {e:?}"))
    }

    pub fn blocklist_path_for(&self, cfg: &Value) -> PathBuf {
        let p = env_path("RELAY_BLOCKLIST").or_else(|| cfg.get("blocklist_file").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)).unwrap_or_else(|| "blocklist.txt".to_owned());
        self.within(&p)
    }

    pub fn recordings_path_for(&self, cfg: &Value) -> PathBuf {
        let p = env_path("RELAY_RECORDINGS").or_else(|| cfg.pointer("/recording/dir").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)).unwrap_or_else(|| "recordings".to_owned());
        self.within(&p)
    }
}

/// The bus's lanes, and the rate it runs them at.
const MAX_LANES: usize = 32;
const LANE_RATE: u32 = 48_000;

/// How often the tap is read, and the most it is asked for at once: 40 ms of 24 kHz audio.
const READ_WAIT: Duration = Duration::from_millis(50);
const READ_MAX: usize = 960;

struct Running {
    tap: u64,
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

/// The audio capture on a lane of the Rust bus: a tap that reads mono 24 kHz, a pump that meters and gates it, and the consumers it
/// fans out to. The bus owns the device, so an unplugged input is the bus's to report, not a reconnect loop here.
pub struct TapCapture {
    bus: Arc<AudioBus>,
    consumers: Arc<Consumers>,
    pump: Arc<Mutex<Option<Pump>>>,
    running: Mutex<Option<Running>>,
    lane: Mutex<usize>,
    /// When the input was first seen to be gone.
    lost_since: Mutex<Option<Instant>>,
}

impl TapCapture {
    pub fn new(bus: Arc<AudioBus>) -> Arc<Self> {
        Arc::new(Self { bus, consumers: Consumers::new(), pump: Arc::new(Mutex::new(None)), running: Mutex::new(None), lane: Mutex::new(0), lost_since: Mutex::new(None) })
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `"lane3"`, `"3"` or `3` as a lane number, 1 to 32.
fn lane_number(selector: &str) -> Option<usize> {
    let n: usize = selector.trim().to_lowercase().trim_start_matches("lane").trim().parse().ok()?;
    (1..=MAX_LANES).contains(&n).then_some(n)
}

impl Capture for TapCapture {
    fn start(&self, lane: &str, gate_silence: bool) -> Result<(), String> {
        self.stop();
        if lane == crate::campus::NO_LANE {
            return Err("Choose the audio lane for this building, then press Start.".to_owned());
        }
        let n = lane_number(lane).unwrap_or(1);
        let Some(tap) = self.bus.open_tap_at(n, TARGET_RATE) else {
            return Err("The audio bus is not running, so there is no input to caption. Set up the audio bus first.".to_owned());
        };
        *lock(&self.pump) = Some(Pump::new(TARGET_RATE, gate_silence));
        *lock(&self.lane) = n;
        let stop = Arc::new(AtomicBool::new(false));
        let (bus, consumers, pump, flag) = (Arc::clone(&self.bus), Arc::clone(&self.consumers), Arc::clone(&self.pump), Arc::clone(&stop));
        let thread = std::thread::Builder::new()
            .name("captions-tap".to_owned())
            .spawn(move || {
                while !flag.load(Ordering::Relaxed) {
                    let Some(read) = bus.read_tap(tap, READ_MAX, READ_WAIT) else { break };
                    if read.samples.is_empty() {
                        continue;
                    }
                    let frames = match lock(&pump).as_mut() {
                        Some(p) => p.push(&read.samples, clock::wall()),
                        None => break,
                    };
                    for f in frames {
                        consumers.dispatch(f);
                    }
                }
            })
            .map_err(|_| "The audio input could not be opened.".to_owned())?;
        *lock(&self.running) = Some(Running { tap, stop, thread });
        Ok(())
    }

    fn stop(&self) {
        if let Some(r) = lock(&self.running).take() {
            r.stop.store(true, Ordering::Relaxed);
            let _ = r.thread.join();
            self.bus.close_tap(r.tap);
        }
        *lock(&self.pump) = None;
        *lock(&self.lost_since) = None;
    }

    fn status(&self) -> Value {
        // The tap and whether its thread has ended, without holding the lock while the bus is asked.
        let tap = lock(&self.running).as_ref().map(|r| (r.tap, r.thread.is_finished()));
        let running = tap.is_some();
        let health = tap.and_then(|(id, _)| self.bus.tap_health(id));
        let lost = tap.is_some_and(|(_, ended)| ended || health.is_none_or(|h| !h.open || h.refused || h.last_input_age_s.is_some_and(|a| a > LOST_AFTER_S)));
        let lost_s = {
            let mut since = lock(&self.lost_since);
            if lost {
                since.get_or_insert_with(Instant::now).elapsed().as_secs_f64()
            } else {
                *since = None;
                0.0
            }
        };
        let error = lost.then_some(match health {
            Some(h) if !h.patched => NOT_PATCHED_SENTENCE,
            Some(h) if h.refused => relay_audio::LANE_FULL_SENTENCE,
            _ => INPUT_LOST_SENTENCE,
        });
        let lane = *lock(&self.lane);
        let mut out = json!({
            "running": running,
            "device": if running { json!(format!("Lane {lane}")) } else { Value::Null },
            "native_rate": LANE_RATE,
            "target_rate": TARGET_RATE,
            "channel": 0,
            "error": error,
            "notice": null,
            "reconnecting": lost,
            "lost_s": lost_s,
            "consumers": self.consumers.len(),
            "dropped_capture": health.map_or(0, |h| h.dropped),
        });
        let meter = lock(&self.pump).as_ref().map(|p| p.meter_status(clock::wall()));
        if let (Some(o), Some(Value::Object(m))) = (out.as_object_mut(), meter) {
            o.extend(m);
        } else if let Some(o) = out.as_object_mut() {
            for (k, v) in [("level", json!(0.0)), ("peak", json!(0.0)), ("peak_hold", json!(0.0)), ("rms_dbfs", json!(-60.0)), ("peak_dbfs", json!(-60.0)), ("clipping", json!(false)), ("clipped_samples", json!(0)), ("speaking", json!(false)), ("last_audio_ts", Value::Null)] {
                o.insert(k.to_owned(), v);
            }
        }
        // No blocks arrive while the input is gone, so the pump's last reading would stand: say silence instead.
        if let Some(o) = out.as_object_mut().filter(|_| lost) {
            for (k, v) in [("level", json!(0.0)), ("peak", json!(0.0)), ("peak_hold", json!(0.0)), ("rms_dbfs", json!(-60.0)), ("peak_dbfs", json!(-60.0)), ("speaking", json!(false))] {
                o.insert(k.to_owned(), v);
            }
        }
        out
    }

    fn add_consumer(&self) -> (u64, AudioFeed) {
        self.consumers.add()
    }

    fn remove_consumer(&self, id: u64) {
        self.consumers.remove(id);
    }
}

/// What the rest of the server adds to the captions' status: the modules' top-bar pills, health and status, and the schedule.
pub struct ServerOutside {
    /// The scheduler that starts and stops the stream, once it is made (it needs the engine this is a part of).
    scheduler: OnceLock<Arc<Scheduler>>,
    /// What modules offer one another (the Planning Center service feeds, the ProPresenter feeds).
    host: Option<relay_core::Host>,
    /// The modules: their pills, health and status.
    registry: Option<Arc<relay_core::Registry>>,
    /// Their health, kept for `HEALTH_FOR` because the status it rides on is built on every change.
    health: Mutex<Option<(Instant, Map<String, Value>)>>,
    /// Another building's captions (#1025): the modules that follow Start and Stop follow the first building's only.
    quiet: bool,
}

const HEALTH_FOR: Duration = Duration::from_secs(5);

impl ServerOutside {
    pub fn new(host: Option<relay_core::Host>, registry: Option<Arc<relay_core::Registry>>) -> Arc<Self> {
        Arc::new(Self { scheduler: OnceLock::new(), host, registry, health: Mutex::default(), quiet: false })
    }

    /// For another building's captions: it says nothing to the modules.
    pub fn for_building(host: Option<relay_core::Host>, registry: Option<Arc<relay_core::Registry>>, scheduler: Arc<Scheduler>) -> Arc<Self> {
        let made = Self { scheduler: OnceLock::new(), host, registry, health: Mutex::default(), quiet: true };
        made.set_scheduler(scheduler);
        Arc::new(made)
    }

    pub fn set_scheduler(&self, scheduler: Arc<Scheduler>) {
        let _ = self.scheduler.set(scheduler);
    }
}

/// The most of each a menu of feeds lists.
struct MenuMax {
    desks: usize,
    talk: usize,
    pages: usize,
    cameras: usize,
    screens: usize,
}

/// A panel's menu; [`relay_captions::engine::fit_targets`] holds the whole set to its buffer.
const PANEL_MENU: MenuMax = MenuMax { desks: 4, talk: 8, pages: 8, cameras: 12, screens: 8 };
/// The signage app's, which scrolls (`/api/targets?whole=1`).
const WHOLE_MENU: MenuMax = MenuMax { desks: 100, talk: 100, pages: 100, cameras: 100, screens: 100 };

/// What else a panel's menu may pick: modules' button pages (#380), the cameras with a tally (#246), a private pane (#313) and signage
/// screens (#211) and the stage timer (#930).
fn panel_offers(host: &relay_core::Host, out: &mut Map<String, Value>, most: &MenuMax) {
    use relay_core::caps;
    if let Some(screens) = host.using::<caps::PanelScreens>(caps::PANEL_SCREENS) {
        let screens: Vec<Value> = (screens.0)().into_iter().take(most.screens).map(|(id, name)| json!({"screen": id, "name": name})).collect();
        if !screens.is_empty() {
            out.insert("signage".to_owned(), Value::Array(screens));
        }
    }
    if let Some(video) = host.using::<caps::PanelVideo>(caps::PANEL_VIDEO) {
        let sources: Vec<Value> = (video.0)().into_iter().take(most.screens).map(|(id, name)| json!({"video": id, "name": name})).collect();
        if !sources.is_empty() {
            out.insert("video".to_owned(), Value::Array(sources));
        }
    }
    if host.using::<caps::PanelStage>(caps::PANEL_STAGE).is_some() {
        out.insert("stage".to_owned(), Value::Bool(true));
    }
    if let Some(desks) = host.using::<caps::PanelDesks>(caps::PANEL_DESKS) {
        let listed = (desks.0)()["desks"].clone();
        if let Some(desks) = listed.as_array().filter(|d| !d.is_empty()) {
            out.insert("desks".to_owned(), desks.iter().take(most.desks).cloned().collect());
            // Where a panel is paired with a desk and mixes it (#1276).
            if let Some(cert) = host.using::<caps::PanelCert>(caps::PANEL_CERT) {
                out.insert("desk_port".to_owned(), json!((cert.port)()));
            }
        }
    }
    let talkers = host.using::<caps::PanelsCap>(caps::PANELS).is_some_and(|p| p.0.any_talker());
    if let Some(talk) = host.using::<caps::PanelTalk>(caps::PANEL_TALK).filter(|_| talkers) {
        let lanes = (talk.0)();
        if let Some(lanes) = lanes.as_array().filter(|l| !l.is_empty()) {
            out.insert("talk".to_owned(), lanes.iter().take(most.talk).cloned().collect());
        }
    }
    let pages: Vec<Value> = host
        .using_all::<caps::PanelPages>(caps::PANEL_PAGES)
        .iter()
        .flat_map(|(_, p)| (p.list)())
        .take(most.pages)
        .map(|(page, name)| json!({"page": page, "name": name}))
        .collect();
    if !pages.is_empty() {
        out.insert("button_pages".to_owned(), Value::Array(pages));
    }
    if let Some(tally) = host.using::<caps::TallyCap>(caps::TALLY) {
        let cameras: Vec<Value> = tally.0.cameras().iter().take(most.cameras).map(|c| json!({"n": c["n"], "name": c["name"]})).collect();
        if !cameras.is_empty() {
            out.insert("tally".to_owned(), Value::Array(cameras));
        }
    }
    if host.using::<caps::PanelPaging>(caps::PANEL_PAGING).is_some_and(|p| (p.0)()) {
        if let Some(cert) = host.using::<caps::PanelCert>(caps::PANEL_CERT) {
            out.insert("paging".to_owned(), json!({"port": (cert.port)()}));
        }
    }
    if host.using::<caps::PanelIntercom>(caps::PANEL_INTERCOM).is_some() {
        if let Some(cert) = host.using::<caps::PanelCert>(caps::PANEL_CERT) {
            out.insert("intercom".to_owned(), json!({"port": (cert.port)()}));
        }
    }
}

impl Outside for ServerOutside {
    fn schedule_status(&self) -> Value {
        self.scheduler.get().map_or_else(|| json!({}), |s| s.status())
    }
    fn streams(&self) -> Value {
        json!([])
    }
    fn pills(&self) -> Value {
        Value::Array(self.registry.as_ref().map_or_default(|r| r.pills()))
    }
    fn module_health(&self) -> Value {
        let mut out = Map::new();
        if let Some(registry) = &self.registry {
            let mut kept = self.health.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if kept.as_ref().is_none_or(|(at, _)| at.elapsed() >= HEALTH_FOR) {
                *kept = Some((Instant::now(), registry.health_states()));
            }
            out.extend(kept.iter().flat_map(|(_, states)| states.clone()));
        }
        Value::Object(out)
    }
    fn module_status(&self) -> Map<String, Value> {
        let mut out = Map::new();
        if let Some(registry) = &self.registry {
            out.extend(registry.status());
        }
        // The service feeds a panel can pick, from Planning Center while it is on (`plan.feed.offered`).
        if let Some(plan) = self.host.as_ref().and_then(|h| h.using::<relay_core::caps::PlanCap>(relay_core::caps::PLAN)) {
            out.insert("service".to_owned(), Value::Array((plan.offered)()));
        }
        // The ProPresenter feeds a panel can pick, from the Rust ProPresenter while it is on: the lyrics (if the operator has them on for panels) and the timers.
        if let Some(offers) = self.host.as_ref().and_then(|h| h.using::<relay_core::caps::ProOffers>(relay_core::caps::PRO_OFFERS)) {
            out.insert("propresenter".to_owned(), json!({"lyrics": (offers.lyrics)(), "timers": (offers.timers)()}));
        }
        // The Buttons view (#223), while a module has buttons for it.
        if self.host.as_ref().and_then(|h| h.using::<relay_core::caps::PanelButtons>(relay_core::caps::PANEL_BUTTONS)).is_some_and(|b| !(b.0)().is_empty()) {
            out.insert("buttons".to_owned(), Value::Bool(true));
        }
        if let Some(host) = &self.host {
            panel_offers(host, &mut out, &PANEL_MENU);
        }
        out
    }
    fn announce(&self, event: &str) {
        // The modules that follow Start and Stop.
        if let Some(host) = self.host.as_ref().filter(|_| !self.quiet) {
            host.announce(event, "");
        }
    }
}

/// What the status feed, the meter and the admin status stream read: the captions engine's, and the panels and alerts when those are
/// served here too.
pub struct CaptionsShow {
    pub captions: Arc<Captions>,
    pub show: Option<show::Api>,
    /// The room's sound meters, for `/stream?stream=status&sound=1`.
    pub sound: Option<Arc<relay_audio::metering::Metering>>,
}

impl Show for CaptionsShow {
    fn running(&self) -> bool {
        self.captions.stream_status()["running"].as_bool().unwrap_or(false)
    }
    fn started_at(&self) -> Option<f64> {
        self.captions.stream_status()["started_at"].as_f64()
    }
    fn audio(&self) -> Value {
        self.captions.status()["audio"].clone()
    }
    fn live_languages(&self) -> Vec<String> {
        self.captions.live_targets().iter().filter_map(|t| t["label"].as_str().map(str::to_owned)).collect()
    }
    fn sound(&self) -> Option<Value> {
        self.sound.as_ref().and_then(|m| m.public())
    }
    fn engine_status(&self) -> Value {
        self.captions.status()
    }
    fn meter(&self) -> Value {
        self.captions.meter()
    }
    fn panels(&self) -> Value {
        self.show.as_ref().map_or_else(|| json!({"type": "panels", "panels": []}), show::panels_frame)
    }
    fn alerts(&self) -> Value {
        self.show.as_ref().map_or_else(|| json!({"type": "alerts"}), show::alerts_frame)
    }
    fn panels_online(&self) -> String {
        self.show.as_ref().map_or_default(|s| s.panels.online_signature().join(","))
    }
}

/// Everything the routes share.
pub struct CaptionsApi {
    pub acc: Shared,
    pub captions: Arc<Captions>,
    /// Starts and stops the stream at the scheduled times, and holds a window the operator stopped inside.
    pub scheduler: Arc<Scheduler>,
    /// The modules' host: where each module that picks a named schedule says so (`schedules.used.<module>`).
    pub host: Option<relay_core::Host>,
    /// Which feeds the modules that are on offer (the pages ask for the rundown and the lyrics).
    pub registry: Option<Arc<relay_core::Registry>>,
    pub streams: Arc<Streams>,
    pub settings: Arc<ConfigSettings>,
    /// Vercel's model list, for the AI models page.
    pub catalogue: Catalogue,
    /// OpenRouter's, for the same page.
    pub openrouter_catalogue: Catalogue,
    pub fetch: Arc<dyn Get>,
    /// Transcription on this computer, and the connection every session is opened through.
    pub offline: Arc<Offline>,
    /// Every building's captions (#1025); the fields above are the first building's.
    pub campus: Arc<Campus>,
}

impl CaptionsApi {
    /// The captions of the building `which` names (`""`: the first), or the answer to send instead.
    pub(crate) async fn site(&self, which: &str) -> Result<Arc<Site>, Response> {
        self.campus.find(which).await.ok_or_else(|| detail(404, "unknown building"))
    }
}

/// The `building` a request's query names; `""` when it names none.
pub(crate) fn building_of(query: Option<&str>) -> String {
    crate::streams::Query::parse(query).get("building").unwrap_or("").to_owned()
}

pub type Api = Arc<CaptionsApi>;

/// What it takes to start: the accounts, the bus, the config and the (optional) alerts and panels.
pub struct Start {
    pub acc: Shared,
    pub bus: Arc<AudioBus>,
    pub config: Arc<relay_config::Settings>,
    pub state_dir: PathBuf,
    pub show: Option<show::Api>,
    pub sound: Option<Arc<relay_audio::metering::Metering>>,
    pub net: Net,
    pub hub: Arc<Hub>,
    pub shutdown: relay_core::Shutdown,
    /// The modules, whose own feeds `/stream` hands on while they are on.
    pub registry: Option<Arc<relay_core::Registry>>,
    /// The modules' host: the viewers' payload carries what its Rust modules offer, and a service type followed or dropped pushes it.
    pub host: Option<relay_core::Host>,
}

pub fn start(s: Start) -> Api {
    let offline = Arc::new(Offline::new(s.net.clone(), s.state_dir.join("stt"), Arc::new(WebSockets::new(s.net.clone()))));
    let settings = Arc::new(ConfigSettings::new(Arc::clone(&s.config), s.state_dir));
    let fetch: Arc<dyn Get> = Arc::new(Https::new(s.net.clone()));
    let bus = s.bus;
    let outside = ServerOutside::new(s.host.clone(), s.registry.clone());
    let captions = Captions::new(Parts {
        hub: Arc::clone(&s.hub),
        settings: std::sync::Arc::clone(&settings) as _,
        capture: TapCapture::new(Arc::clone(&bus)),
        chat: Arc::new(Https::new(s.net.clone())),
        connect: Arc::clone(&offline) as _,
        outside: std::sync::Arc::clone(&outside) as _,
        backends: Backends::builtin(),
        recorder: Recorder::new(clock::wall, clock::relay_zone),
    });
    // Another building's engine: its own capture, hub and recorder, with the same key stores, models and offline program.
    let make: Maker = {
        let (bus, net, offline) = (Arc::clone(&bus), s.net.clone(), Arc::clone(&offline));
        Arc::new(move |settings, outside| {
            Captions::new(Parts {
                hub: Hub::with(relay_captions::redact::factory(), Box::new(clock::wall)),
                settings,
                capture: TapCapture::new(Arc::clone(&bus)),
                chat: Arc::new(Https::new(net.clone())),
                connect: Arc::clone(&offline) as _,
                outside,
                backends: Backends::builtin(),
                recorder: Recorder::new(clock::wall, clock::relay_zone),
            })
        })
    };
    // Where the recordings are, known before the first start: the list would otherwise be empty after every restart.
    let cfg = settings.get();
    captions.recorder().lock().unwrap_or_else(std::sync::PoisonError::into_inner).configure(&settings.recordings_path_for(&cfg), cfg.pointer("/recording/keep_runs").and_then(Value::as_i64).unwrap_or(20));
    // A service type followed or dropped in Planning Center reaches open panel pickers at once (`feed.on_offered_change`).
    if let Some(host) = &s.host {
        let engine = Arc::downgrade(&captions);
        host.listen("core", relay_core::caps::OFFERED_CHANGED, Arc::new(move |_| {
            if let Some(engine) = engine.upgrade() {
                engine.push_status();
            }
        }));
    }
    let host = s.host.clone();
    let hub = Arc::clone(&s.hub);
    let api = assemble(Assemble { acc: s.acc, captions, hub: s.hub, config: s.config, settings, show: s.show, sound: s.sound, shutdown: s.shutdown, registry: s.registry, host: s.host, fetch, offline, buildings: Some(make) });
    outside.set_scheduler(Arc::clone(&api.scheduler));
    // What a module that watches the stream (OBS) reports to and reads from: the stream status and the lines the hub commits.
    if let Some(host) = host {
        let desks = host.clone();
        api.streams.status.set_desk(Box::new(move || {
            let offered = desks.using::<relay_core::caps::PanelDesks>(relay_core::caps::PANEL_DESKS)?;
            Some((offered.0)()["status"].clone()).filter(|s| !s.is_null())
        }));
        let told = host.clone();
        api.streams.status.set_watch(Box::new(move |source, label, change| crate::timeline::from_stream(&told, source, label, change)));
        host.provide("core", relay_core::caps::HUB, Arc::new(relay_core::caps::HubCap(hub)));
        host.provide("core", relay_core::caps::STREAMS, Arc::new(relay_core::caps::StreamsCap(Arc::new(crate::modcaps::StreamBoardForModules(Arc::clone(&api.streams.status))))));
    }
    api
}

/// The engine, ready to serve: what [`start`] builds around the real audio, and what a test builds around its own.
pub struct Assemble {
    pub acc: Shared,
    pub captions: Arc<Captions>,
    pub hub: Arc<Hub>,
    pub config: Arc<relay_config::Settings>,
    pub settings: Arc<ConfigSettings>,
    pub show: Option<show::Api>,
    pub sound: Option<Arc<relay_audio::metering::Metering>>,
    pub shutdown: relay_core::Shutdown,
    pub registry: Option<Arc<relay_core::Registry>>,
    /// The modules' host: the Planning Center service times a schedule may add come from it.
    pub host: Option<relay_core::Host>,
    /// Where the model list is read from.
    pub fetch: Arc<dyn Get>,
    pub offline: Arc<Offline>,
    /// Makes the engine of a building after the first; `None` captions the first building only.
    pub buildings: Option<Maker>,
}

pub fn assemble(a: Assemble) -> Api {
    clock::set_zone(a.settings.get().get("timezone").and_then(Value::as_str).unwrap_or(""));
    let captions = a.captions;
    captions.attach();
    captions.load_blocklist();
    let view: Arc<dyn Show> = Arc::new(CaptionsShow { captions: Arc::clone(&captions), show: a.show.clone(), sound: a.sound.clone() });
    let acc = Arc::clone(&a.acc);
    let (modules_host, panels) = (a.host.clone(), a.show.as_ref().map(|s| Arc::clone(&s.panels)));
    let host = a.host.clone();
    let scheduler = Scheduler::new(Arc::clone(&a.settings) as _, a.host.clone());
    scheduler.attach(&captions);
    let (pages_host, pages_registry) = (a.host.clone(), a.registry.clone());
    let campus = Campus::new(
        Arc::clone(&a.settings),
        a.host.clone(),
        (Arc::clone(&captions), Arc::clone(&scheduler)),
        a.buildings,
        Box::new(move |scheduler| ServerOutside::for_building(pages_host.clone(), pages_registry.clone(), scheduler) as _),
        a.shutdown.clone(),
    );
    let rooms = Arc::clone(&campus);
    let streams = Streams::new(a.hub, view, a.config, a.shutdown.clone())
        .rooms(move |building| {
            let rooms = Arc::clone(&rooms);
            async move {
                let site = rooms.find(&building).await?;
                let source = site.settings.get()["source_language"].as_str().unwrap_or("ENGLISH").to_owned();
                Some((Arc::clone(site.captions.hub()), source))
            }
        })
        .guarded(move |headers, conn| {
            let acc = Arc::clone(&acc);
            async move { acc.caller(&headers, conn, Some("session.view")).await.map(|_| ()) }
        })
        .located(move |panel, conn| {
            // The panel it names, else the one at this address; its place says which building.
            let panel = panel.or_else(|| panels.as_ref().zip(conn).and_then(|(p, c)| p.at_address(&c.peer.ip().to_canonical().to_string())));
            let cap = modules_host.as_ref().and_then(|h| h.using::<BuildingsCap>(BUILDINGS));
            async move {
                let (cap, panel) = cap.zip(panel)?;
                if !cap.0.several().await.unwrap_or(false) {
                    return None;
                }
                cap.0.of_key(&format!("panel:{panel}")).await.ok().flatten()
            }
        });
    if let Some(api) = a.show {
        // The alert feed is the alerts' own: this server's `/stream` hands it on.
        streams.provide("alert", Arc::new(move |_, _| Some(show::sender_stream(&api))));
    }
    let registry_for_pages = a.registry.clone();
    if let Some(registry) = a.registry {
        for name in registry.stream_names() {
            let registry = Arc::clone(&registry);
            streams.provide(name, Arc::new(move |q, headers| registry.stream(name, &q.params.iter().map(|(k, v)| (k.clone(), v.clone())).collect(), headers)));
        }
    }
    if relay_captions::demo::demo_mode() {
        rehearse(&captions, &a.settings, a.shutdown.clone());
    }
    scheduler.run(a.shutdown.clone());
    campus.run();
    watch_blocklist(&campus, &a.settings, a.shutdown);
    Arc::new(CaptionsApi { acc: a.acc, captions, scheduler, host, registry: registry_for_pages, streams: Arc::new(streams), settings: a.settings, catalogue: Catalogue::default(), openrouter_catalogue: Catalogue::openrouter(), fetch: a.fetch, offline: a.offline, campus })
}

/// Rehearsal mode (`RELAY_DEMO=1`, as `app/main.py` does): the scripted transcript feeds the hub until shutdown, and no session is opened.
fn rehearse(captions: &Arc<Captions>, settings: &Arc<ConfigSettings>, shutdown: relay_core::Shutdown) {
    let cfg = settings.get();
    let source = cfg.get("source_language").and_then(Value::as_str).unwrap_or("en").to_owned();
    let target = cfg
        .get("targets")
        .and_then(Value::as_object)
        .and_then(|t| t.iter().find(|(_, s)| s.get("enabled").and_then(Value::as_bool).unwrap_or(false)).map(|(k, _)| k.clone()))
        .unwrap_or_else(|| "SPANISH".to_owned());
    tracing::warn!("REHEARSAL MODE: captions are canned. No session is open.");
    let task = relay_captions::demo::start(Arc::clone(captions.hub()), &source, &target, 1.0);
    tokio::spawn(async move {
        shutdown.wait().await;
        task.abort();
    });
}

/// The blocklist file, reloaded when it changes on disk (`app/main.py`'s `_watch_blocklist`): an operator may edit it by hand. Saving it
/// in the settings panel is `POST /api/admin/config`, which applies it at once.
fn watch_blocklist(campus: &Arc<Campus>, settings: &Arc<ConfigSettings>, shutdown: relay_core::Shutdown) {
    let (campus, settings) = (Arc::clone(campus), Arc::clone(settings));
    tokio::spawn(async move {
        let mut mtime = relay_captions::redact::file_mtime(&settings.blocklist_path());
        loop {
            tokio::select! {
                () = shutdown.wait() => break,
                () = tokio::time::sleep(Duration::from_secs(1)) => {}
            }
            let now = relay_captions::redact::file_mtime(&settings.blocklist_path());
            if now != mtime {
                mtime = now;
                for site in campus.all() {
                    site.captions.load_blocklist();
                    site.captions.push_status();
                }
            }
        }
        campus.first().captions.shutdown().await;
    });
}

/// The routes: the viewers' `/api/targets` and the caption feeds, and the operator's status, start, stop, targets and recordings.
pub fn routes(api: Api) -> Router {
    let feeds = crate::streams::routes(Arc::clone(&api.streams));
    Router::new()
        .route("/api/targets", get(api_targets))
        .route("/api/admin/status", get(admin_status))
        .route("/api/admin/start", post(admin_start))
        .route("/api/admin/stop", post(admin_stop))
        .route("/api/admin/target/{target}", post(admin_target))
        .route("/api/admin/captions/buildings", get(crate::campus_routes::list))
        .route("/api/admin/captions/buildings/{building}", axum::routing::put(crate::campus_routes::update))
        .route("/api/admin/config", post(crate::settings_routes::admin_config))
        .route("/api/admin/ai", get(crate::settings_routes::admin_ai))
        .route("/api/admin/ai/models", get(crate::settings_routes::admin_ai_models))
        .route("/api/admin/ai/offline", post(crate::settings_routes::admin_offline_download))
        .route("/api/admin/schedules", get(crate::schedules_routes::list).post(crate::schedules_routes::create))
        .route("/api/admin/schedules-cue", axum::routing::put(crate::schedules_routes::cue))
        .route("/api/admin/schedules/{sid}",axum::routing::put(crate::schedules_routes::update).delete(crate::schedules_routes::remove))
        .route("/api/admin/schedules/{sid}/enabled", axum::routing::put(crate::schedules_routes::enabled))
        .route("/api/admin/recordings", get(admin_recordings))
        .route("/api/admin/recordings/{run_id}", get(admin_recording).delete(admin_recording_delete))
        .route("/api/admin/recordings/{run_id}/export.zip", get(admin_recording_zip))
        .route("/api/admin/recordings/{run_id}/file/{name}", get(admin_recording_file))
        .with_state(api)
        .merge(feeds)
}

pub(crate) async fn guard(api: &Api, conn: Ext, headers: &HeaderMap, perm: &'static str) -> Result<crate::accounts::Caller, Response> {
    api.acc.caller(headers, conn.map(|c| c.0), Some(perm)).await
}

/// [`guard`] for one building's captions, the building `?building=` names: a role held there counts (#1024).
async fn guard_in(api: &Api, conn: Ext, headers: &HeaderMap, perm: &'static str, building: &str) -> Result<crate::accounts::Caller, Response> {
    let conn = conn.map(|c| c.0);
    let refusal = match api.acc.caller(headers, conn, Some(perm)).await {
        Ok(who) => return Ok(who),
        Err(r) => r,
    };
    if refusal.status() != StatusCode::FORBIDDEN {
        return Err(refusal);
    }
    let Ok(site) = api.site(building).await else { return Err(refusal) };
    api.acc.caller_in(headers, conn, perm, &site.building).await
}

/// First paint and resync for the viewer picker; the live set is pushed over the caption feed. A panel is answered for the building
/// it is in; anyone else names one, or gets the first. With `whole=1` the lists are not cut to what a panel holds.
async fn api_targets(State(api): State<Api>, conn: Ext, req: Request) -> Response {
    let mut building = building_of(req.uri().query());
    let whole = crate::streams::Query::parse(req.uri().query()).get("whole") == Some("1");
    if building.is_empty() {
        building = api.streams.building_at(None, conn.map(|c| c.0)).await.unwrap_or_default();
    }
    match api.site(&building).await {
        Ok(site) => {
            let mut targets = site.captions.api_targets();
            if let (true, Some(host), Some(out)) = (whole, &api.host, targets.as_object_mut()) {
                panel_offers(host, out, &WHOLE_MENU);
            }
            Json(targets).into_response()
        }
        Err(r) => r,
    }
}

async fn admin_status(State(api): State<Api>, conn: Ext, req: Request) -> Response {
    let building = building_of(req.uri().query());
    if let Err(r) = guard_in(&api, conn, req.headers(), "session.view", &building).await {
        return r;
    }
    match api.site(&building).await {
        Ok(site) => Json(site.captions.status()).into_response(),
        Err(r) => r,
    }
}

/// What the audit entry adds for another building.
fn in_building(site: &Site) -> String {
    if site.first {
        String::new()
    } else {
        format!(" in {}", site.name)
    }
}

async fn admin_start(State(api): State<Api>, conn: Ext, req: Request) -> Response {
    let building = building_of(req.uri().query());
    let who = match guard_in(&api, conn, req.headers(), "session.control", &building).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let site = match api.site(&building).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    site.scheduler.manual_start();
    match site.captions.start().await {
        Ok(status) => {
            api.acc.record(&who, "session.start", &format!("Started captions{}", in_building(&site)), "", None).await;
            Json(status).into_response()
        }
        Err(refused) => {
            // The refusal last: the status carries its own `error` (the sticky last error), which must not mask why this press failed.
            let mut body = site.captions.status();
            body["error"] = json!(relay_captions::engine::start_message(refused.key).map_or(refused.message, str::to_owned));
            (StatusCode::BAD_REQUEST, Json(body)).into_response()
        }
    }
}

async fn admin_stop(State(api): State<Api>, conn: Ext, req: Request) -> Response {
    let building = building_of(req.uri().query());
    let who = match guard_in(&api, conn, req.headers(), "session.control", &building).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let site = match api.site(&building).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    // Before the stop, so the status it pushes already shows the window held.
    site.scheduler.manual_stop();
    let status = site.captions.stop().await;
    api.acc.record(&who, "session.stop", &format!("Stopped captions{}", in_building(&site)), "", None).await;
    Json(status).into_response()
}

async fn admin_target(State(api): State<Api>, Path(target): Path<String>, conn: Ext, req: Request) -> Response {
    let building = building_of(req.uri().query());
    let who = match guard_in(&api, conn, req.headers(), "targets.manage", &building).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let site = match api.site(&building).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let raw = axum::body::to_bytes(req.into_body(), 1 << 16).await.unwrap_or_default();
    let Ok(payload @ Value::Object(_)) = serde_json::from_slice::<Value>(&raw) else { return detail(422, "That request is not valid.") };
    let enabled = match payload.get("enabled") {
        Some(Value::Bool(b)) => *b,
        Some(Value::Null) | None => false,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    };
    match site.captions.set_target(&target.to_uppercase(), enabled).await {
        Ok(status) => {
            api.acc.record(&who, "session.target", &format!("Changed a target language{}", in_building(&site)), "", None).await;
            Json(status).into_response()
        }
        Err(TargetError::Unknown) => detail(404, "unknown target"),
        Err(TargetError::NotSaved) => detail(500, "The language could not be saved right now. Try again in a moment."),
    }
}

// ---------------------------------------------------------------- recordings

/// Ask about the recordings on a blocking thread, holding no lock on the recorder: captions are written through it.
async fn recordings<T: Default + Send + 'static>(site: &Site, ask: impl FnOnce(&Library) -> T + Send + 'static) -> T {
    let library = site.captions.recorder().lock().unwrap_or_else(std::sync::PoisonError::into_inner).library();
    tokio::task::spawn_blocking(move || ask(&library)).await.unwrap_or_default()
}

/// A run's folder and its metadata.
async fn run_or_404(site: &Site, run_id: &str) -> Result<(PathBuf, Value), Response> {
    let id = run_id.to_owned();
    let found = recordings(site, move |library| library.run_dir(&id).map(|dir| (dir, library.list_run(&id).unwrap_or_else(|| json!({"run_id": id}))))).await;
    found.ok_or_else(|| detail(404, "unknown run"))
}

fn download(body: Vec<u8>, filename: &str, media: &str) -> Response {
    let mut resp = Response::new(Body::from(body));
    let h = resp.headers_mut();
    if let Ok(v) = HeaderValue::from_str(media) {
        h.insert(header::CONTENT_TYPE, v);
    }
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    resp
}

fn rows_of(dir: &std::path::Path) -> Vec<Row> {
    read_lines(dir).iter().map(Row::from_json).collect()
}

async fn admin_recordings(State(api): State<Api>, conn: Ext, req: Request) -> Response {
    let building = building_of(req.uri().query());
    if let Err(r) = guard_in(&api, conn, req.headers(), "recordings.view", &building).await {
        return r;
    }
    let site = match api.site(&building).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let cfg = site.settings.get();
    let runs = recordings(&site, Library::list_runs).await;
    Json(json!({
        "enabled": cfg.pointer("/recording/enabled").cloned().unwrap_or(json!(false)),
        "keep_runs": cfg.pointer("/recording/keep_runs").cloned().unwrap_or(json!(20)),
        "dir": site.settings.recordings_path().display().to_string(),
        "runs": runs,
    }))
    .into_response()
}

/// One run's metadata plus the files a download would produce, with line counts: enough for the panel to show what is in there
/// before fetching several megabytes of transcript.
async fn admin_recording(State(api): State<Api>, Path(run_id): Path<String>, conn: Ext, req: Request) -> Response {
    let building = building_of(req.uri().query());
    if let Err(r) = guard_in(&api, conn, req.headers(), "recordings.view", &building).await {
        return r;
    }
    let site = match api.site(&building).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let (dir, meta) = match run_or_404(&site, &run_id).await {
        Ok(found) => found,
        Err(r) => return r,
    };
    let built =tokio::task::spawn_blocking({
        let meta = meta.clone();
        move || build_exports(&meta, &rows_of(&dir), clock::relay_zone)
    })
    .await
    .unwrap_or_default();
    let files: Vec<Value> = built.iter().map(|(name, text)| json!({"name": name, "lines": text.matches('\n').count(), "bytes": text.len()})).collect();
    Json(json!({"run": meta, "files": files})).into_response()
}

/// How long before a run starts and after it ends still belongs to its service.
const AROUND_RUN_S: f64 = 15.0 * 60.0;

/// The timeline around one run, as CSV; `None` on a server that keeps none.
async fn timeline_of(api: &Api, meta: &Value) -> Option<String> {
    let store = api.host.as_ref()?.using::<crate::timeline::Store>(crate::timeline::STORE)?;
    let started = meta["started"].as_f64()?;
    let ended = meta["ended"].as_f64().filter(|t| *t > started).unwrap_or_else(clock::wall);
    let stamp = |at: f64| relay_auth::later((at - clock::wall()) as i64);
    store.csv_between(stamp(started - AROUND_RUN_S), stamp(ended + AROUND_RUN_S)).await.ok()
}

async fn admin_recording_zip(State(api): State<Api>, Path(run_id): Path<String>, conn: Ext, req: Request) -> Response {
    let building = building_of(req.uri().query());
    if let Err(r) = guard_in(&api, conn, req.headers(), "recordings.view", &building).await {
        return r;
    }
    let site = match api.site(&building).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let (dir, meta) = match run_or_404(&site, &run_id).await {
        Ok(found) => found,
        Err(r) => return r,
    };
    // `?timeline=1` adds what changed around the run (#1147), for someone who may see the timeline.
    let mut extra = None;
    if req.uri().query().is_some_and(|q| q.split('&').any(|p| p == "timeline=1")) {
        if let Err(r) = guard(&api, conn, req.headers(), "timeline.view").await {
            return r;
        }
        extra = timeline_of(&api, &meta).await;
    }
    let body =tokio::task::spawn_blocking(move || {
        let raw = std::fs::read_to_string(dir.join("lines.jsonl")).unwrap_or_default();
        let extra: Vec<(&str, &str)> = extra.iter().map(|text: &String| ("timeline.csv", text.as_str())).collect();
        zip_bytes_with(&meta, &rows_of(&dir), &raw, clock::relay_zone, clock::wall(), &extra)
    })
    .await
    .unwrap_or_default();
    download(body, &format!("relay-{run_id}.zip"), "application/zip")
}

/// One derived file. `name` is matched against the set this run actually produces; it is never joined onto a path.
async fn admin_recording_file(State(api): State<Api>, Path((run_id, name)): Path<(String, String)>, conn: Ext, req: Request) -> Response {
    let building = building_of(req.uri().query());
    if let Err(r) = guard_in(&api, conn, req.headers(), "recordings.view", &building).await {
        return r;
    }
    let site = match api.site(&building).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let (dir, meta) = match run_or_404(&site, &run_id).await {
        Ok(found) => found,
        Err(r) => return r,
    };
    let mut files =tokio::task::spawn_blocking(move || build_exports(&meta, &rows_of(&dir), clock::relay_zone)).await.unwrap_or_default();
    let Some(text) = files.remove(&name) else { return detail(404, "unknown file") };
    let media = if name.ends_with(".jsonl") { "application/x-ndjson" } else { "text/plain" };
    download(text.into_bytes(), &format!("{run_id}-{name}"), &format!("{media}; charset=utf-8"))
}

async fn admin_recording_delete(State(api): State<Api>, Path(run_id): Path<String>, conn: Ext, req: Request) -> Response {
    let building = building_of(req.uri().query());
    let who = match guard_in(&api, conn, req.headers(), "recordings.manage", &building).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let site = match api.site(&building).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if let Err(r) = run_or_404(&site, &run_id).await {
        return r;
    }
    let id = run_id.clone();
    let (deleted, runs) = recordings(&site, move |library| (library.delete_run(&id), library.list_runs())).await;
    if !deleted {
        return detail(409, "that run is still being recorded");
    }
    api.acc.record(&who, "recordings.delete", "Deleted a recording", "", None).await;
    Json(json!({"deleted": run_id, "runs": runs})).into_response()
}

/// Change the saved settings off the async threads ([`relay_config::Settings::update`]): what `change` returned and the settings
/// after it, or the answer to send instead (`change`'s own, or that nothing could be saved).
pub(crate) async fn change_settings<T: Send + 'static>(
    settings: &Arc<ConfigSettings>,
    change: impl FnOnce(&mut Value) -> Result<T, Response> + Send + 'static,
) -> Result<(T, Arc<Value>), Response> {
    let settings = Arc::clone(settings);
    match tokio::task::spawn_blocking(move || settings.update(change)).await {
        Ok(Ok(done)) => done,
        _ => Err(crate::accounts::detail(500, "The settings could not be saved.")),
    }
}

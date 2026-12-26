//! The NDI module's state (`service.py`): the sources found, kept on the list when they go quiet, and the scan loop that keeps them current.
//!
//! A source seen in the last `GONE_AFTER` scans is online; one not seen stays on the list, offline, so a camera that is switched off is still
//! there when it comes back. `version` goes up on every change; the page long-polls it.

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddrV4; // allow-socket: parses an address, opens nothing
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use relay_core::lanes::{LanesCap, LANES};
use relay_core::routes::{Routes, RoutesCap, ROUTES};
use relay_core::screens::{PageOutputs, NDI_OUTPUTS};
use relay_core::{AppError, ErrorCode, Health, HealthState, Host, Net};
use serde_json::{json, Value};

use crate::discovery::{self, Found};
use crate::settings::{self, split_server, squeeze};
use crate::sync::Mutex;
use crate::analysis::{self, Analyzer};
use crate::pool::{Changes, Known, Lease, Picture, Pool, LOW};
use crate::bus::{Driver, Guard};
use crate::outputs::{self, Maker, Outputs};
use crate::testpatterns::{self, Tests};
use crate::router::{self, Deps, Router};
use crate::multiview::{Clock, Env, Multiviews};
use crate::viewer::{Limits, Viewers};
use crate::watch::{Ctx, Watch};
use relay_core::caps::{Pictures, PICTURES};
use relay_ndi::watch::Kind;
use crate::NOT_RUNNING;

pub const GONE_AFTER: u32 = 2;
/// And only once it has been missing this long: two scans can follow each other closely.
const GONE_AFTER_S: f64 = 30.0;
/// A source whose receiver had a picture or sound this lately is online, whatever discovery says.
const HEARD_S: f64 = 10.0;
/// The discovery settings the NDI runtime was first loaded with: it reads them once a process, so switching the module off and on does not
/// apply a change.
static LOADED_WITH: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
pub const MAX_FOUND_VIA_SDK: usize = discovery::MAX_FOUND;

/// What the NDI runtime says when it is missing (the Python module's sentence).
pub const NO_RUNTIME: &str = "The NDI runtime is not installed. Install it from ndi.video, then restart Relay.";

/// An analysis the admin page has open: its receiver stays held while the page keeps asking.
struct Open {
    _lease: Lease,
    expires: f64,
}

pub const ANALYSIS_HOLD_S: f64 = 30.0;

#[derive(Clone, Debug)]
struct Seen {
    found: Found,
    missed: u32,
    /// When a scan last found it, on the analyzer's clock.
    found_at: f64,
    width: u32,
    height: u32,
    fps: f64,
    audio_only: bool,
}

pub struct Service {
    host: Host,
    net: Net,
    settings: Arc<Mutex<Value>>,
    /// The viewer limits of `settings`, kept apart because every frame reads them.
    limits: Arc<Mutex<Limits>>,
    seen: Arc<Mutex<BTreeMap<String, Seen>>>,
    servers: Mutex<Vec<Value>>,
    bridge_status: Mutex<Value>,
    /// Outputs other modules registered (`ndi.register_output`), by NDI name.
    foreign: Mutex<HashMap<String, Arc<dyn crate::outputs::Sink>>>,
    /// The settings the NDI runtime started with; `None` until it has (a change after that needs a restart).
    applied: Mutex<Option<Value>>,
    pub changes: Arc<Changes>,
    pool: Arc<Pool>,
    analysis: Arc<Analyzer>,
    open: Mutex<HashMap<String, Open>>,
    health: Mutex<HashMap<String, String>>,
    viewers: Viewers,
    /// Room panels' video, apart so that they never take a browser's place.
    panels: Viewers,
    multiviews: Multiviews,
    pub watch: Watch,
    pages: Outputs,
    listeners: crate::listen::Listeners,
    tests: Tests,
    maker: Arc<dyn Maker>,
    driver: Mutex<Option<Arc<Driver>>>,
    driver_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    router: Mutex<Option<Router>>,
    running: AtomicBool,
    scanning: AtomicBool,
    last_scan: Mutex<f64>,
    via_server: AtomicU64,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    health_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    error: Mutex<String>,
    /// Held from reading the settings to keeping what was written, so of two saves neither loses the other.
    saving: Mutex<()>,
}

fn now_secs() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

impl Service {
    pub fn new(host: Host, settings: Value) -> Self {
        Self::with_pool(host, settings, None)
    }

    /// A service whose receivers are opened by `pool` (a test gives its own); `None` uses the NDI runtime.
    pub fn with_pool(host: Host, settings: Value, pool: Option<Arc<Pool>>) -> Self {
        Self::with_parts(host, settings, pool, Arc::new(outputs::Real))
    }

    /// A service whose page outputs are drawn and sent by `maker` (a test gives its own).
    pub fn with_parts(host: Host, settings: Value, pool: Option<Arc<Pool>>, maker: Arc<dyn Maker>) -> Self {
        let changes = Arc::new(Changes::default());
        let analysis = Arc::new(Analyzer::new(relay_core::paths::state_dir().join("ndi").join("analysis")));
        let seen: Arc<Mutex<BTreeMap<String, Seen>>> = Arc::default();
        // Only what the last scan saw: an older address may be another sender's now, or nobody's.
        let known: Known = Arc::new({
            let seen = Arc::clone(&seen);
            move |name| seen.lock().ok()?.get(name).filter(|r| r.missed == 0).and_then(|r| source_info(&r.found))
        });
        let pool = pool.unwrap_or_else(|| Pool::new(Arc::clone(&changes), Some(Arc::clone(&analysis)), known));
        let clean = settings::clean_settings(&settings);
        let first = Limits::from_settings(&clean);
        let kept_limits = Arc::new(Mutex::new(first));
        let shared = Arc::new(Mutex::new(clean));
        let limits: Arc<dyn Fn() -> Limits + Send + Sync> = Arc::new({
            let kept = Arc::clone(&kept_limits);
            move || kept.lock().map_or(first, |l| *l)
        });
        let viewers = Viewers::new(Arc::clone(&pool), Arc::clone(&limits));
        // A panel's picture is its own size at its own rate and quality; only the number of feeds is a limit here.
        // 33, not 30: a 30 fps source's frames are not evenly spaced, and a limit of exactly its rate drops the early ones.
        let panels = Viewers::new(Arc::clone(&pool), Arc::new(|| Limits { fps: 33, width: 1280, quality: 50, max: settings::MAX_PANEL_VIDEO, low: false }));
        let multiviews = Multiviews::new(Env {
            pool: Arc::clone(&pool),
            analysis: Arc::clone(&analysis),
            limits,
            settings: Arc::new({
                let shared = Arc::clone(&shared);
                move || shared.lock().map_or_default(|s| s.clone())
            }),
            clock: Arc::new({
                let host = host.clone();
                move || local_clock(&host)
            }),
            cameras: Arc::new({
                let host = host.clone();
                move || host.using::<relay_core::caps::TallyCap>(relay_core::caps::TALLY).map_or_default(|t| t.0.cameras())
            }),
            service_start: Arc::new({
                let host = host.clone();
                move || host.using::<relay_core::caps::PlanCap>(relay_core::caps::PLAN).and_then(|p| (p.starts_at)())
            }),
            now: Arc::new(now_secs),
            lent: Arc::new({
                let host = host.clone();
                move |source, width, height| {
                    let (module, key) = source.split_once(':')?;
                    let lender = host.using::<Pictures>(&format!("{PICTURES}{module}"))?;
                    Some(((lender.open)(key, width, height)?, (lender.tally)(key)))
                }
            }),
        });
        let kept = Arc::clone(&maker);
        let tests = Tests::new(testpatterns::Deps {
            maker: Arc::clone(&maker),
            settings: Arc::new({
                let shared = Arc::clone(&shared);
                move || shared.lock().map_or_default(|s| s.clone())
            }),
            folder: Arc::new(|| relay_core::paths::state_dir().join("ndi")),
            clock: Arc::new({
                let host = host.clone();
                move || local_clock(&host)
            }),
            notify: Arc::new({
                let changes = Arc::clone(&changes);
                move || changes.bump()
            }),
        });
        let pages = Outputs::new(outputs::Deps {
            maker,
            settings: Arc::new({
                let shared = Arc::clone(&shared);
                move || shared.lock().map_or_default(|s| s.clone())
            }),
            config: Arc::new({
                let host = host.clone();
                move |key| host.settings(key)
            }),
            providers: Arc::new({
                let host = host.clone();
                move || host.using_all::<PageOutputs>(NDI_OUTPUTS).into_iter().flat_map(|(_, p)| (p.0)()).collect()
            }),
            base: Arc::new({
                let host = host.clone();
                move || format!("http://127.0.0.1:{}", if host.viewer_port() == 0 { 80 } else { host.viewer_port() })
            }),
            notify: Arc::new({
                let changes = Arc::clone(&changes);
                move || changes.bump()
            }),
        });
        Self {
            net: host.net().clone(),
            host,
            settings: shared,
            limits: kept_limits,
            changes,
            pool,
            analysis,
            open: Mutex::default(),
            health: Mutex::default(),
            viewers,
            panels,
            multiviews,
            watch: Watch::new(),
            pages,
            listeners: crate::listen::Listeners::default(),
            tests,
            maker: kept,
            driver: Mutex::default(),
            driver_task: Mutex::default(),
            router: Mutex::default(),
            seen,
            servers: Mutex::default(),
            bridge_status: Mutex::new(json!({})),
            foreign: Mutex::default(),
            applied: Mutex::default(),
            running: AtomicBool::new(false),
            scanning: AtomicBool::new(false),
            last_scan: Mutex::new(0.0),
            via_server: AtomicU64::new(0),
            task: Mutex::default(),
            health_task: Mutex::default(),
            error: Mutex::default(),
            saving: Mutex::default(),
        }
    }

    /// Where this module picks the named schedule `named`, for the Schedules page's "used by".
    pub fn schedule_users(&self, named: &str) -> Vec<Value> {
        let picked = self.settings()["watch"]["schedule"].as_str().unwrap_or("").to_owned();
        let same = !picked.is_empty() && relay_core::schedules::ref_id(&picked).unwrap_or(&picked) == relay_core::schedules::ref_id(named).unwrap_or(named);
        if same { vec![json!({"where": "NDI", "what": "Watching the sources the booth relies on"})] } else { Vec::new() }
    }

    /// What the receivers have measured.
    pub fn analyzer(&self) -> &Analyzer {
        &self.analysis
    }

    pub fn settings(&self) -> Value {
        self.settings.lock().map_or(Value::Null, |s| s.clone())
    }

    /// Write the SDK config and point the SDK at it, then load the runtime; the scan loop begins when it loaded.
    pub fn start(self: &std::sync::Arc<Self>) -> Result<(), AppError> {
        let folder = relay_core::paths::state_dir().join("ndi");
        if std::fs::create_dir_all(&folder).is_ok() {
            let cfg = settings::sdk_config(&self.settings());
            let _ = std::fs::write(folder.join("ndi-config.v1.json"), serde_json::to_vec_pretty(&cfg).unwrap_or_default());
            if std::env::var_os("NDI_CONFIG_DIR").is_none() {
                // SAFETY: set once at module start, before any thread reads it through the NDI runtime, which is not loaded yet.
                unsafe { std::env::set_var("NDI_CONFIG_DIR", &folder) };
            }
        }
        if let Err(why) = relay_ndi::api() {
            tracing::info!("NDI runtime load failed: {why}");
            if let Ok(mut e) = self.error.lock() {
                NO_RUNTIME.clone_into(&mut e);
            }
            return Err(AppError::new(ErrorCode::Unavailable).because("the NDI runtime is not installed"));
        }
        if let Ok(mut a) = self.applied.lock() {
            *a = Some(LOADED_WITH.get_or_init(|| settings::sdk_keys(&self.settings())).clone());
        }
        self.running.store(true, Ordering::SeqCst);
        self.start_router();
        self.start_bus();
        let pages = Arc::clone(self);
        tokio::spawn(async move { pages.pages.sync().await });
        let t = Arc::clone(self);
        tokio::task::spawn_blocking(move || t.tests.sync());
        let me = std::sync::Arc::clone(self);
        let shutdown = self.host.shutdown.clone();
        let handle = tokio::spawn(async move {
            loop {
                me.scan().await;
                let wait = me.settings()["interval"].as_u64().unwrap_or(15);
                tokio::select! {
                    () = shutdown.wait() => break,
                    () = tokio::time::sleep(std::time::Duration::from_secs(wait)) => {}
                }
            }
        });
        let me = std::sync::Arc::clone(self);
        let shutdown = self.host.shutdown.clone();
        let health = tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = shutdown.wait() => break,
                    () = tokio::time::sleep(std::time::Duration::from_secs(2)) => {}
                }
                if me.pages.stale() {
                    me.pages.sync().await;
                }
                let me2 = std::sync::Arc::clone(&me);
                let _ = tokio::task::spawn_blocking(move || {
                    if me2.tests.stale() {
                        me2.tests.sync();
                    }
                    me2.health_tick();
                })
                .await;
            }
        });
        if let Ok(mut t) = self.task.lock() {
            *t = Some(handle);
        }
        if let Ok(mut t) = self.health_task.lock() {
            *t = Some(health);
        }
        Ok(())
    }

    pub async fn stop(self: &Arc<Self>) {
        self.running.store(false, Ordering::SeqCst);
        let task = self.task.lock().ok().and_then(|mut t| t.take());
        if let Some(t) = task {
            t.abort();
            let _ = t.await;
        }
        self.stop_router();
        self.stop_bus().await;
        let health = self.health_task.lock().ok().and_then(|mut t| t.take());
        if let Some(t) = health {
            t.abort();
            let _ = t.await;
        }
        self.pages.close().await;
        // Each of these joins threads, which can take seconds.
        let me = Arc::clone(self);
        let _ = tokio::task::spawn_blocking(move || {
            me.tests.close();
            me.watch.stop();
            me.close_analyses();
            me.multiviews.close_all();
            me.viewers.close_all();
            me.panels.close_all();
            me.pool.close_all();
            relay_ndi::find::close();
        })
        .await;
        self.analysis.clear();
        if let Ok(mut s) = self.seen.lock() {
            s.clear();
        }
        if let Ok(mut s) = self.servers.lock() {
            s.clear();
        }
        if let Ok(mut b) = self.bridge_status.lock() {
            *b = json!({});
        }
        self.bump();
    }

    /// Whether `source` is on the list and online.
    pub fn known(&self, source: &str) -> bool {
        self.seen.lock().is_ok_and(|s| s.get(source).is_some_and(|r| self.online(source, r)))
    }

    fn online(&self, name: &str, r: &Seen) -> bool {
        r.missed < GONE_AFTER || analysis::now() - r.found_at < GONE_AFTER_S || self.analysis.heard(name, HEARD_S)
    }

    // ------------------------------------------------------------------------------------- analysis (#300)
    /// Start (or keep) analysing a source: a receiver is held for it, and its scopes and meters are computed while the page keeps asking.
    /// Returns the analysis key, or `None` when it cannot be received.
    pub fn analysis_open(&self, source: &str, low: bool) -> Option<String> {
        let key = if low { format!("{source}{LOW}") } else { source.to_owned() };
        let until = analysis::now() + ANALYSIS_HOLD_S;
        let mut open = self.open.lock().ok()?;
        if let Some(cur) = open.get_mut(&key) {
            cur.expires = until;
            return Some(key);
        }
        let lease = self.pool.acquire(source, low, None, None)?;
        open.insert(key.clone(), Open { _lease: lease, expires: until });
        drop(open);
        self.analysis.watch(&key, true);
        Some(key)
    }

    pub fn analysis_is_open(&self, key: &str) -> bool {
        self.open.lock().is_ok_and(|o| o.contains_key(key))
    }

    pub fn analysis_close(&self, key: &str) {
        let gone = self.open.lock().ok().and_then(|mut o| o.remove(key));
        if gone.is_some() {
            self.analysis.watch(key, false);
        }
    }

    pub fn close_analyses(&self) {
        let keys: Vec<String> = self.open.lock().map_or_default(|o| o.keys().cloned().collect());
        for k in keys {
            self.analysis_close(&k);
        }
    }

    pub fn analysis_snapshot(&self, key: &str, want_scopes: bool) -> Value {
        let source = key.strip_suffix(LOW).unwrap_or(key);
        let rec = self.sources().into_iter().find(|s| s["name"] == source).unwrap_or(Value::Null);
        let mut out = self.analysis.snapshot(key, source, &rec, want_scopes);
        out["source"] = json!(source);
        out["low"] = json!(key.ends_with(LOW));
        out
    }

    /// Close analyses the page stopped asking for, and tell the page when a source's health changed.
    pub fn health_tick(&self) {
        let at = analysis::now();
        self.watch.tick(at, self);
        let expired: Vec<String> = self.open.lock().map_or_default(|o| o.iter().filter(|(_, v)| v.expires < at).map(|(k, _)| k.clone()).collect());
        for k in expired {
            self.analysis_close(&k);
        }
        let seen: HashMap<String, String> = self.sources().into_iter().map(|s| (s["name"].as_str().unwrap_or("").to_owned(), s["health"].as_str().unwrap_or("").to_owned())).collect();
        let changed = self.health.lock().is_ok_and(|mut h| {
            let differs = *h != seen;
            if differs {
                *h = seen;
            }
            differs
        });
        if changed {
            self.bump();
        }
    }

    /// Sources the booth plainly relies on: those with a camera number and those in a multiview box.
    fn auto_names(&self) -> Vec<String> {
        let s = self.settings();
        let mut names: Vec<String> = s["tally"].as_object().map_or_default(|t| t.keys().cloned().collect());
        for mv in s["multiviews"].as_array().into_iter().flatten() {
            for b in mv["boxes"].as_array().into_iter().flatten() {
                if let Some(src) = b["source"].as_str().filter(|x| b["kind"] == "source" && !x.is_empty()) {
                    if !names.iter().any(|n| n == src) {
                        names.push(src.to_owned());
                    }
                }
            }
        }
        // Another module's pictures are not sources discovery can find.
        names.retain(|n| !crate::multiview::is_lent(n));
        names
    }

    /// The Schedules page's schedules, for the watch card's "Only during" list: `[{"ref", "name"}]`.
    /// Whether the Schedules page has a schedule `named` (a ref or an id).
    pub fn schedule_exists(&self, named: &str) -> bool {
        self.host.settings("schedules").is_some_and(|all| relay_core::schedules::find(&all, named).is_some())
    }

    fn named_schedules(&self) -> Value {
        let all = self.host.settings("schedules").filter(Value::is_array).unwrap_or_else(|| json!([]));
        json!(all.as_array().into_iter().flatten().filter(|s| s["enabled"] == true).map(|s| json!({"ref": format!("schedule:relay:{}", s["id"].as_str().unwrap_or("")), "name": s["name"].as_str().filter(|n| !n.is_empty()).map_or_else(|| relay_core::schedules::summary(s), str::to_owned)})).collect::<Vec<_>>())
    }

    /// The source's saved label, or `None` when it is gone from the list (offline too long) or was never seen.
    fn offline_label(&self, source: &str) -> Option<String> {
        let seen = self.seen.lock().ok()?;
        match seen.get(source) {
            Some(r) if self.online(source, r) => None,
            Some(r) => Some(if r.found.source.is_empty() { source.to_owned() } else { r.found.source.clone() }),
            None => Some(source.to_owned()),
        }
    }

    // ------------------------------------------------------------------------------------------ core routes (#544)
    fn routes(&self) -> Option<Arc<dyn Routes>> {
        self.host.using::<RoutesCap>(ROUTES).map(|c| Arc::clone(&c.0))
    }

    pub fn router(&self) -> Option<Router> {
        self.router.lock().ok().and_then(|r| r.clone())
    }

    /// Save changes to the settings: merged into what is saved, made safe, and written. When they cannot be written nothing changes, so
    /// that nothing is in use that a restart would lose.
    pub fn save_settings(&self, changes: &Value) -> Result<(), AppError> {
        let _one = self.saving.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut cur = self.settings();
        if let (Some(o), Some(c)) = (cur.as_object_mut(), changes.as_object()) {
            for (k, v) in c {
                // The watch settings arrive one at a time: each goes over the saved ones.
                match (o.get_mut(k).and_then(Value::as_object_mut), v.as_object()) {
                    (Some(saved), Some(sent)) if k == "watch" => saved.extend(sent.clone()),
                    _ => {
                        o.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        let clean = settings::clean_settings(&cur);
        if let Err(e) = self.host.save_settings("ndi", &clean) {
            tracing::warn!("the NDI settings could not be saved");
            return Err(e);
        }
        if let Ok(mut s) = self.settings.lock() {
            *s = clean.clone();
            if let Ok(mut l) = self.limits.lock() {
                *l = Limits::from_settings(&clean);
            }
        }
        // Open multiviews take the change; off the runtime, for stopping one joins its thread.
        let multiviews = self.multiviews.clone();
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => drop(rt.spawn_blocking(move || multiviews.sync())),
            Err(_) => multiviews.sync(),
        }
        // Other pages waiting on the state see the change now.
        self.bump();
        Ok(())
    }

    /// Every source seen online (a source) and each of Relay's own routed outputs (a destination): the video channels NDI has now.
    pub fn gear_list(&self) -> Vec<Value> {
        let mut found: Vec<Value> = self
            .sources()
            .iter()
            .filter(|s| s["online"] == true)
            .map(|s| json!({"key": format!("src:{}", s["name"].as_str().unwrap_or("")), "kind": "video", "direction": "source",
                            "gear_name": if s["source"].as_str().is_some_and(|x| !x.is_empty()) { s["source"].clone() } else { s["name"].clone() }}))
            .collect();
        found.extend(self.tests.names().into_iter().chain(self.pages.names()).chain(self.foreign.lock().map_or_default(|f| f.keys().cloned().collect::<Vec<_>>())).map(|n| json!({"key": format!("out:{n}"), "kind": "video", "direction": "destination", "gear_name": n})));
        found.extend(self.settings()["router_outputs"].as_array().into_iter().flatten().map(|r| {
            json!({"key": format!("route:{}", r["id"].as_str().unwrap_or("")), "kind": "video", "direction": "destination", "gear_name": router::ndi_name(r["name"].as_str().unwrap_or(""))})
        }));
        found
    }

    /// Tell core the video channels NDI has changed (#542).
    pub async fn report_channels(&self) {
        if let Some(routes) = self.routes() {
            routes.report(router::KEY, self.gear_list()).await;
        }
    }

    fn start_router(self: &Arc<Self>) {
        let Some(routes) = self.routes() else {
            tracing::info!("NDI routing is not available: the server has no core routes (its audio bus is not running)");
            return;
        };
        let (weak, w2, w3, w4, w5) = (Arc::downgrade(self), Arc::downgrade(self), Arc::downgrade(self), Arc::downgrade(self), Arc::downgrade(self));
        let router = Router::new(Deps {
            routes: Arc::clone(&routes),
            backend: Arc::new(router::Runtime),
            settings: Arc::new(move || weak.upgrade().map_or(Value::Null, |s| s.settings())),
            save: Arc::new(move |c| w2.upgrade().is_some_and(|s| s.save_settings(&c).is_ok())),
            notify: Arc::new(move || {
                if let Some(s) = w3.upgrade() {
                    s.bump();
                }
            }),
            running: Arc::new(move || w4.upgrade().is_some_and(|s| s.running())),
            report: Arc::new(move || {
                let w = std::sync::Weak::clone(&w5);
                Box::pin(async move {
                    if let Some(s) = w.upgrade() {
                        s.report_channels().await;
                    }
                })
            }),
        });
        routes.register(router::KEY, router.provider());
        if let Ok(mut r) = self.router.lock() {
            *r = Some(router.clone());
        }
        tokio::spawn(async move { router.start().await });
    }

    /// Join the audio bus: NDI sound in and out of the 32 lanes. Needs the server's bus.
    fn start_bus(self: &Arc<Self>) {
        let Some(bus) = self.host.using::<LanesCap>(LANES).map(|c| Arc::clone(&c.0)) else {
            tracing::info!("NDI sound is not on the audio bus: the server is not running the bus");
            return;
        };
        let pool = Arc::clone(&self.pool);
        let listen = Arc::new(move |source: &str, cb: crate::pool::OnAudio| -> Option<Guard> {
            pool.acquire_audio(source, cb).map(|l| -> Guard { Box::new(l) })
        });
        let driver = Driver::new(bus, Arc::clone(&self.maker), listen);
        if let Ok(mut d) = self.driver.lock() {
            *d = Some(Arc::clone(&driver));
        }
        let shutdown = self.host.shutdown.clone();
        let handle = tokio::spawn(async move {
            loop {
                let d = Arc::clone(&driver);
                let _ = tokio::task::spawn_blocking(move || d.reconcile()).await;
                tokio::select! {
                    () = shutdown.wait() => break,
                    () = tokio::time::sleep(std::time::Duration::from_millis(500)) => {}
                }
            }
        });
        if let Ok(mut t) = self.driver_task.lock() {
            *t = Some(handle);
        }
    }

    async fn stop_bus(&self) {
        let task = self.driver_task.lock().ok().and_then(|mut t| t.take());
        if let Some(t) = task {
            t.abort();
            let _ = t.await;
        }
        let driver = self.driver.lock().ok().and_then(|mut d| d.take());
        if let Some(d) = driver {
            let _ = tokio::task::spawn_blocking(move || d.stop()).await;
        }
    }

    fn stop_router(&self) {
        let router = self.router.lock().ok().and_then(|mut r| r.take());
        if let Some(r) = router {
            r.stop();
            if let Some(routes) = self.routes() {
                routes.withdraw(router::KEY);
            }
        }
    }

    /// The snapshot with the router's routes and presets.
    pub async fn snapshot_full(&self) -> Value {
        let mut out = self.snapshot();
        out["router"] = match self.router() {
            Some(r) => r.snapshot().await,
            None => json!({"routes": [], "salvos": []}),
        };
        out["inputs"] = json!(self.inputs());
        out
    }

    /// What a routed output can be pointed at: every source seen.
    pub fn inputs(&self) -> Vec<Value> {
        self.sources()
            .iter()
            .map(|s| {
                let label = if s["source"].as_str().is_some_and(|x| !x.is_empty()) { format!("{} ({})", s["machine"].as_str().unwrap_or(""), s["source"].as_str().unwrap_or("")) } else { s["name"].as_str().unwrap_or("").to_owned() };
                json!({"name": s["name"], "label": label, "online": s["online"]})
            })
            .collect()
    }

    /// The NDI names of every source Relay is sending now (page outputs and test patterns), sorted.
    fn senders(&self) -> Vec<String> {
        let mut v = self.pages.names();
        v.extend(self.tests.names());
        v.extend(self.foreign.lock().map_or_default(|f| f.keys().cloned().collect::<Vec<_>>()));
        v.sort();
        v
    }

    pub fn open_viewer(&self, source: &str) -> Option<Arc<crate::viewer::Feed>> {
        self.viewers.open(source)
    }

    pub fn close_viewer(&self, feed: &Arc<crate::viewer::Feed>) {
        self.viewers.close(feed);
    }

    /// The sources panels may show, as `(number, source name)`.
    pub fn panel_videos(&self) -> Vec<(i64, String)> {
        let list = self.settings()["panel_video"].as_array().cloned().unwrap_or_default();
        list.iter().filter_map(|i| Some((i["n"].as_i64()?, i["source"].as_str()?.to_owned()))).collect()
    }

    pub fn open_panel(&self, source: &str, turn: u16) -> Option<Arc<crate::viewer::Feed>> {
        self.panels.open_glass(source, turn)
    }

    /// As `open_panel`, in the picture's own shape: the signage app fits it to its own window.
    pub fn open_panel_whole(&self, source: &str) -> Option<Arc<crate::viewer::Feed>> {
        self.panels.open(source)
    }

    pub fn close_panel(&self, feed: &Arc<crate::viewer::Feed>) {
        self.panels.close(feed);
    }

    /// Receive `source`'s pictures for another module (`ndi.subscribe`). `None` while not running or when it cannot be received.
    pub fn hook_subscribe(&self, source: &str, on_frame: relay_core::ndi::OnFrame) -> Option<relay_core::ndi::Unsubscribe> {
        if !self.running() {
            return None;
        }
        let cb: crate::pool::OnVideo = Arc::new(move |v: &relay_ndi::recv::Video| {
            on_frame(&relay_core::ndi::NdiFrame { width: v.width, height: v.height, fps: v.fps, fourcc: v.fourcc, data: &v.data });
        });
        let lease = self.pool.acquire(source, false, Some(Picture::every(cb)), None)?;
        Some(Box::new(move || drop(lease)))
    }

    /// An NDI source for another module to send to (`ndi.register_output`).
    pub fn hook_output(self: &Arc<Self>, name: &str, width: u32, height: u32, fps: f64) -> Option<Arc<dyn relay_core::ndi::NdiOutput>> {
        let name = squeeze(name).chars().take(80).collect::<String>();
        if !self.running() || name.is_empty() || self.senders().contains(&name) {
            return None;
        }
        let sink = self.maker.sink(&name, width as usize, height as usize, fps)?;
        self.foreign.lock().ok()?.insert(name.clone(), Arc::clone(&sink));
        self.bump();
        let me = Arc::clone(self);
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let again = Arc::clone(&me);
            rt.spawn(async move { again.report_channels().await });
        }
        Some(Arc::new(crate::hooks::Output { service: Arc::downgrade(&me), name, sink, closed: std::sync::atomic::AtomicBool::new(false) }))
    }

    /// A registered output was closed: its name is free when this returns. True when there is a change to report.
    pub(crate) fn output_closed(&self, name: &str) -> bool {
        let had = self.foreign.lock().ok().and_then(|mut f| f.remove(name)).is_some();
        if had {
            self.bump();
        }
        had
    }

    /// What the board widgets of NDI show now.
    pub fn board_data(&self, items: &[Value]) -> Value {
        let sources = if self.running() { self.sources() } else { Vec::new() };
        let cameras = self.host.using::<relay_core::caps::TallyCap>(relay_core::caps::TALLY).map_or_default(|t| t.0.cameras());
        crate::widgets::data(items, &sources, &self.settings()["tally"], &cameras)
    }

    /// The saved multiview with this id.
    pub fn multiview(&self, id: &str) -> Option<Value> {
        self.multiviews.get(id)
    }

    pub fn open_multiview(&self, id: &str) -> Option<Arc<crate::multiview::Compositor>> {
        self.multiviews.open(id)
    }

    pub fn close_multiview(&self, c: &Arc<crate::multiview::Compositor>) {
        self.multiviews.close(c);
    }

    pub fn audio_level(&self, source: &str) -> Option<f64> {
        self.analysis.audio_level(source)
    }

    pub fn audio_state(&self, source: &str) -> Value {
        self.analysis.audio_state(source)
    }

    pub fn reset_audio(&self, key: &str) -> bool {
        self.analysis.reset_audio(key)
    }

    pub fn start_recording(&self, key: &str, seconds: i64) -> Option<Arc<crate::analysis::Recording>> {
        self.analysis.record(key, seconds)
    }

    pub fn stop_recording(&self, key: &str) {
        self.analysis.stop_recording(key);
    }

    pub fn last_recording(&self, key: &str) -> Option<Arc<crate::analysis::Recording>> {
        self.analysis.last_recording(key)
    }

    /// The outputs as defined now (`id`, `name`, ...).
    pub fn page_defs(&self) -> Vec<Value> {
        self.pages.defs()
    }

    pub async fn sync_pages(&self) {
        self.pages.sync().await;
    }

    pub fn forget_test(&self, tid: &str) {
        self.tests.forget(tid);
    }

    pub fn sync_tests(&self) {
        self.tests.sync();
    }

    pub fn test_image_path(&self, tid: &str) -> std::path::PathBuf {
        self.tests.image_path(tid)
    }

    pub fn restart_test(&self, tid: &str) {
        self.tests.restart(tid);
    }

    /// Take one of the few places to listen to a source's sound; `false` when they are all taken.
    pub fn take_listener(&self) -> bool {
        self.listeners.take()
    }

    pub fn give_listener(&self) {
        self.listeners.give();
    }

    /// Hold the source's sound for one listener (blocks while the receiver opens).
    pub fn open_listen_stream(&self, source: &str, pick: Vec<usize>) -> Option<Arc<crate::listen::Stream>> {
        crate::listen::Stream::open(&self.pool, source, pick)
    }

    pub fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    fn bump(&self) {
        self.changes.bump();
    }

    /// Return when the version differs from `since`, or after `timeout`.
    pub async fn wait_change(&self, since: u64, timeout: std::time::Duration) {
        self.changes.wait(since, timeout).await;
    }

    pub async fn scan(&self) {
        let s = self.settings();
        self.scanning.store(true, Ordering::SeqCst);
        self.bump();
        let strings = |k: &str| -> Vec<String> { s[k].as_array().map_or_default(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()) };
        let (extra, groups, servers) = (strings("extra_ips"), strings("groups"), strings("servers"));
        let mdns = s["mdns"].as_bool().unwrap_or(true);
        let mut found = if mdns { discovery::visible(discovery::scan(&self.net, 2.5, &extra).await, &groups) } else { Vec::new() };
        let checked = self.check_servers(&servers).await;
        self.check_bridge().await;
        let reported = if !servers.is_empty() || !mdns { tokio::task::spawn_blocking(find_via_sdk).await.unwrap_or_default() } else { Vec::new() };
        self.scanning.store(false, Ordering::SeqCst);
        self.via_server.store(reported.len() as u64, Ordering::SeqCst);
        let have: Vec<String> = found.iter().map(|f| f.name.clone()).collect();
        found.extend(reported.into_iter().filter(|r| !have.contains(&r.name)));
        self.merge(found);
        if let Ok(mut l) = self.last_scan.lock() {
            *l = now_secs();
        }
        if let Ok(mut sv) = self.servers.lock() {
            *sv = checked;
        }
        self.report_channels().await;
        self.bump();
    }

    /// Is each discovery server answering on its TCP port?
    async fn check_servers(&self, servers: &[String]) -> Vec<Value> {
        // At once: each server that does not answer costs the whole timeout.
        futures_util::future::join_all(servers.iter().map(|sv| async move {
            let (host, port) = split_server(sv);
            let (ok, err) = match &self.net.connect_tcp(discovery::TRAFFIC, &host, port, std::time::Duration::from_millis(1500)).await {
                Ok(_) => (true, String::new()),
                Err(e) if e.to_string().len() < 160 && e.to_string() != "timed out" => (false, e.to_string()),
                Err(_) => (false, "Nothing answered on that address.".to_owned()),
            };
            json!({"server": sv, "reachable": ok, "error": err})
        }))
        .await
    }

    fn merge(&self, found: Vec<Found>) {
        self.merge_at(found, analysis::now());
    }

    /// Take one scan's finds, made at `at` on the analyzer's clock (a test back-dates it).
    pub fn merge_at(&self, found: Vec<Found>, at: f64) {
        let Ok(mut seen) = self.seen.lock() else { return };
        let names: Vec<String> = found.iter().map(|f| f.name.clone()).collect();
        for f in found {
            let old = seen.get(&f.name).cloned();
            seen.insert(f.name.clone(), Seen { missed: 0, found_at: at, width: old.as_ref().map_or(0, |o| o.width), height: old.as_ref().map_or(0, |o| o.height), fps: old.as_ref().map_or(0.0, |o| o.fps), audio_only: old.is_some_and(|o| o.audio_only), found: f });
        }
        for (n, rec) in seen.iter_mut() {
            if !names.contains(n) {
                rec.missed += 1;
            }
        }
    }

    /// Every source seen, offline ones too, ordered by machine then source name.
    pub fn sources(&self) -> Vec<Value> {
        let bridge: Vec<Value> = self.settings()["bridge"].as_array().cloned().unwrap_or_default();
        let users = self.pool.counts();
        let Ok(seen) = self.seen.lock() else { return Vec::new() };
        let mut out: Vec<Value> = seen
            .values()
            .map(|r| {
                let f = &r.found;
                let info = self.pool.info(&f.name);
                let health = self.analysis.health(&f.name);
                let (width, height, fps) = info.map_or((r.width, r.height, r.fps), |i| (i.width, i.height, i.fps));
                json!({"name": f.name, "machine": f.machine, "source": f.source, "host": f.host, "address": f.address, "port": f.port, "groups": f.groups,
                       "converter": f.converter.as_ref().map(|c| json!({"name": c.name, "source": c.source, "source_ip": c.source_ip})),
                       "width": width, "height": height, "fps": fps, "audio_only": r.audio_only || self.analysis.audio_only(&f.name), "online": self.online(&f.name, r),
                       "listeners": users.get(&f.name).copied().unwrap_or(0), "via_bridge": crate::bridge::via(&f.address, &bridge), "audio_channels": self.analysis.audio_channels(&f.name), "health": health.0, "health_why": health.1})
            })
            .collect();
        out.sort_by_key(|v| (v["machine"].as_str().unwrap_or("").to_lowercase(), v["source"].as_str().unwrap_or("").to_lowercase()));
        out
    }

    /// What other modules lend a multiview: `[{"source": "<module>:<key>", "name"}]`.
    fn lent_sources(&self) -> Vec<Value> {
        self.host.using_all::<Pictures>(PICTURES).into_iter()
            .flat_map(|(module, lender)| (lender.list)().into_iter().map(move |(key, name)| json!({"source": format!("{module}:{key}"), "name": name})))
            .collect()
    }

    /// Where the source called `name` was when last seen.
    pub fn source(&self, name: &str) -> Option<relay_ndi::find::SourceInfo> {
        self.seen.lock().ok()?.get(name).and_then(|r| source_info(&r.found))
    }

    pub fn snapshot(&self) -> Value {
        let available = relay_ndi::api().is_ok();
        let error = self.error.lock().map_or_default(|e| e.clone());
        json!({"version": self.changes.version(), "available": available, "error": if error.is_empty() && !available { NO_RUNTIME.to_owned() } else { error },
               "running": self.running(), "scanning": self.scanning.load(Ordering::SeqCst), "last_scan": self.last_scan.lock().map_or(0.0, |l| *l),
               "lent": self.lent_sources(), "sources": self.sources(), "settings": self.settings(),"servers": self.servers.lock().map_or_default(|s| s.clone()),
               "via_server": self.via_server.load(Ordering::SeqCst), "watch": self.watch.snapshot(&self.settings()["watch"], &self.auto_names()),
               "schedules": self.named_schedules(), "outputs": self.senders(), "pages": self.pages.status(), "tests": self.tests.status(), "pages_error": crate::render::available(),
               "bridge": crate::bridge::view(self.settings()["bridge"].as_array().map_or(&[], Vec::as_slice), &self.bridge_status.lock().map_or_default(|b| b.clone())),
               "restart_needed": self.restart_needed()})
    }

    /// True when the settings the NDI runtime reads once differ from what it started with.
    pub fn restart_needed(&self) -> bool {
        let applied = self.applied.lock().ok().and_then(|a| a.clone());
        applied.is_some_and(|a| a != settings::sdk_keys(&self.settings()))
    }

    /// Check each Bridge Host's port and remember the answer for the page.
    pub async fn check_bridge(&self) {
        let machines: Vec<Value> = self.settings()["bridge"].as_array().cloned().unwrap_or_default();
        let status = crate::bridge::check(&self.net, &machines).await;
        if let Ok(mut b) = self.bridge_status.lock() {
            *b = status;
        }
        self.bump();
    }

    pub fn health(&self) -> Health {
        if !self.running() {
            return NOT_RUNNING;
        }
        let src = self.sources();
        let down = self.servers.lock().is_ok_and(|s| s.iter().any(|x| x["reachable"] == false));
        if down {
            return Health::new(HealthState::Warn, "A discovery server is not answering");
        }
        if self.pages.failed() || self.tests.failed() || self.router().is_some_and(|r| r.failed()) {
            return Health::new(HealthState::Warn, "An NDI output is not sending");
        }
        if src.is_empty() {
            return Health::new(HealthState::Ok, "No sources found yet");
        }
        Health::new(HealthState::Ok, "Sources found")
    }
}

/// Sources the NDI runtime reports (it talks to the discovery servers), in the same shape as mDNS finds.
fn find_via_sdk() -> Vec<Found> {
    let Ok(got) = relay_ndi::find::scan(3.0) else { return Vec::new() };
    got.into_iter()
        .take(MAX_FOUND_VIA_SDK)
        .map(|g| {
            let (machine, source) = discovery::split_instance(&g.name);
            Found { name: g.name.chars().take(160).collect(), machine, source, host: String::new(), address: g.address.chars().take(45).collect(), port: 0, groups: vec![], converter: None }
        })
        .collect()
}

/// What a receiver needs to connect straight to a found source: `None` unless an IPv4 address and port are known. mDNS gives the two
/// apart; the NDI runtime gives them as one "address:port".
fn source_info(f: &Found) -> Option<relay_ndi::find::SourceInfo> {
    let address = if f.port == 0 { f.address.parse::<SocketAddrV4>().ok()? } else { SocketAddrV4::new(f.address.parse().ok()?, f.port) };
    Some(relay_ndi::find::SourceInfo { name: f.name.clone(), address: address.to_string() })
}

/// The wall clock in the Relay time zone.
fn local_clock(host: &Host) -> Clock {
    let tz = relay_core::schedules::clean_zone(host.settings("timezone").as_ref().and_then(Value::as_str).unwrap_or("")).to_owned();
    let secs = now_secs() as i64;
    let (_, minute) = relay_core::schedules::local_of_utc(secs.div_euclid(60), &tz);
    Clock { secs_of_day: minute * 60 + secs.rem_euclid(60) }
}

impl Ctx for Service {
    fn settings(&self) -> Value {
        Service::settings(self)["watch"].clone()
    }

    fn auto(&self) -> Vec<String> {
        self.auto_names()
    }

    fn problems(&self, source: &str, sound: bool) -> Vec<(Kind, String)> {
        if let Some(label) = self.offline_label(source) {
            return vec![(Kind::Offline, format!("{label} is offline"))];
        }
        let label = self.seen.lock().ok().and_then(|s| s.get(source).map(|r| if r.found.source.is_empty() { source.to_owned() } else { r.found.source.clone() })).unwrap_or_else(|| source.to_owned());
        let key = format!("{source}{LOW}");
        if self.analysis.get(&key).is_some_and(|t| !t.watch.load(Ordering::Relaxed)) {
            self.analysis.watch(&key, true);
        }
        let mut out = Vec::new();
        let (state, why) = self.analysis.health(&key);
        if state == "bad" {
            out.push((Kind::Frames, format!("{label}: {why}")));
        }
        if sound {
            let alarms = self.analysis.audio_alarms(&key);
            if alarms.contains(&"SILENCE") {
                out.push((Kind::Silence, format!("{label} has gone silent")));
            }
            if alarms.contains(&"CLIP") {
                out.push((Kind::Clipping, format!("{label} is clipping")));
            }
        }
        out
    }

    fn acquire(&self, source: &str) -> Option<Lease> {
        let lease = self.pool.acquire(source, true, None, None)?;
        self.analysis.watch(&format!("{source}{LOW}"), true);
        Some(lease)
    }

    fn in_service(&self, schedule: &str) -> bool {
        let all = self.host.settings("schedules").filter(Value::is_array).unwrap_or_else(|| json!([]));
        let tz = relay_core::schedules::clean_zone(self.host.settings("timezone").as_ref().and_then(Value::as_str).unwrap_or("")).to_owned();
        let planned = self.host.using::<relay_core::caps::PlanStartsCap>(relay_core::caps::PLAN_STARTS);
        let plan = |from: i64, to: i64| planned.as_ref().map_or_default(|p| (p.0)(from, to));
        relay_core::schedules::is_open_ref(&all, schedule, now_secs() as i64, &tz, Some(&plan))
    }

    fn changed(&self) {
        self.bump();
    }

    fn stage(&self, why: &str, on: bool) {
        use relay_core::caps::{AlertButtonsCap, ALERT_BUTTONS};
        let Some(alerts) = self.host.using::<AlertButtonsCap>(ALERT_BUTTONS) else { return };
        let button = alerts.0.buttons().into_iter().find(|(_, name)| relay_core::text::same_name(name, crate::watch::STAGE_BUTTON));
        let Some((id, _)) = button else {
            if on {
                tracing::info!("ndi: no stage alert button named {}, so the problem shows on the NDI page only ({why})", crate::watch::STAGE_BUTTON);
            }
            return;
        };
        if on {
            alerts.0.press(&id, "NDI");
        } else if alerts.0.is_on(&id) {
            alerts.0.cancel(&id);
        }
    }
}

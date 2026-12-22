//! The RF monitor's service: keeps one reader thread per SDR, turns what they read into mic status, dropout and
//! unknown-carrier alerts and history, and runs the things the operator asks for (sweeps, auto gain, the pre-service
//! check, clean frequencies, baselines, clips).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use relay_core::caps::{AlertButtonsCap, CrewNotify, WirelessReadings, ALERT_BUTTONS, CREW_NOTIFY, WIRELESS_READINGS};
use relay_core::text::same_name;
use relay_core::{Health, HealthState, Host};
use relay_rf::{analysis, imd, mics, rtltcp, sdr};
use serde_json::{json, Value};
use tokio::sync::{oneshot, Notify};
use tokio::task::JoinHandle;

use crate::crosscheck;
use crate::reader::{Clip, Cmd, Device, Mic, Opener, Radio, Reader, State};
use crate::settings;
use crate::store::{self, Store};
use crate::watch::{self, Change, Strangers};
use crate::KEY;

/// The traffic class a remote SDR's connection leaves by.
pub const TRAFFIC: &str = "rf_monitor";
const BY: &str = "RF monitor";
/// A reading older than this is no reading: the SDR is busy (a sweep), or gone.
const STALE: Duration = Duration::from_secs(3);
const TICK: Duration = Duration::from_millis(500);
/// History keeps a point every `TICKS_PER_POINT` ticks (2 s), at most `HISTORY` of them (an hour).
const TICKS_PER_POINT: u32 = 4;
const HISTORY: usize = 1800;
const EVENTS: usize = 100;
/// A sweep takes about ten seconds for a UHF band; anything over this is a stuck radio.
const SWEEP_WAIT: Duration = Duration::from_secs(120);
const COMMAND_WAIT: Duration = Duration::from_secs(60);
/// A carrier this close to a mic on the roster is that mic.
const ROSTER_NEAR_HZ: f64 = 150_000.0;
/// A sweep rises this far above the baseline (each against its own floor) to count as new.
const BASELINE_TOLERANCE_DB: f32 = 6.0;
/// Sweeps are drawn and stored in bins this wide.
const BIN_HZ: f64 = store::BASELINE_STEP_HZ;
/// A clean channel must be this far under the sweep's floor plus this margin.
const CLEAN_OVER_DB: f32 = 10.0;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn unix_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

/// The last sweep, binned.
#[derive(Clone)]
struct Last {
    at: u64,
    seconds: f64,
    points: Vec<(f64, f32)>,
}

impl Last {
    fn view(&self) -> Value {
        let floor = analysis::floor_of(&self.points);
        let peaks: Vec<Value> = analysis::peaks(&self.points, 10.0)
            .into_iter()
            .map(|p| json!({"mhz": (p.hz / 1e3).round() / 1e3, "dbfs": (p.dbfs * 10.0).round() / 10.0, "over": (p.over * 10.0).round() / 10.0}))
            .collect();
        let rows: Vec<Value> = self.points.iter().map(|(hz, v)| json!([(hz / 1e3).round() / 1e3, (f64::from(*v) * 10.0).round() / 10.0])).collect();
        json!({"at": self.at, "seconds": (self.seconds * 10.0).round() / 10.0, "floor": (floor * 10.0).round() / 10.0, "points": rows, "peaks": peaks})
    }
}

#[derive(Default)]
struct Held {
    watch: BTreeMap<String, watch::Mic>,
    history: BTreeMap<String, VecDeque<f32>>,
    ticks: u32,
    events: VecDeque<Value>,
    /// The alert button this module pressed, so it only ever stops its own.
    pressed: Option<String>,
    sweep: Option<Last>,
    strangers: Strangers,
    last_scan: Option<Instant>,
    preflight: Option<Value>,
    clipping: BTreeSet<String>,
}

pub struct Service {
    host: Host,
    open: Opener,
    store: Store,
    /// The server's runtime, for a reader thread that has to open a routed connection.
    runtime: Arc<OnceLock<tokio::runtime::Handle>>,
    t0: Instant,
    readers: Mutex<Vec<Arc<Reader>>>,
    applied: Mutex<Option<String>>,
    held: Mutex<Held>,
    task: Mutex<Option<JoinHandle<()>>>,
    again: Notify,
    /// A sweep, a scan or an auto-gain is running: only one at a time, since each takes the SDR over.
    busy: AtomicBool,
}

/// What opens a radio in the running server: a dongle on USB, or an `rtl_tcp` server over a routed connection.
pub fn usb_opener(host: Host, runtime: Arc<OnceLock<tokio::runtime::Handle>>) -> Opener {
    Arc::new(move |d: &Device| -> Result<Box<dyn Radio>, String> {
        if let Some((name, port)) = &d.remote {
            let runtime = runtime.get().ok_or("The server is not running yet")?;
            let stream = runtime.block_on(host.net().connect_tcp(TRAFFIC, name, *port, Duration::from_secs(3))).map_err(|e| e.message)?;
            let stream = stream.into_std().map_err(|e| e.to_string())?;
            return Ok(Box::new(rtltcp::Client::from_stream(stream, sdr::RATE)?));
        }
        let found = sdr::enumerate()?;
        let index = if d.serial.is_empty() { found.first() } else { found.iter().find(|f| f.serial == d.serial) };
        let index = index.map(|f| f.index).ok_or("No SDR found")?;
        Ok(Box::new(sdr::Sdr::open(index)?))
    })
}

fn devices(s: &Value) -> Vec<Device> {
    s["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| Device {
            id: d["id"].as_str().unwrap_or("").to_owned(),
            name: d["name"].as_str().unwrap_or("").to_owned(),
            remote: (d["source"] == "remote").then(|| (d["host"].as_str().unwrap_or("").to_owned(), u16::try_from(d["port"].as_u64().unwrap_or(1234)).unwrap_or(1234))),
            serial: d["serial"].as_str().unwrap_or("").to_owned(),
            gain: d["gain"].as_i64().and_then(|g| i32::try_from(g).ok()),
            ppm: d["ppm"].as_i64().and_then(|p| i32::try_from(p).ok()).unwrap_or(0),
        })
        .collect()
}

fn roster(s: &Value, device: &str) -> Vec<Mic> {
    s["mics"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["device"] == device)
        .map(|m| Mic { id: m["id"].as_str().unwrap_or("").to_owned(), hz: m["mhz"].as_f64().unwrap_or(0.0) * 1e6 })
        .collect()
}

fn round1(v: f32) -> f64 {
    (f64::from(v) * 10.0).round() / 10.0
}

impl Service {
    pub fn new(host: Host) -> Arc<Self> {
        let store = Store::new(relay_core::paths::state_dir().join("rf_monitor"));
        let runtime = Arc::new(OnceLock::new());
        let open = usb_opener(host.clone(), Arc::clone(&runtime));
        Self::build(host, open, store, runtime)
    }

    /// For a test: the radio it opens and the folder it keeps things in.
    pub fn with_parts(host: Host, open: Opener, store: Store) -> Arc<Self> {
        Self::build(host, open, store, Arc::new(OnceLock::new()))
    }

    fn build(host: Host, open: Opener, store: Store, runtime: Arc<OnceLock<tokio::runtime::Handle>>) -> Arc<Self> {
        Arc::new(Self {
            host,
            open,
            store,
            runtime,
            t0: Instant::now(),
            readers: Mutex::default(),
            applied: Mutex::default(),
            held: Mutex::default(),
            task: Mutex::default(),
            again: Notify::new(),
            busy: AtomicBool::new(false),
        })
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn settings(&self) -> Value {
        settings::clean(&self.host.settings(KEY).unwrap_or(Value::Null))
    }

    /// The runtime this was made in is the one `usb_opener` blocks on; `start` is called from it.
    pub fn start(self: &Arc<Self>) {
        let mut task = lock(&self.task);
        if task.is_some() {
            return;
        }
        let _ = self.runtime.set(tokio::runtime::Handle::current());
        let service = Arc::clone(self);
        *task = Some(tokio::spawn(async move {
            loop {
                let s = service.settings();
                service.sync_readers(&s).await;
                service.tick(&s).await;
                let _ = tokio::time::timeout(TICK, service.again.notified()).await;
            }
        }));
    }

    pub async fn stop(&self) {
        let task = lock(&self.task).take();
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
        self.stop_readers().await;
        self.press(false, "");
        *lock(&self.held) = Held::default();
        self.busy.store(false, Ordering::Relaxed);
    }

    /// The settings changed: look at them now.
    pub fn wake(&self) {
        self.again.notify_one();
    }

    async fn stop_readers(&self) {
        let old: Vec<Arc<Reader>> = std::mem::take(&mut *lock(&self.readers));
        *lock(&self.applied) = None;
        if !old.is_empty() {
            let _ = tokio::task::spawn_blocking(move || old.iter().for_each(|r| r.stop())).await;
        }
    }

    /// Readers are rebuilt when the devices or the roster change, and only then.
    async fn sync_readers(&self, s: &Value) {
        let print = json!([s["devices"], s["mics"]]).to_string();
        if lock(&self.applied).as_deref() == Some(print.as_str()) {
            return;
        }
        self.stop_readers().await;
        let fresh: Vec<Arc<Reader>> = devices(s)
            .into_iter()
            .map(|d| {
                let mics = roster(s, &d.id);
                Arc::new(Reader::spawn(d, mics, Arc::clone(&self.open)))
            })
            .collect();
        *lock(&self.readers) = fresh;
        *lock(&self.applied) = Some(print);
    }

    fn reader(&self, device: &str) -> Option<Arc<Reader>> {
        lock(&self.readers).iter().find(|r| r.device.id == device).cloned()
    }

    /// The first reader that is reading, or the named one.
    fn reading(&self, device: Option<&str>) -> Result<Arc<Reader>, &'static str> {
        let readers = lock(&self.readers).clone();
        let pick = match device {
            Some(id) => readers.into_iter().find(|r| r.device.id == id),
            None => readers.iter().find(|r| r.shared.status().state == State::Reading).cloned().or_else(|| readers.first().cloned()),
        };
        let reader = pick.ok_or("Add an SDR first.")?;
        if reader.shared.status().state == State::Reading {
            Ok(reader)
        } else {
            Err("That SDR is not reading. Check it is plugged in.")
        }
    }

    // --- levels, status, alerts ------------------------------------------------------------------------------------

    /// Each mic's fresh reading, if it has one.
    fn levels(&self, s: &Value) -> BTreeMap<String, (f32, f32)> {
        let mut out = BTreeMap::new();
        for m in s["mics"].as_array().into_iter().flatten() {
            let (Some(id), Some(device)) = (m["id"].as_str(), m["device"].as_str()) else { continue };
            if let Some(level) = self.reader(device).and_then(|r| r.shared.level(id)).filter(|l| l.at.elapsed() < STALE) {
                out.insert(id.to_owned(), (level.dbfs, level.floor));
            }
        }
        out
    }

    async fn tick(self: &Arc<Self>, s: &Value) {
        let now = self.t0.elapsed().as_secs_f64();
        let (margin, dropout) = (s["margin_db"].as_f64().unwrap_or(10.0) as f32, s["dropout_s"].as_f64().unwrap_or(5.0));
        let levels = self.levels(s);
        let mut said: Vec<(&'static str, String, String, Option<String>)> = Vec::new();
        let alarmed = {
            let mut held = lock(&self.held);
            let watched: Vec<String> = s["mics"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_owned)).collect();
            held.watch.retain(|k, _| watched.contains(k));
            held.history.retain(|k, _| watched.contains(k));
            held.ticks = held.ticks.wrapping_add(1);
            let record = held.ticks.is_multiple_of(TICKS_PER_POINT);
            for m in s["mics"].as_array().into_iter().flatten() {
                let Some(id) = m["id"].as_str() else { continue };
                let name = m["name"].as_str().unwrap_or("A mic");
                let over = levels.get(id).map(|(dbfs, floor)| dbfs - floor);
                if s["alerts_on"].as_bool().unwrap_or(true) {
                    let change = held.watch.entry(id.to_owned()).or_default().step(now, over, margin, dropout);
                    match change {
                        Some(Change::Dropout) => said.push(("dropout", name.to_owned(), format!("{name} has dropped out: no carrier at {:.3} MHz.", m["mhz"].as_f64().unwrap_or(0.0)), Some(id.to_owned()))),
                        Some(Change::Back) => said.push(("back", name.to_owned(), format!("{name} is back."), None)),
                        None => {}
                    }
                } else {
                    held.watch.remove(id);
                }
                if record {
                    if let Some(over) = over {
                        let line = held.history.entry(id.to_owned()).or_default();
                        line.push_back(over);
                        while line.len() > HISTORY {
                            line.pop_front();
                        }
                    }
                }
            }
            let at = unix();
            for (kind, name, text, _) in &said {
                held.events.push_front(json!({"at": at, "kind": kind, "name": name, "text": text}));
            }
            held.events.truncate(EVENTS);
            held.watch.values().any(|w| w.alarmed) || !held.strangers.active().is_empty()
        };
        for (kind, name, text, clip_for) in said {
            self.host.record(&format!("rf_monitor.{kind}"), &text, &name).await;
            if kind == "dropout" {
                self.page(s, &text);
                if let Some(id) = clip_for {
                    let me = Arc::clone(self);
                    tokio::spawn(async move { me.capture(&id).await });
                }
            }
        }
        self.press(alarmed && s["alerts_on"].as_bool().unwrap_or(true), s["button"].as_str().unwrap_or(""));
        self.scan_if_due(s);
    }

    /// Tell the people chosen in the settings, through Crew's notifications.
    fn page(&self, s: &Value, text: &str) {
        let ids: Vec<i64> = s["notify"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        if ids.is_empty() {
            return;
        }
        if let Some(cap) = self.host.using::<CrewNotify>(CREW_NOTIFY) {
            let future = (cap.0)(format!("RF monitor: {text}"), ids);
            tokio::spawn(future);
        }
    }

    fn press(&self, on: bool, button: &str) {
        let Some(buttons) = self.host.using::<AlertButtonsCap>(ALERT_BUTTONS) else { return };
        let mine = lock(&self.held).pressed.clone();
        match (on, mine) {
            (true, None) if !button.is_empty() => {
                let Some((id, _)) = buttons.0.buttons().into_iter().find(|(_, name)| same_name(name, button)) else { return };
                if !buttons.0.is_on(&id) {
                    buttons.0.press(&id, BY);
                    lock(&self.held).pressed = Some(id);
                }
            }
            (false, Some(id)) => {
                if buttons.0.is_on(&id) {
                    buttons.0.cancel(&id);
                }
                lock(&self.held).pressed = None;
            }
            _ => {}
        }
    }

    /// Keep a clip of the raw IQ around a dropout (#376).
    async fn capture(&self, mic: &str) {
        if !lock(&self.held).clipping.insert(mic.to_owned()) {
            return;
        }
        let s = self.settings();
        let found = s["mics"].as_array().into_iter().flatten().find(|m| m["id"] == mic).cloned();
        if let Some(m) = found {
            let reader = m["device"].as_str().and_then(|d| self.reader(d));
            if let Some(reader) = reader {
                let (tx, rx) = oneshot::channel();
                if reader.send(Cmd::Clip { mic: mic.to_owned(), reply: tx }) {
                    if let Ok(Ok(Ok(clip))) = tokio::time::timeout(COMMAND_WAIT, rx).await {
                        self.keep_clip(&m, &clip).await;
                    }
                }
            }
        }
        lock(&self.held).clipping.remove(mic);
    }

    async fn keep_clip(&self, mic: &Value, clip: &Clip) {
        let id = store::new_id("c", unix_ms());
        let meta = json!({"id": id, "at": unix(), "mic": mic["name"], "mhz": mic["mhz"], "center_hz": clip.center, "rate": clip.rate,
                          "format": "cu8", "bytes": clip.iq.len(), "before_bytes": clip.before});
        if let Err(e) = self.store.save_clip(&id, &meta, &clip.iq).await {
            tracing::warn!("rf_monitor clip: {e}");
        }
    }

    // --- scans: unknown carriers ----------------------------------------------------------------------------------

    fn scan_if_due(self: &Arc<Self>, s: &Value) {
        let every = Duration::from_secs(s["scan_min"].as_u64().unwrap_or(0) * 60);
        if every.is_zero() || !s["alerts_on"].as_bool().unwrap_or(true) {
            return;
        }
        let due = lock(&self.held).last_scan.is_none_or(|t| t.elapsed() >= every);
        if due && !self.busy.load(Ordering::Relaxed) && self.reading(None).is_ok() {
            lock(&self.held).last_scan = Some(Instant::now());
            let me = Arc::clone(self);
            tokio::spawn(async move { me.scan().await });
        }
    }

    /// Sweep the band and tell what is there that nobody expects.
    async fn scan(&self) {
        let s = self.settings();
        let Ok(found) = self.run_sweep(&s).await else { return };
        let strangers = self.strangers_in(&s, &found.points).await;
        let fresh = lock(&self.held).strangers.step(&strangers.iter().map(|p| p.hz).collect::<Vec<_>>());
        let at = unix();
        for hz in fresh {
            let over = strangers.iter().find(|p| (p.hz - hz).abs() < watch::SAME_HZ).map_or(0.0, |p| p.over);
            let text = format!("An unknown carrier at {:.3} MHz, {over:.0} dB above the floor.", hz / 1e6);
            lock(&self.held).events.push_front(json!({"at": at, "kind": "unknown", "name": "Unknown carrier", "text": text}));
            self.host.record("rf_monitor.unknown", &text, "Unknown carrier").await;
            self.page(&s, &text);
        }
        lock(&self.held).events.truncate(EVENTS);
    }

    /// Carriers in a sweep that are not a mic, not on the ignore list and (when a baseline is chosen) not in it.
    async fn strangers_in(&self, s: &Value, points: &[(f64, f32)]) -> Vec<analysis::Peak> {
        let over = s["unknown_db"].as_f64().unwrap_or(20.0) as f32;
        let mics: Vec<f64> = s["mics"].as_array().into_iter().flatten().filter_map(|m| m["mhz"].as_f64()).map(|f| f * 1e6).collect();
        let ignored: Vec<f64> = s["ignore_mhz"].as_array().into_iter().flatten().filter_map(Value::as_f64).map(|f| f * 1e6).collect();
        let mut candidates: Vec<analysis::Peak> = analysis::peaks(points, over)
            .into_iter()
            .filter(|p| mics.iter().all(|m| (m - p.hz).abs() >= ROSTER_NEAR_HZ) && ignored.iter().all(|i| (i - p.hz).abs() >= watch::SAME_HZ))
            .collect();
        if let Some(id) = s["baseline"].as_str().filter(|b| !b.is_empty()) {
            if let Some((_, base)) = self.store.baseline(id).await {
                let new = analysis::new_against(&base, points, over, BASELINE_TOLERANCE_DB);
                candidates.retain(|p| new.iter().any(|n| (n.hz - p.hz).abs() < analysis::MERGE_HZ));
            }
        }
        candidates
    }

    // --- things the operator asks for ------------------------------------------------------------------------------

    /// Sweep the saved band. Meters pause while it runs: the SDR can do one thing at a time.
    async fn run_sweep(&self, s: &Value) -> Result<Last, &'static str> {
        let (start, stop) = (s["band"]["start_mhz"].as_f64().unwrap_or(470.0), s["band"]["stop_mhz"].as_f64().unwrap_or(608.0));
        self.sweep_range(None, start, stop).await
    }

    async fn sweep_range(&self, device: Option<&str>, start_mhz: f64, stop_mhz: f64) -> Result<Last, &'static str> {
        if !(settings::LOW_MHZ..=settings::HIGH_MHZ).contains(&start_mhz) || !(settings::LOW_MHZ..=settings::HIGH_MHZ).contains(&stop_mhz) || stop_mhz <= start_mhz {
            return Err("Choose a band between 24 and 1766 MHz, with the start below the stop.");
        }
        if stop_mhz - start_mhz > settings::WIDEST_BAND_MHZ {
            return Err("That band is too wide to sweep. Choose 700 MHz or less.");
        }
        let reader = self.reading(device)?;
        if self.busy.swap(true, Ordering::Relaxed) {
            return Err("The SDR is busy with another sweep.");
        }
        let done = self.sweep_on(&reader, start_mhz, stop_mhz).await;
        self.busy.store(false, Ordering::Relaxed);
        done
    }

    async fn sweep_on(&self, reader: &Reader, start_mhz: f64, stop_mhz: f64) -> Result<Last, &'static str> {
        let (tx, rx) = oneshot::channel();
        let cmd = Cmd::Sweep { start: (start_mhz * 1e6) as u32, stop: (stop_mhz * 1e6) as u32, reply: tx };
        if !reader.send(cmd) {
            return Err("That SDR is not reading. Check it is plugged in.");
        }
        let swept = match tokio::time::timeout(SWEEP_WAIT, rx).await {
            Ok(Ok(Ok(sweep))) => sweep,
            Ok(Ok(Err(e))) => {
                tracing::warn!("rf_monitor sweep: {e}");
                return Err("The sweep failed. Check the SDR is still plugged in.");
            }
            _ => return Err("The sweep did not finish. Check the SDR is still plugged in."),
        };
        let last = Last { at: unix(), seconds: swept.seconds, points: analysis::bin(&swept.points, BIN_HZ) };
        lock(&self.held).sweep = Some(last.clone());
        Ok(last)
    }

    pub async fn sweep(&self, device: Option<&str>, band: Option<(f64, f64)>) -> Result<Value, &'static str> {
        let s = self.settings();
        let (start, stop) = band.unwrap_or_else(|| (s["band"]["start_mhz"].as_f64().unwrap_or(470.0), s["band"]["stop_mhz"].as_f64().unwrap_or(608.0)));
        let last = self.sweep_range(device, start, stop).await?;
        let mut view = last.view();
        let strangers = self.strangers_in(&s, &last.points).await;
        let found: Vec<Value> = strangers.iter().map(|p| json!({"mhz": (p.hz / 1e6 * 1e3).round() / 1e3, "over": round1(p.over)})).collect();
        if let Some(o) = view.as_object_mut() {
            o.insert("strangers".to_owned(), json!(found));
            o.insert("start_mhz".to_owned(), json!(start));
            o.insert("stop_mhz".to_owned(), json!(stop));
        }
        Ok(view)
    }

    /// The last sweep, for a page that was opened after it ran.
    pub fn last_sweep(&self) -> Value {
        lock(&self.held).sweep.as_ref().map_or(Value::Null, Last::view)
    }

    /// Set the highest gain that does not overload the tuner, and keep it in the SDR's settings.
    pub async fn auto_gain(&self, device: &str) -> Result<Value, &'static str> {
        let reader = self.reading(Some(device))?;
        let s = self.settings();
        let around = s["mics"].as_array().into_iter().flatten().find(|m| m["device"] == device).and_then(|m| m["mhz"].as_f64()).unwrap_or_else(|| {
            let (a, b) = (s["band"]["start_mhz"].as_f64().unwrap_or(470.0), s["band"]["stop_mhz"].as_f64().unwrap_or(608.0));
            f64::midpoint(a, b)
        });
        if self.busy.swap(true, Ordering::Relaxed) {
            return Err("The SDR is busy with a sweep.");
        }
        let (tx, rx) = oneshot::channel();
        let sent = reader.send(Cmd::AutoGain { around: (around * 1e6 + mics::OFFSET_HZ) as u32, reply: tx });
        let got = if sent { Some(tokio::time::timeout(COMMAND_WAIT, rx).await) } else { None };
        self.busy.store(false, Ordering::Relaxed);
        let gain = match got {
            Some(Ok(Ok(Ok(g)))) => g,
            Some(Ok(Ok(Err(e)))) => {
                tracing::warn!("rf_monitor auto gain: {e}");
                return Err("Auto gain failed. Check the SDR is still plugged in.");
            }
            _ => return Err("Auto gain did not finish. Check the SDR is still plugged in."),
        };
        let saved = self.host.update_settings(KEY, |all| {
            let mut next = settings::clean(all);
            if let Some(d) = next["devices"].as_array_mut().and_then(|ds| ds.iter_mut().find(|d| d["id"] == device)) {
                d["gain"] = json!(gain);
            }
            *all = next;
            Ok::<(), ()>(())
        });
        if saved.is_err() {
            return Err("The gain was set but could not be saved.");
        }
        self.wake(); // the saved gain is part of the device: the readers are rebuilt with it
        Ok(json!({"gain": gain, "gain_db": f64::from(gain) / 10.0}))
    }

    /// Read every mic fresh and say which pass: the check to run before the service (#365).
    pub async fn preflight(&self) -> Result<Value, &'static str> {
        let s = self.settings();
        if s["mics"].as_array().is_none_or(Vec::is_empty) {
            return Err("Add the mics to the roster first.");
        }
        let began = Instant::now();
        let limit = Duration::from_secs(10);
        loop {
            let levels = self.fresh_levels(&s, began);
            if levels.len() == s["mics"].as_array().map_or(0, Vec::len) || began.elapsed() > limit {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let levels = self.fresh_levels(&s, began);
        let margin = s["margin_db"].as_f64().unwrap_or(10.0) as f32;
        let mut results = Vec::new();
        for m in s["mics"].as_array().into_iter().flatten() {
            let id = m["id"].as_str().unwrap_or("");
            let name = m["name"].as_str().unwrap_or("A mic");
            let expected = m["expected_db"].as_f64().map(|e| e as f32);
            let (ok, why) = match levels.get(id) {
                None => (false, "The SDR gave no reading.".to_owned()),
                Some((dbfs, floor)) => {
                    let over = dbfs - floor;
                    if over < margin {
                        (false, format!("No carrier: {over:.0} dB above the floor, and {margin:.0} is needed."))
                    } else if expected.is_some_and(|e| over < e - 6.0) {
                        (false, format!("Weak: {over:.0} dB above the floor, expected about {:.0}.", expected.unwrap_or(0.0)))
                    } else {
                        (true, format!("{over:.0} dB above the floor."))
                    }
                }
            };
            results.push(json!({"id": id, "name": name, "mhz": m["mhz"], "position": m["position"], "ok": ok, "detail": why}));
        }
        let failed: Vec<&str> = results.iter().filter(|r| r["ok"] == false).filter_map(|r| r["name"].as_str()).collect();
        let report = json!({"at": unix(), "ok": failed.is_empty(), "mics": results});
        lock(&self.held).preflight = Some(report.clone());
        if !failed.is_empty() {
            self.page(&s, &format!("Pre-service check: no good signal from {}.", failed.join(", ")));
        }
        Ok(report)
    }

    fn fresh_levels(&self, s: &Value, since: Instant) -> BTreeMap<String, (f32, f32)> {
        let mut out = BTreeMap::new();
        for m in s["mics"].as_array().into_iter().flatten() {
            let (Some(id), Some(device)) = (m["id"].as_str(), m["device"].as_str()) else { continue };
            if let Some(l) = self.reader(device).and_then(|r| r.shared.level(id)).filter(|l| l.at > since) {
                out.insert(id.to_owned(), (l.dbfs, l.floor));
            }
        }
        out
    }

    /// Free channels for `count` more mics, away from every carrier in the last sweep and from the mics already in the
    /// roster, with no third-order intermodulation product on any of them (#368).
    pub fn clean_frequencies(&self, count: usize, spacing_khz: f64, guard_khz: f64) -> Result<Value, &'static str> {
        let held = lock(&self.held);
        let last = held.sweep.as_ref().ok_or("Sweep the band first: Relay picks channels from what it finds there.")?;
        let s = self.settings();
        let floor = analysis::floor_of(&last.points);
        let (start, stop) = (last.points.first().map_or(0.0, |p| p.0), last.points.last().map_or(0.0, |p| p.0));
        let fixed: Vec<f64> = s["mics"].as_array().into_iter().flatten().filter_map(|m| m["mhz"].as_f64()).map(|f| f * 1e6).filter(|f| (start..=stop).contains(f)).collect();
        let ignored: Vec<f64> = s["ignore_mhz"].as_array().into_iter().flatten().filter_map(Value::as_f64).map(|f| f * 1e6).collect();
        let occupied = |f: f64| {
            ignored.iter().any(|i| (i - f).abs() < watch::SAME_HZ) || analysis::level_near(&last.points, f, 100_000.0).is_some_and(|v| v > floor + CLEAN_OVER_DB)
        };
        let got = imd::pick_among(&fixed, start, stop, 25_000.0, count.clamp(1, 16), spacing_khz.clamp(100.0, 2000.0) * 1e3, guard_khz.clamp(25.0, 500.0) * 1e3, occupied);
        Ok(json!({"mhz": got.iter().map(|f| (f / 1e6 * 1e3).round() / 1e3).collect::<Vec<f64>>(), "asked": count}))
    }

    /// Learn the carriers that are not signals: run with the antenna unplugged, every peak is the dongle's own (#366).
    pub async fn learn_spurs(&self) -> Result<Value, &'static str> {
        let s = self.settings();
        let last = self.run_sweep(&s).await?;
        let peaks = analysis::peaks(&last.points, 10.0);
        let mut ignore: Vec<f64> = s["ignore_mhz"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
        for p in &peaks {
            let mhz = (p.hz / 1e3).round() / 1e3;
            if ignore.iter().all(|i| (i - mhz).abs() * 1e6 >= watch::SAME_HZ) {
                ignore.push(mhz);
            }
        }
        let saved = self.host.update_settings(KEY, |all| {
            let mut next = settings::clean(all);
            next["ignore_mhz"] = json!(ignore);
            *all = settings::clean(&next);
            Ok::<(), ()>(())
        });
        if saved.is_err() {
            return Err("The list could not be saved.");
        }
        lock(&self.held).strangers.clear();
        Ok(json!({"found": peaks.len(), "view": self.view()}))
    }

    pub async fn save_baseline(&self, name: &str) -> Result<Value, &'static str> {
        let last = lock(&self.held).sweep.clone().ok_or("Sweep the band first: a baseline is a sweep of the room.")?;
        let name: String = name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
        if name.is_empty() {
            return Err("Give the baseline a name, such as the room.");
        }
        let id = store::new_id("b", unix_ms());
        self.store.save_baseline(&id, &name, last.at, &last.points).await?;
        Ok(json!({"id": id, "name": name}))
    }

    /// What the last sweep has that the baseline did not.
    pub async fn compare(&self, id: &str) -> Result<Value, &'static str> {
        let last = lock(&self.held).sweep.clone().ok_or("Sweep the band first.")?;
        let (name, base) = self.store.baseline(id).await.ok_or("There is no such baseline.")?;
        let s = self.settings();
        let new = analysis::new_against(&base, &last.points, s["unknown_db"].as_f64().unwrap_or(20.0).min(15.0) as f32, BASELINE_TOLERANCE_DB);
        let found: Vec<Value> = new.iter().map(|i| json!({"mhz": (i.hz / 1e6 * 1e3).round() / 1e3, "dbfs": round1(i.dbfs), "rise_db": round1(i.rise_db)})).collect();
        let covered = base.first().zip(base.last()).map(|(a, b)| json!({"start_mhz": a.0 / 1e6, "stop_mhz": b.0 / 1e6}));
        Ok(json!({"baseline": name, "covers": covered, "new": found}))
    }

    /// Forget one mic's alarm (it is leaving the room), or every one's.
    pub fn forget(&self, mic: Option<&str>) {
        let mut held = lock(&self.held);
        if let Some(id) = mic {
            if let Some(w) = held.watch.get_mut(id) {
                w.forget();
            }
        } else {
            held.watch.values_mut().for_each(watch::Mic::forget);
            held.strangers.clear();
        }
        drop(held);
        self.wake();
    }

    /// The SDR against each receiver (#365).
    pub fn cross_check(&self) -> Value {
        let s = self.settings();
        let Some(cap) = self.host.using::<WirelessReadings>(WIRELESS_READINGS) else {
            return json!({"available": false, "findings": [], "offset_db": null});
        };
        let receivers = (cap.0)();
        let levels = self.levels(&s);
        let margin = s["margin_db"].as_f64().unwrap_or(10.0) as f32;
        let mut pairs = Vec::new();
        for m in s["mics"].as_array().into_iter().flatten() {
            let name = m["name"].as_str().unwrap_or("");
            let receiver = receivers.iter().find(|r| r["name"].as_str().is_some_and(|n| same_name(n, name)));
            pairs.push((
                name.to_owned(),
                m["mhz"].as_f64().unwrap_or(0.0),
                m["id"].as_str().and_then(|id| levels.get(id)).map(|(dbfs, floor)| crosscheck::Sdr { dbfs: *dbfs, over: dbfs - floor }),
                receiver.map(|r| crosscheck::Receiver { present: r["present"] == true, rf_dbm: r["rf_dbm"].as_i64() }),
            ));
        }
        let mics: Vec<crosscheck::Mic<'_>> = pairs.iter().map(|(name, mhz, sdr, receiver)| crosscheck::Mic { name, mhz: *mhz, sdr: *sdr, receiver: *receiver }).collect();
        let report = crosscheck::check(&mics, margin);
        json!({"available": true, "matched": pairs.iter().filter(|p| p.3.is_some()).count(), "findings": report.findings, "offset_db": report.offset_db})
    }

    // --- what the page shows ---------------------------------------------------------------------------------------

    /// Each mic's history as at most `points` values (dB over the floor), oldest first.
    pub fn history(&self, points: usize) -> Value {
        let held = lock(&self.held);
        let points = points.clamp(10, 300);
        let lines: BTreeMap<&String, Vec<f64>> = held
            .history
            .iter()
            .map(|(id, line)| {
                let per = line.len().div_ceil(points).max(1);
                let v: Vec<f32> = line.iter().copied().collect();
                (id, v.chunks(per).map(|c| round1(c.iter().sum::<f32>() / c.len() as f32)).collect())
            })
            .collect();
        let longest = held.history.values().map(VecDeque::len).max().unwrap_or(0);
        json!({"seconds_per_point": (longest.div_ceil(points).max(1) as u32) * TICKS_PER_POINT / 2, "lines": lines})
    }

    pub fn view(&self) -> Value {
        let s = self.settings();
        let levels = self.levels(&s);
        let margin = s["margin_db"].as_f64().unwrap_or(10.0);
        let held = lock(&self.held);
        let status_of = |id: &str| -> &'static str {
            let Some((dbfs, floor)) = levels.get(id) else { return "nosignal" };
            let w = held.watch.get(id);
            if w.is_some_and(|w| w.alarmed) {
                "dropout"
            } else if f64::from(dbfs - floor) >= margin {
                "on"
            } else if w.is_some_and(watch::Mic::heard) {
                "quiet"
            } else {
                "off"
            }
        };
        let mics: Vec<Value> = s["mics"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| {
                let id = m["id"].as_str().unwrap_or("");
                let level = levels.get(id);
                let mut out = m.clone();
                if let Some(o) = out.as_object_mut() {
                    o.insert("dbfs".to_owned(), json!(level.map(|l| round1(l.0))));
                    o.insert("floor".to_owned(), json!(level.map(|l| round1(l.1))));
                    o.insert("over".to_owned(), json!(level.map(|l| round1(l.0 - l.1))));
                    o.insert("status".to_owned(), json!(status_of(id)));
                    o.insert("heard".to_owned(), json!(held.watch.get(id).is_some_and(watch::Mic::heard)));
                }
                out
            })
            .collect();
        let readers = lock(&self.readers).clone();
        let device_rows: Vec<Value> = s["devices"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|d| {
                let status = readers.iter().find(|r| d["id"] == r.device.id.as_str()).map(|r| r.shared.status());
                let mut out = d.clone();
                if let Some(o) = out.as_object_mut() {
                    o.insert("state".to_owned(), json!(status.as_ref().map_or("searching", |st| match st.state {
                        State::Searching => "searching",
                        State::Reading => "reading",
                        State::Failed => "failed",
                    })));
                    o.insert("detail".to_owned(), json!(status.map_or("Starting.".to_owned(), |st| st.detail)));
                }
                out
            })
            .collect();
        let settings_view = json!({"band": s["band"], "alerts_on": s["alerts_on"], "dropout_s": s["dropout_s"], "margin_db": s["margin_db"], "unknown_db": s["unknown_db"],
                                   "scan_min": s["scan_min"], "button": s["button"], "notify": s["notify"], "ignore_mhz": s["ignore_mhz"], "baseline": s["baseline"]});
        json!({"devices": device_rows, "mics": mics, "settings": settings_view, "events": held.events, "strangers": held.strangers.active().iter().map(|f| (f / 1e6 * 1e3).round() / 1e3).collect::<Vec<f64>>(),
               "preflight": held.preflight, "busy": self.busy.load(Ordering::Relaxed), "gains": sdr::R820T_GAINS, "network": self.host.net().problem(TRAFFIC)})
    }

    /// The SDRs on this computer's USB bus, for the page's picker. Offload: it talks to the OS.
    pub async fn found() -> Vec<Value> {
        tokio::task::spawn_blocking(|| {
            sdr::enumerate()
                .unwrap_or_default()
                .into_iter()
                .map(|f| json!({"index": f.index, "name": format!("{} {}", f.manufacturer, f.product).trim(), "serial": f.serial}))
                .collect()
        })
        .await
        .unwrap_or_default()
    }

    pub fn test(&self) -> Value {
        let s = self.settings();
        if s["devices"].as_array().is_none_or(Vec::is_empty) {
            return json!({"ok": false, "detail": "Add an SDR first."});
        }
        let readers = lock(&self.readers).clone();
        let bad: Vec<String> = readers.iter().filter(|r| r.shared.status().state != State::Reading).map(|r| format!("{}: {}", r.device.name, r.shared.status().detail)).collect();
        if bad.is_empty() {
            json!({"ok": true, "detail": "Every SDR is reading."})
        } else {
            json!({"ok": false, "detail": bad.join(" ")})
        }
    }

    pub fn health(&self) -> Health {
        let readers = lock(&self.readers).clone();
        let held = lock(&self.held);
        if readers.is_empty() {
            Health::idle()
        } else if let Some(r) = readers.iter().find(|r| r.shared.status().state == State::Failed) {
            Health::owned(HealthState::Error, r.shared.status().detail)
        } else if held.watch.values().any(|w| w.alarmed) {
            Health::new(HealthState::Error, "A mic has dropped out.")
        } else if !held.strangers.active().is_empty() {
            Health::new(HealthState::Warn, "An unknown carrier is on the air.")
        } else if readers.iter().any(|r| r.shared.status().state == State::Searching) {
            Health::new(HealthState::Warn, "Looking for the SDR.")
        } else {
            Health::new(HealthState::Ok, "Reading.")
        }
    }

    /// For the network map: the SDRs and where they are.
    pub fn gear(&self) -> Value {
        let s = self.settings();
        let readers = lock(&self.readers).clone();
        let devices: Vec<Value> = s["devices"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|d| {
                let failed = readers.iter().any(|r| d["id"] == r.device.id.as_str() && r.shared.status().state == State::Failed);
                let mut device = json!({"name": d["name"], "kind": "other", "model": "RTL-SDR", "tags": ["RF monitor"], "identified_by": ["rtl_tcp"], "offline": failed});
                if d["source"] == "remote" {
                    let host = d["host"].as_str().unwrap_or("");
                    let key = if host.parse::<std::net::IpAddr>().is_ok() { "ip" } else { "host" };
                    if let Some(o) = device.as_object_mut() {
                        o.insert(key.to_owned(), json!(host));
                    }
                }
                device
            })
            .filter(|d| d.get("ip").is_some() || d.get("host").is_some())
            .collect();
        json!({"devices": devices})
    }
}

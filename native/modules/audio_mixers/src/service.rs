//! The Audio Mixers service (`service.py`): every desk the operator set up, its mirror and driver, and what the rest of Relay asks of them.
//!
//! * **Gear, channels and names.** Each desk's inputs are audio source channels and its mixes audio destination channels, offered through `gear.audio_mixers`
//!   and recorded by core on the desk's own gear, so the Planning Center board and the Network page see them. A rename on the Network page goes to the desk
//!   (`gear.rename.audio_mixers`) when its protocol takes names.
//! * **Routes.** A mix is a destination that mixes several inputs, each at its own send level (`core.routes`, [`RouteProvider`]).
//! * **Watchdog.** The operator saves a baseline (names, the mutes they tick, the scene). When the desk drifts from it without Relay doing it, one chosen person
//!   gets a crew notification that buzzes until read (`crew.notify`), once per difference.
//! * **Mic names from Planning Center.** With Planning Center on, the next service's mics (`plan.rundown_now`) give each board channel its person; the
//!   operator previews the names and confirms before any goes to the desk.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use relay_core::caps::{CrewNotify, RundownNow, CREW_NOTIFY, RUNDOWN_NOW};
use relay_core::future::BoxFuture;
use relay_core::routes::{ReadSource, RouteProvider, RoutesCap, WantedSource, ROUTES};
use relay_core::{AppError, Health, HealthState, Host};
use serde_json::{json, Map, Value};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::ah::{PREAMP_MAX_DB, PREAMP_MIN_DB};
use crate::drivers::{self, Cfg, Driver, Preamp, Tuning, NOT_CONNECTED, NO_ASSIGN, NO_NAMES, NO_PREAMPS, NO_SENDS, NO_SUCH_STRIP};
use crate::mirror::Mirror;
use crate::models::{clamp_db, clean_name, db_text, default_name, has_strip, model, parse_strip, wall, KINDS, OFF_DB, TESTED};
use crate::settings::clean_settings;

pub const KEY: &str = "audio_mixers";

const METER_EVERY: Duration = Duration::from_millis(200);
/// How long a written state stands in for a fresh one. Short, because not everything in it moves the version.
const SHARED_FOR: Duration = Duration::from_secs(1);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct DeskState {
    grace_until: f64,
    /// Relay recalled a scene: save what the desk shows as the baseline once it settles.
    rebase: bool,
    /// Watchdog differences already sent.
    told: BTreeSet<String>,
    /// When the desk was last reached, and the scene it was last known to be on.
    linked_at: Option<Instant>,
    scene: Option<i64>,
}

pub struct Desk {
    pub cfg: Cfg,
    /// The cleaned settings entry this desk was made from (a changed desk reconnects).
    pub raw: Value,
    pub mirror: Arc<Mirror>,
    pub driver: Arc<Driver>,
    st: Mutex<DeskState>,
}

impl Desk {
    pub fn id(&self) -> &str {
        &self.cfg.id
    }
}

pub struct Service {
    host: Host,
    tuning: Tuning,
    desks: Mutex<Vec<Arc<Desk>>>,
    version: watch::Sender<u64>,
    /// When a meter frame last counted as a change.
    metered: Mutex<Option<Instant>>,
    /// The state as last written out for the waiting pages, without and with the settings: `(version, when, body)`.
    shared: Mutex<[Option<(u64, Instant, Bytes)>; 2]>,
    running: AtomicBool,
    watcher: Mutex<Option<JoinHandle<()>>>,
    /// Something changed since the watcher last started comparing.
    watch_again: AtomicBool,
    /// One comparison at a time, so a difference is not sent by two of them.
    watching: tokio::sync::Mutex<()>,
    reloading: tokio::sync::Mutex<()>,
    me: Weak<Service>,
}

/// A desk strip named by `<desk id>:<strip>`.
type End = (Arc<Desk>, String);

impl Service {
    pub(crate) fn host(&self) -> &Host {
        &self.host
    }

    pub fn new(host: Host, tuning: Tuning) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            host,
            tuning,
            desks: Mutex::new(Vec::new()),
            version: watch::channel(0).0,
            metered: Mutex::new(None),
            shared: Mutex::new([None, None]),
            running: AtomicBool::new(false),
            watcher: Mutex::new(None),
            watch_again: AtomicBool::new(false),
            watching: tokio::sync::Mutex::new(()),
            reloading: tokio::sync::Mutex::new(()),
            me: std::sync::Weak::clone(me),
        })
    }

    // -- settings -----------------------------------------------------------------------------------------------------
    /// The waits a driver is given.
    pub fn tuning(&self) -> Tuning {
        self.tuning.clone()
    }

    pub fn settings(&self) -> Value {
        clean_settings(&self.host.settings(KEY).unwrap_or(Value::Null))
    }

    pub fn save(&self, changes: &Value) -> Result<Value, AppError> {
        self.edit(|s| {
            if let (Some(m), Some(c)) = (s.as_object_mut(), changes.as_object()) {
                for (k, v) in c {
                    m.insert(k.clone(), v.clone());
                }
            }
            true
        })
    }

    /// Change the settings as they are saved now, as one step, so two saves cannot undo each other. `change` must not read settings
    /// (see [`Host::update_settings`]); `false` saves nothing. The settings as they then are.
    ///
    /// # Errors
    /// The settings could not be written.
    pub fn edit(&self, change: impl FnOnce(&mut Value) -> bool) -> Result<Value, AppError> {
        let done = self.host.update_settings(KEY, |stored| {
            let mut s = clean_settings(stored);
            if !change(&mut s) {
                return Err(s);
            }
            *stored = clean_settings(&s);
            Ok(stored.clone())
        })?;
        Ok(done.unwrap_or_else(|as_they_are| as_they_are))
    }

    // -- life ---------------------------------------------------------------------------------------------------------
    pub async fn start(self: &Arc<Self>) {
        self.running.store(true, Ordering::SeqCst);
        self.reload().await;
    }

    pub async fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        // Wait for a reload under way, so it cannot put drivers back afterwards.
        let _one = self.reloading.lock().await;
        self.stop_desks().await;
    }

    /// Connect every desk again (the network port changed). Does nothing while the module is off.
    pub async fn restart(self: &Arc<Self>) {
        let _one = self.reloading.lock().await;
        if !self.running.load(Ordering::SeqCst) {
            return;
        }
        self.stop_desks().await;
        self.bring_up().await;
    }

    /// The caller holds `reloading`.
    async fn stop_desks(&self) {
        let desks: Vec<Arc<Desk>> = std::mem::take(&mut *lock(&self.desks));
        for d in &desks {
            d.driver.stop().await;
        }
        if let Some(t) = lock(&self.watcher).take() {
            t.abort();
        }
        self.bump();
    }

    /// Bring the running desks in line with the settings: a changed desk reconnects, a removed one stops.
    pub async fn reload(self: &Arc<Self>) {
        let _one = self.reloading.lock().await;
        if !self.running.load(Ordering::SeqCst) {
            return;
        }
        self.bring_up().await;
    }

    /// The caller holds `reloading`.
    async fn bring_up(self: &Arc<Self>) {
        let want: Vec<Value> = self.settings()["desks"].as_array().cloned().unwrap_or_default();
        let current: Vec<Arc<Desk>> = lock(&self.desks).clone();
        let mut kept = Vec::new();
        for d in current {
            if want.iter().any(|w| *w == d.raw) {
                kept.push(d);
            } else {
                d.driver.stop().await;
            }
        }
        let mut out = Vec::new();
        for w in &want {
            let id = w["id"].as_str().unwrap_or("");
            if let Some(d) = kept.iter().find(|d| d.id() == id) {
                out.push(Arc::clone(d));
                continue;
            }
            let Some(m) = w["model"].as_str().and_then(model) else { continue };
            let cfg = Cfg::from_value(w, m);
            let mirror = Mirror::new(m);
            let driver = drivers::make(cfg.clone(), Arc::clone(&mirror), self.host.net().clone(), self.tuning.clone());
            let desk = Arc::new(Desk { cfg, raw: w.clone(), mirror, driver, st: Mutex::new(DeskState::default()) });
            let me = std::sync::Weak::clone(&self.me);
            let weak = Arc::downgrade(&desk);
            desk.mirror.on_change(Arc::new(move |what: &str, _key: &str| {
                if let Some(s) = me.upgrade() {
                    if let ("link" | "scene", Some(desk)) = (what, weak.upgrade()) {
                        s.note_scene(&desk);
                    }
                    s.changed(what);
                }
            }));
            if !desk.cfg.host.is_empty() {
                desk.driver.start();
            }
            out.push(desk);
        }
        *lock(&self.desks) = out;
        self.bump();
    }

    /// Tell automation rules when the desk goes to another scene. The scene a desk reports soon after it is reached is where
    /// it already was, not a recall.
    fn note_scene(&self, desk: &Desk) {
        let (connected, now) = (desk.mirror.connected(), desk.mirror.scene());
        let recalled = {
            let mut st = lock(&desk.st);
            if !connected {
                (st.linked_at, st.scene) = (None, None);
                return;
            }
            let since = *st.linked_at.get_or_insert_with(Instant::now);
            let Some(n) = now.filter(|n| st.scene != Some(*n)) else { return };
            let known = st.scene.replace(n).is_some();
            (known || since.elapsed() >= self.tuning.watch_settle).then_some(n)
        };
        if let Some(n) = recalled {
            relay_core::automation::event(&self.host, "audio_mixers.scene", &format!("{}={n}", desk.cfg.name));
        }
    }

    fn changed(self: &Arc<Self>, what: &str) {
        // A desk sends its meters twenty times a second: the pages are told a few times a second.
        if what == "meter" {
            let mut last = lock(&self.metered);
            if last.is_some_and(|t| t.elapsed() < METER_EVERY) {
                return;
            }
            *last = Some(Instant::now());
        }
        self.bump();
        if matches!(what, "name" | "mute" | "scene" | "link") {
            self.watch_soon();
        }
    }

    /// Tell the pages and panels to look again.
    pub(crate) fn bump(&self) {
        self.version.send_modify(|v| *v += 1);
    }

    pub fn version(&self) -> u64 {
        *self.version.borrow()
    }

    pub fn versions(&self) -> watch::Receiver<u64> {
        self.version.subscribe()
    }

    /// `build`'s answer for this version, written once for all the pages waiting on it.
    pub fn shared_state(&self, manage: bool, build: impl FnOnce() -> Value) -> Bytes {
        let version = self.version();
        let mut held = lock(&self.shared);
        let [plain, full] = &mut *held;
        let slot = if manage { full } else { plain };
        if let Some((v, at, body)) = slot {
            if *v == version && at.elapsed() < SHARED_FOR {
                return body.clone();
            }
        }
        let body = Bytes::from(build().to_string());
        *slot = Some((version, Instant::now(), body.clone()));
        body
    }

    pub fn desks(&self) -> Vec<Arc<Desk>> {
        lock(&self.desks).clone()
    }

    pub fn desk(&self, id: &str) -> Option<Arc<Desk>> {
        lock(&self.desks).iter().find(|d| d.id() == id).cloned()
    }

    pub fn health(&self) -> Health {
        let mut desks = self.desks();
        if desks.is_empty() {
            return Health::new(HealthState::Idle, "No desk set up");
        }
        desks.retain(|d| !d.cfg.host.is_empty());
        if desks.is_empty() {
            return Health::new(HealthState::Idle, "No desk has an address yet");
        }
        let down: Vec<&str> = desks.iter().filter(|d| !d.driver.connected()).map(|d| d.cfg.name.as_str()).collect();
        if down.is_empty() {
            let n = desks.len();
            return Health::owned(HealthState::Ok, format!("{n} desk{} connected", if n == 1 { "" } else { "s" }));
        }
        let state = if down.len() == desks.len() { HealthState::Error } else { HealthState::Warn };
        Health::owned(state, format!("Not connected: {}", down.join(", ")))
    }

    /// `{"ok", "detail"}` for the module's Test button.
    pub fn test(&self) -> Value {
        let desks = self.desks();
        if desks.is_empty() {
            return json!({"ok": false, "detail": "Add a desk first."});
        }
        let parts: Vec<String> = desks
            .iter()
            .map(|d| {
                if d.driver.connected() {
                    format!("{}: connected.", d.cfg.name)
                } else {
                    let e = d.driver.error();
                    format!("{}: {}", d.cfg.name, if e.is_empty() { "not connected yet.".to_owned() } else { e })
                }
            })
            .collect();
        json!({"ok": desks.iter().all(|d| d.driver.connected()), "detail": parts.join(" ")})
    }

    // -- gear, channels and names ---------------------------------------------------------------------------------------
    /// The `gear.audio_mixers` feed: the desks as boxes for the network map and each connected desk's channels, on the desk's own gear (`mixer:<id>`).
    /// A desk Relay cannot hear says nothing about its channels, so they do not turn missing.
    pub fn gear_list(&self) -> Value {
        let (mut devices, mut chans) = (Vec::new(), Vec::new());
        let desks = self.desks();
        for d in &desks {
            if d.cfg.host.is_empty() {
                continue;
            }
            let addr = if d.cfg.host.parse::<std::net::IpAddr>().is_ok() { json!({"ip": d.cfg.host}) } else { json!({"host": d.cfg.host}) };
            let mut dev = Map::new();
            for (k, v) in addr.as_object().into_iter().flatten() {
                dev.insert(k.clone(), v.clone());
            }
            dev.insert("name".into(), json!(d.cfg.name));
            dev.insert("kind".into(), json!("mixer"));
            dev.insert("model".into(), json!(d.mirror.model.label));
            dev.insert("tags".into(), json!(["Audio mixer"]));
            let mut mapped = dev.clone();
            mapped.insert("offline".into(), json!(!d.driver.connected()));
            devices.push(Value::Object(mapped));
            if !d.driver.connected() {
                continue;
            }
            let state = d.mirror.read();
            let items: Vec<Value> = state
                .strips
                .iter()
                .filter(|s| !state.absent(d.mirror.model, s))
                .filter_map(|s| {
                    let (kind, n) = parse_strip(&s.key)?;
                    matches!(kind, "in" | "mix").then(|| {
                        json!({"key": format!("{}:{}", d.id(), s.key), "kind": "audio", "direction": if kind == "in" { "source" } else { "destination" }, "number": n,
                               "gear_name": s.name.clone().unwrap_or_else(|| default_name(&s.key))})
                    })
                })
                .collect();
            drop(state);
            let mut group = json!({"key": format!("mixer:{}", d.id()), "name": d.cfg.name, "kind": "mixer", "model": d.mirror.model.label,
                                   "within": format!("{}:", d.id()), "items": items});
            // Two desks at one address are two boxes, not one: only a desk alone at its address is the box there.
            if desks.iter().filter(|o| o.cfg.host == d.cfg.host).count() == 1 {
                group["device"] = Value::Object(dev);
            }
            chans.push(group);
        }
        json!({"devices": devices, "channels": chans})
    }

    pub(crate) fn end(&self, key: &str) -> Option<End> {
        let (did, strip) = key.split_once(':')?;
        let d = self.desk(did)?;
        let has = d.mirror.read().strip(strip).is_some();
        has.then(|| (d, strip.to_owned()))
    }

    pub fn can_rename(&self, key: &str) -> bool {
        self.end(key).is_some_and(|(d, _)| d.driver.connected() && d.driver.can_name())
    }

    /// Send a channel name to the desk (the Network page). Fails with a fixed sentence.
    pub fn rename(&self, key: &str, name: &str) -> Result<(), String> {
        let Some((d, strip)) = self.end(key).filter(|(d, _)| d.driver.connected()) else {
            return Err("The desk is not connected, so its channel name was not changed.".to_owned());
        };
        if !d.driver.can_name() {
            return Err(NO_NAMES.to_owned());
        }
        let text = clean_name(name, d.mirror.model.name_len);
        if text.is_empty() {
            return Err("Write a name the desk can show (plain letters and numbers).".to_owned());
        }
        let said = d.driver.name(&strip, &text);
        if !said.is_empty() {
            return Err(said);
        }
        self.expect(&d, &strip, Expect::Name(text));
        Ok(())
    }

    /// Every desk with a patch read from a show file.
    pub fn patch_list(&self) -> Vec<Value> {
        let s = self.settings();
        let got = &s["patches"];
        s["desks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| {
                let p = got.get(d["id"].as_str()?)?.as_object()?;
                let mut o = Map::new();
                o.insert("desk".into(), d["id"].clone());
                o.insert("name".into(), d["name"].clone());
                o.insert("model".into(), d["model"].clone());
                for (k, v) in p {
                    o.insert(k.clone(), v.clone());
                }
                Some(Value::Object(o))
            })
            .collect()
    }

    // -- routes: an input's send to a mix -------------------------------------------------------------------------------
    pub fn provider(self: &Arc<Self>) -> Arc<dyn RouteProvider> {
        Arc::new(Provider(Arc::downgrade(self)))
    }

    /// Point the mix `end` at `wanted`. `""` or a sentence.
    pub fn apply_route(&self, end: &Value, wanted: &[WantedSource]) -> String {
        let Some((d, strip)) = self.end(end["key"].as_str().unwrap_or("")) else { return "That mix is not on a desk Relay knows.".to_owned() };
        let Some(("mix", mix)) = parse_strip(&strip) else { return "Only a mix takes sends.".to_owned() };
        if !d.driver.connected() {
            return NOT_CONNECTED.to_owned();
        }
        if !d.driver.can_send() {
            return NO_SENDS.to_owned();
        }
        let prefix = format!("{}:in", d.id());
        let mut want: BTreeMap<u32, f64> = BTreeMap::new();
        for w in wanted {
            for e in &w.ends {
                let key = e["key"].as_str().unwrap_or("");
                if e["provider"] == json!(KEY) && key.starts_with(&prefix) {
                    if let Some(("in", n)) = key.split_once(':').and_then(|(_, s)| parse_strip(s)) {
                        want.insert(n, w.gain_db.unwrap_or(0.0));
                        break;
                    }
                }
            }
        }
        let mut problems: Vec<String> = Vec::new();
        for n in 1..=d.mirror.model.count("in") {
            let on = d.mirror.strip(&format!("in{n}")).and_then(|s| s.sends.get(&mix).and_then(|x| x.0));
            let said = if let Some(db) = want.get(&n) {
                d.driver.send(n, mix, Some(*db))
            } else if on != Some(false) {
                d.driver.send(n, mix, None)
            } else {
                continue;
            };
            if !said.is_empty() && !problems.contains(&said) {
                problems.push(said);
            }
        }
        problems.join(" ")
    }

    pub fn read_route(&self, end: &Value) -> Option<Vec<ReadSource>> {
        let (d, strip) = self.end(end["key"].as_str().unwrap_or(""))?;
        let Some(("mix", mix)) = parse_strip(&strip) else { return None };
        if !d.driver.reads_sends() || !d.driver.connected() {
            return None;
        }
        let mut out = Vec::new();
        for n in 1..=d.mirror.model.count("in") {
            let (on, db) = d.mirror.strip(&format!("in{n}"))?.sends.get(&mix).copied().unwrap_or((None, None));
            let on = on?;
            if on && db.is_none_or(|v| v > OFF_DB) {
                out.push(ReadSource { provider: Some(KEY.to_owned()), key: format!("{}:in{n}", d.id()), gain_db: db });
            }
        }
        Some(out)
    }

    // -- control: each returns "" or a fixed sentence -------------------------------------------------------------------------
    pub fn control(&self, did: &str, action: &str, strip: Option<&str>, value: &Value) -> String {
        let Some(d) = self.desk(did) else { return "No such desk.".to_owned() };
        if !d.driver.connected() {
            return NOT_CONNECTED.to_owned();
        }
        d.driver.clear_notice();
        if action == "scene" {
            let n = value.as_i64().unwrap_or(0);
            if !(1..=i64::from(d.mirror.model.scenes)).contains(&n) {
                return "No such scene on this desk.".to_owned();
            }
            let said = d.driver.recall(n);
            if said.is_empty() {
                {
                    let mut st = lock(&d.st);
                    st.grace_until = wall() + self.tuning.relay_grace.as_secs_f64();
                    st.rebase = true;
                }
                self.expect(&d, "", Expect::Scene(n));
                if let Some(me) = self.me.upgrade() {
                    me.watch_soon();
                }
            }
            return said;
        }
        // A preamp belongs to a socket, not a strip: `value` is `{socket: "local" | "slink", n, gain | pad | phantom}`.
        if action == "preamp" {
            if !d.driver.can_assign() {
                return NO_PREAMPS.to_owned();
            }
            let (first, last) = match value["socket"].as_str() {
                Some("local") => (0, 12),
                Some("slink") => (64, 64),
                _ => return "No such socket on this desk.".to_owned(),
            };
            let Some(n) = value["n"].as_u64().and_then(|n| u8::try_from(n).ok()).filter(|n| (1..=last).contains(n)) else { return "No such socket on this desk.".to_owned() };
            let set = match (value["gain"].as_f64(), value["pad"].as_bool(), value["phantom"].as_bool()) {
                (Some(db), None, None) if (PREAMP_MIN_DB..=PREAMP_MAX_DB).contains(&db) => Preamp::Gain(db),
                (None, Some(on), None) => Preamp::Pad(on),
                (None, None, Some(on)) => Preamp::Phantom(on),
                _ => return "Give one of: a gain from 5 to 60 dB, the pad, or 48V.".to_owned(),
            };
            return d.driver.preamp(first + n - 1, set);
        }
        let Some(strip) = strip.filter(|s| d.mirror.read().strip(s).is_some()) else { return NO_SUCH_STRIP.to_owned() };
        let kind = parse_strip(strip).map_or("", |(k, _)| k);
        if kind == "mgrp" && action != "mute" {
            return "A mute group only mutes.".to_owned();
        }
        match action {
            // Put a strip on the main mix, or in a DCA or mute group: `value` is `{to, on}`, `to` being `main1`, `dca<n>` or `mgrp<n>`.
            "assign" => {
                if !d.driver.can_assign() {
                    return NO_ASSIGN.to_owned();
                }
                let Some(to) = value["to"].as_str().filter(|t| has_strip(d.mirror.model, t)).and_then(parse_strip) else { return NO_SUCH_STRIP.to_owned() };
                let Some(on) = value["on"].as_bool() else { return "Say whether to assign or take out.".to_owned() };
                let fits = match to {
                    ("main", 1) => matches!(kind, "in" | "grp" | "sgrp" | "fxr"),
                    ("dca" | "mgrp", _) => kind != "dca",
                    _ => false,
                };
                if fits { d.driver.assign(strip, to, on) } else { "That strip cannot be assigned there.".to_owned() }
            }
            // A send by the destination's key, for the stereo mixes, FX sends and matrices: `value` is `{to, on, db}`.
            "send" if value["to"].is_string() => {
                if !d.driver.can_assign() {
                    return NO_SENDS.to_owned();
                }
                if !matches!(kind, "in" | "grp" | "sgrp" | "fxr") {
                    return "Only an input, group or FX return sends.".to_owned();
                }
                let dest = value["to"].as_str().filter(|t| has_strip(d.mirror.model, t)).unwrap_or("");
                let Some((to, _)) = parse_strip(dest).filter(|(k, _)| matches!(*k, "mix" | "smix" | "fxs" | "sfxs" | "mtx" | "smtx")) else { return "No such mix on this desk.".to_owned() };
                // The desk takes a group's send only into a matrix.
                if matches!(kind, "grp" | "sgrp") && !matches!(to, "mtx" | "smtx") {
                    return "A group sends only to a matrix.".to_owned();
                }
                let Some(on) = value["on"].as_bool() else { return "Say whether the send is on.".to_owned() };
                let db = match value["db"].as_f64() {
                    None => 0.0,
                    Some(db) => match clamp_db(db) {
                        Some(db) => db,
                        None => return "Give a level in dB.".to_owned(),
                    },
                };
                d.driver.send_to(strip, dest, on.then_some(db))
            }
            // An input's send to a mix: `value` is `{mix, on, db}`.
            "send" => {
                if !d.driver.can_send() {
                    return NO_SENDS.to_owned();
                }
                let Some(("in", n)) = parse_strip(strip) else { return "Only an input sends to a mix.".to_owned() };
                let mixes = d.mirror.model.count("mix");
                let Some(mix) = value["mix"].as_u64().and_then(|m| u32::try_from(m).ok()).filter(|m| (1..=mixes).contains(m)) else { return "No such mix on this desk.".to_owned() };
                let Some(on) = value["on"].as_bool() else { return "Say whether the send is on.".to_owned() };
                let db = match value["db"].as_f64() {
                    None => 0.0,
                    Some(db) => match clamp_db(db) {
                        Some(db) => db,
                        None => return "Give a level in dB.".to_owned(),
                    },
                };
                d.driver.send(n, mix, on.then_some(db))
            }
            "mute" => {
                let Some(on) = value.as_bool() else { return "Say whether to mute.".to_owned() };
                let said = d.driver.mute(strip, on);
                if said.is_empty() {
                    self.expect(&d, strip, Expect::Muted(on));
                }
                said
            }
            "level" => value.as_f64().and_then(clamp_db).map_or_else(|| "Give a level in dB.".to_owned(), |db| d.driver.level(strip, db)),
            "name" => {
                if !d.driver.can_name() {
                    return NO_NAMES.to_owned();
                }
                let text = clean_name(value.as_str().unwrap_or(""), d.mirror.model.name_len);
                if text.is_empty() {
                    return "Write a name the desk can show (plain letters and numbers).".to_owned();
                }
                let said = d.driver.name(strip, &text);
                if said.is_empty() {
                    self.expect(&d, strip, Expect::Name(text));
                }
                said
            }
            "colour" => match value.as_str().filter(|c| d.mirror.model.colour_choices().contains(c)) {
                Some(c) => d.driver.colour(strip, c),
                None => "Pick one of the desk's colours.".to_owned(),
            },
            _ => "That does nothing.".to_owned(),
        }
    }

    // -- watchdog ---------------------------------------------------------------------------------------------------------
    pub fn baseline(&self, did: &str) -> Option<Value> {
        self.settings()["baselines"].get(did).cloned()
    }

    pub fn save_baseline(&self, did: &str) -> Option<Value> {
        self.try_save_baseline(did).ok().flatten()
    }

    /// As [`Service::save_baseline`], keeping "the desk is not connected" (`Ok(None)`) apart from a save that failed.
    ///
    /// # Errors
    /// The settings could not be written.
    pub fn try_save_baseline(&self, did: &str) -> Result<Option<Value>, AppError> {
        let Some(d) = self.desk(did).filter(|d| d.driver.connected()) else { return Ok(None) };
        let (mut names, mut mutes) = (Map::new(), Map::new());
        for s in &d.mirror.read().strips {
            if let Some(n) = &s.name {
                names.insert(s.key.clone(), json!(n));
            }
            if let Some(m) = s.muted {
                mutes.insert(s.key.clone(), json!(m));
            }
        }
        let b = json!({"names": names, "mutes": mutes, "scene": d.mirror.scene(), "saved_at": wall()});
        self.edit(|s| {
            s["baselines"][did] = b.clone();
            true
        })?;
        lock(&d.st).told.clear();
        self.bump();
        Ok(Some(b))
    }

    /// Something Relay itself did: the baseline follows it, so the watchdog does not page about it.
    fn expect(&self, d: &Desk, strip: &str, what: Expect) {
        // Without a baseline there is nothing to follow, and nothing to write.
        if self.baseline(d.id()).is_none() {
            return;
        }
        let _ = self.edit(|s| {
            let Some(b) = s["baselines"].get_mut(d.id()) else { return false };
            match what {
                Expect::Name(n) => b["names"][strip] = json!(n),
                Expect::Muted(m) => b["mutes"][strip] = json!(m),
                Expect::Scene(n) => b["scene"] = json!(n),
            }
            true
        });
    }

    /// What differs from the saved baseline now: `[{"id", "text"}]`. Unknown values are not differences.
    pub fn differences(&self, d: &Desk) -> Vec<Value> {
        let s = self.settings();
        let (w, Some(b)) = (&s["watchdog"], s["baselines"].get(d.id())) else { return Vec::new() };
        if !d.driver.connected() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let st = d.mirror.read();
        if let (true, Some(saved), Some(now)) = (w["scene"] == json!(true), b["scene"].as_i64(), st.scene) {
            if now != saved {
                let name = st.scene_name();
                out.push(json!({"id": format!("scene:{now}"), "text": format!("scene {now}{} is recalled (saved: {saved})", if name.is_empty() { String::new() } else { format!(" {name}") })}));
            }
        }
        if w["names"] == json!(true) {
            for (k, was) in b["names"].as_object().into_iter().flatten() {
                let now = st.strip(k).and_then(|s| s.name.clone());
                if let (Some(now), Some(was)) = (now, was.as_str()) {
                    if now != was {
                        out.push(json!({"id": format!("name:{k}:{now}"), "text": format!("{} is named “{now}” (saved: “{was}”)", default_name(k))}));
                    }
                }
            }
        }
        for r in w["mutes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let Some((did, k)) = r.split_once(':') else { continue };
            let Some(was) = (did == d.id()).then(|| b["mutes"][k].as_bool()).flatten() else { continue };
            if let Some((s, now)) = st.strip(k).and_then(|s| s.muted.map(|m| (s, m))) {
                if now != was {
                    let word = |m: bool| if m { "muted" } else { "unmuted" };
                    out.push(json!({"id": format!("mute:{k}:{}", if now { "True" } else { "False" }), "text": format!("{} is {} (saved: {})", s.shown(), word(now), word(was))}));
                }
            }
        }
        out
    }

    pub(crate) fn watch_soon(self: &Arc<Self>) {
        let mut task = lock(&self.watcher);
        self.watch_again.store(true, Ordering::SeqCst);
        if task.as_ref().is_some_and(|t| !t.is_finished()) || tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let me = Arc::clone(self);
        *task = Some(tokio::spawn(async move {
            tokio::time::sleep(me.tuning.watch_settle).await;
            loop {
                me.watch_again.store(false, Ordering::SeqCst);
                me.watch().await;
                let until = me.desks().iter().map(|d| lock(&d.st).grace_until).fold(0.0, f64::max);
                let wait = until - wall();
                if wait > 0.0 {
                    tokio::time::sleep(Duration::from_secs_f64(wait + 0.5)).await;
                    continue;
                }
                {
                    // Decided under the lock `watch_soon` takes, so a change that arrives now starts a new watcher.
                    let mut task = lock(&me.watcher);
                    if !me.watch_again.load(Ordering::SeqCst) {
                        *task = None;
                        return;
                    }
                }
                tokio::time::sleep(me.tuning.watch_settle).await;
            }
        }));
    }

    /// Compare every desk with its baseline and notify the chosen person of new differences. The messages sent.
    pub async fn watch(&self) -> Vec<String> {
        let _one = self.watching.lock().await;
        let w = self.settings()["watchdog"].clone();
        let mut sent = Vec::new();
        for d in self.desks() {
            {
                let mut st = lock(&d.st);
                if wall() < st.grace_until {
                    continue;
                }
                if st.rebase {
                    st.rebase = false;
                    drop(st);
                    if self.baseline(d.id()).is_some() {
                        self.save_baseline(d.id());
                    }
                    continue;
                }
            }
            let diffs = self.differences(&d);
            let ids: BTreeSet<String> = diffs.iter().filter_map(|x| x["id"].as_str().map(str::to_owned)).collect();
            let new: Vec<&Value> = {
                let mut st = lock(&d.st);
                st.told.retain(|id| ids.contains(id)); // one that clears and comes back is sent again
                let new = diffs.iter().filter(|x| !st.told.contains(x["id"].as_str().unwrap_or(""))).collect();
                new
            };
            let user = w["user_id"].as_i64().unwrap_or(0);
            if new.is_empty() || w["on"] != json!(true) || user == 0 {
                continue;
            }
            let mut text = format!("{}: {}", d.cfg.name, new.iter().take(3).filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("; "));
            if new.len() > 3 {
                text.push_str(&format!("; and {} more", new.len() - 3));
            }
            let text: String = text.chars().take(140).collect();
            match self.host.using::<CrewNotify>(CREW_NOTIFY) {
                None => tracing::warn!("audio mixers watchdog: {text} (crew is off, nobody notified)"),
                Some(notify) => {
                    if (notify.0)(text.clone(), vec![user]).await.is_some() {
                        lock(&d.st).told.extend(ids);
                        sent.push(text);
                    } else {
                        tracing::warn!("audio mixers watchdog could not notify");
                    }
                }
            }
        }
        sent
    }

    // -- mic names from Planning Center ---------------------------------------------------------------------------------------
    /// What the next service's mics would name each desk channel: `{"rows": [...], "problem": sentence or "", "plan"}`.
    pub async fn name_preview(&self) -> Value {
        let Some(rundown) = self.host.using::<RundownNow>(RUNDOWN_NOW) else {
            return json!({"rows": [], "problem": "Turn on Planning Center to name channels from the plan."});
        };
        let msg = (rundown.0)("", "");
        let world: Vec<Value> = match self.host.using::<RoutesCap>(ROUTES) {
            Some(r) => r.0.channels().await.unwrap_or_default(),
            None => Vec::new(),
        };
        let style = self.settings()["names"]["style"].as_str().unwrap_or("first").to_owned();
        let (mut rows, mut seen): (Vec<Value>, BTreeSet<String>) = (Vec::new(), BTreeSet::new());
        for m in msg["mics"].as_array().into_iter().flatten() {
            let person = m["person"]["name"].as_str().unwrap_or("");
            let mut refs: Vec<&str> = vec![m["channel_ref"].as_str().unwrap_or("")];
            refs.extend(m["channel_refs"].as_array().into_iter().flatten().filter_map(Value::as_str));
            for r in refs.into_iter().filter(|r| !r.is_empty()) {
                let Some(ch) = world.iter().find(|c| c["ref"].as_str() == Some(r)) else { continue };
                for e in ch["ends"].as_array().into_iter().flatten() {
                    let key = e["key"].as_str().unwrap_or("");
                    if e["provider"] != json!(KEY) || e["missing"] == json!(true) || seen.contains(key) {
                        continue;
                    }
                    let Some((d, strip)) = self.end(key) else { continue };
                    seen.insert(key.to_owned());
                    let proposed = if person.is_empty() { String::new() } else { clean_name(&style_name(person, &style), d.mirror.model.name_len) };
                    rows.push(json!({"key": key, "desk": d.cfg.name, "strip": strip, "mic": m["mic"].as_str().unwrap_or(""), "position": m["position"].as_str().unwrap_or(""),
                                     "person": person, "now": d.mirror.strip(&strip).and_then(|s| s.name), "proposed": proposed,
                                     "can": d.driver.connected() && d.driver.can_name()}));
                }
            }
        }
        let plan = &msg["plan"];
        let title = plan["title"].as_str().filter(|t| !t.is_empty()).or_else(|| plan["dates"].as_str()).unwrap_or("");
        let problem = if rows.is_empty() { "No mics on the next plan are on a desk's channels yet. Pick desk channels on the Planning Center page's Team and mics tab." } else { "" };
        json!({"rows": rows, "problem": problem, "plan": title})
    }

    /// Send the names the operator confirmed: `[{"key", "name"}]`. `{"sent": n, "problems": [sentences]}`.
    pub fn push_names(&self, rows: &[Value]) -> Value {
        let (mut sent, mut problems) = (0, Vec::<String>::new());
        for r in rows.iter().filter(|r| r.is_object()) {
            match self.rename(r["key"].as_str().unwrap_or(""), r["name"].as_str().unwrap_or("")) {
                Ok(()) => sent += 1,
                Err(e) => {
                    if !problems.contains(&e) {
                        problems.push(e);
                    }
                }
            }
        }
        json!({"sent": sent, "problems": problems})
    }

    // -- what pages and boards read ---------------------------------------------------------------------------------------------
    pub fn snapshot(&self, meters: bool) -> Value {
        let mut out = Vec::new();
        for d in self.desks() {
            let m = d.mirror.model;
            let mut publ = d.mirror.public();
            if !meters {
                for s in publ["strips"].as_array_mut().into_iter().flatten() {
                    if let Some(o) = s.as_object_mut() {
                        o.remove("meter");
                    }
                }
            }
            let mut o = json!({
                "id": d.id(), "name": d.cfg.name, "model": m.id, "label": m.label, "host": d.cfg.host, "connected": d.driver.connected(), "error": d.driver.error(),
                "tested": TESTED.contains(&m.id), "can_name": d.driver.can_name(), "can_send": d.driver.can_send(), "can_assign": d.driver.can_assign(), "name_len": m.name_len, "scenes": m.scenes,
                "colours": m.colours, "colour_choices": m.colour_choices(), "meters": m.meters, "ahnet": d.driver.ahnet_state(), "notice": d.driver.notice(), "gear_id": null,
                "baseline_at": self.baseline(d.id()).map_or(json!(0), |b| b["saved_at"].clone()), "differences": self.differences(&d),
            });
            if let (Some(o), Some(p)) = (o.as_object_mut(), publ.as_object()) {
                for (k, v) in p {
                    o.insert(k.clone(), v.clone());
                }
            }
            out.push(o);
        }
        json!({"version": self.version(), "desks": out})
    }

    /// Mic states for screens and panels: each named input, live or muted.
    pub fn mic_lines(&self) -> Vec<String> {
        let desks = self.desks();
        let mut lines = Vec::new();
        for d in &desks {
            if !d.driver.connected() {
                lines.push(format!("{}: not connected", d.cfg.name));
                continue;
            }
            for s in &d.mirror.read().strips {
                let Some(name) = s.name.as_deref().filter(|n| !n.is_empty() && s.key.starts_with("in")) else { continue };
                let state = match s.muted {
                    None => "?",
                    Some(true) => "MUTED",
                    Some(false) => "live",
                };
                let shown: String = name.chars().take(12).collect();
                lines.push(format!("{shown:<12} {state}{}", if desks.len() > 1 { format!("  {}", d.cfg.name) } else { String::new() }));
            }
        }
        lines
    }

    pub fn wall_lines(&self, did: &str, kinds: &[&str]) -> Vec<String> {
        let Some(d) = self.desk(did).or_else(|| self.desks().into_iter().next()) else { return vec!["No desk set up".to_owned()] };
        if !d.driver.connected() {
            return vec![format!("{}: not connected", d.cfg.name)];
        }
        let kinds = if kinds.is_empty() { &KINDS[..] } else { kinds };
        let mut out = Vec::new();
        let state = d.mirror.read();
        for s in state.strips.iter().filter(|s| !state.absent(d.mirror.model, s)) {
            if parse_strip(&s.key).is_some_and(|(k, _)| kinds.contains(&k)) {
                let mute = match s.muted {
                    None => "?",
                    Some(true) => "M",
                    Some(false) => " ",
                };
                let shown: String = s.shown().chars().take(12).collect();
                out.push(format!("{mute} {shown:<12} {:>6}", db_text(s.db)));
            }
        }
        out
    }

    /// Offer routes: tell core this module takes sends on its mixes.
    pub fn register_routes(self: &Arc<Self>) {
        if let Some(r) = self.host.using::<RoutesCap>(ROUTES) {
            r.0.register(KEY, self.provider());
        }
    }

    pub fn withdraw_routes(&self) {
        if let Some(r) = self.host.using::<RoutesCap>(ROUTES) {
            r.0.withdraw(KEY);
        }
    }
}

enum Expect {
    Name(String),
    Muted(bool),
    Scene(i64),
}

fn style_name(person: &str, style: &str) -> String {
    let parts: Vec<&str> = person.split_whitespace().collect();
    match (parts.first(), style) {
        (None, _) => String::new(),
        (_, "full") => person.to_owned(),
        (_, "last") => parts[parts.len() - 1].to_owned(),
        (Some(first), _) => (*first).to_owned(),
    }
}

/// The route provider core calls to set and read a mix's sends.
struct Provider(Weak<Service>);

impl RouteProvider for Provider {
    fn exclusive(&self) -> bool {
        false
    }

    fn gain(&self) -> bool {
        true
    }

    fn permission(&self) -> Option<String> {
        Some(format!("{KEY}.control"))
    }

    fn apply<'a>(&'a self, end: &'a Value, wanted: &'a [WantedSource]) -> BoxFuture<'a, String> {
        Box::pin(async move { self.0.upgrade().map_or_else(|| NOT_CONNECTED.to_owned(), |s| s.apply_route(end, wanted)) })
    }

    fn read<'a>(&'a self, end: &'a Value) -> BoxFuture<'a, Option<Vec<ReadSource>>> {
        Box::pin(async move { self.0.upgrade().and_then(|s| s.read_route(end)) })
    }
}

#[allow(dead_code, reason = "a helper that not every test uses")]
fn unused() {
    let _ = has_strip;
}

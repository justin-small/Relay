//! What runs while the module is on (`service.py` `Wireless`): one connection per Shure receiver, the people on the followed plan, and what the page shows.
//! Settings live under config `wireless_mics`; what a receiver says is kept in memory only.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use relay_core::caps::{AlertButtonsCap, CrewNotify, DirectoryCap, RundownNow, ScheduleOpenCap, ALERT_BUTTONS, CREW_NOTIFY, DIRECTORY, RUNDOWN_NOW, SCHEDULE_OPEN};
use tokio::task::JoinHandle;
use relay_core::text::same_name;
use relay_core::timeline::{self, Kind, Level};
use relay_core::{Health, HealthState, Host};
use serde_json::{json, Value};

use crate::settings::{clean_settings, LOW_BATTERY};
use crate::shure::{audio_percent, rf_percent, Chan, Receiver};
use crate::KEY;

pub const CRITICAL_BATTERY: i64 = 10;
/// The followed plan's people are read at most this often.
const PERSON_CACHE: Duration = Duration::from_secs(5);
/// How often the cards are looked over for a lost transmitter, the alert button and the people to tell.
const WATCH: Duration = Duration::from_secs(1);
/// Who the alert button says pressed it.
const BY: &str = "Wireless mics";

/// Where a receiver is: a change of any of these needs a new connection.
type Address = (String, u16, usize);

/// What is wrong with a transmitter that is on and heard: battery, RF and mute.
pub fn warnings_for(c: &Chan, low: i64, weak: i64) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(b) = c.battery {
        if b <= CRITICAL_BATTERY {
            out.push(json!({"id": "battery", "level": "bad", "text": format!("Battery {b}%")}));
        } else if b <= low {
            out.push(json!({"id": "battery", "level": "warn", "text": format!("Battery {b}%")}));
        }
    }
    if let Some(rf) = c.rf_dbm.filter(|rf| *rf < weak) {
        out.push(json!({"id": "rf", "level": "warn", "text": format!("Weak signal {rf} dBm")}));
    }
    if c.muted {
        out.push(json!({"id": "mute", "level": "warn", "text": "Muted"}));
    }
    out
}

/// A card's level is its worst warning.
pub fn card_level(warnings: &[Value]) -> &'static str {
    if warnings.iter().any(|w| w["level"] == "bad") {
        "bad"
    } else if warnings.is_empty() {
        "ok"
    } else {
        "warn"
    }
}

#[derive(Default)]
struct State {
    running: bool,
    receivers: HashMap<String, (Address, Arc<Receiver>)>,
    people_at: Option<Instant>,
    people: Arc<Vec<Value>>,
    /// Channels whose transmitter went, and whether that is worth an alarm.
    lost: HashMap<String, bool>,
    /// The alert button this module pressed, so it only ever stops its own.
    pressed: Option<String>,
    /// Cards the people have been told about.
    told: HashSet<String>,
    watch: Option<JoinHandle<()>>,
}

pub struct Wireless {
    host: Host,
    state: Mutex<State>,
    /// Held across a start, stop or restart, so one closes what it opened before the next opens.
    life: tokio::sync::Mutex<()>,
}

impl Wireless {
    pub fn new(host: Host) -> Arc<Self> {
        Arc::new(Self { host, state: Mutex::new(State::default()), life: tokio::sync::Mutex::default() })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn settings(&self) -> Value {
        clean_settings(&self.host.settings(KEY).unwrap_or_default())
    }

    // ------------------------------------------------------------------ run
    pub async fn start(self: &Arc<Self>) {
        let _life = self.life.lock().await;
        self.close().await;
        self.lock().running = true;
        self.open();
        let me = Arc::clone(self);
        let watch = tokio::spawn(async move {
            loop {
                tokio::time::sleep(WATCH).await;
                me.look();
            }
        });
        if let Some(old) = self.lock().watch.replace(watch) {
            old.abort();
        }
    }

    fn wanted(&self) -> HashMap<String, Address> {
        self.settings()["receivers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                let port = u16::try_from(r["port"].as_i64().unwrap_or(0)).unwrap_or(0);
                let channels = usize::try_from(r["channels"].as_i64().unwrap_or(4)).unwrap_or(4);
                (r["id"].as_str().unwrap_or("").to_owned(), (r["host"].as_str().unwrap_or("").to_owned(), port, channels))
            })
            .collect()
    }

    /// Connect the receivers that are not connected yet.
    fn open(&self) {
        for (id, at) in self.wanted() {
            if self.receiver(&id).is_some() {
                continue;
            }
            let rx = Receiver::new(&id, at.2);
            rx.start(self.host.net().clone(), at.0.clone(), at.1);
            self.lock().receivers.insert(id, (at, rx));
        }
    }

    async fn close(&self) {
        let got: Vec<(Address, Arc<Receiver>)> = std::mem::take(&mut self.lock().receivers).into_values().collect();
        for (_, rx) in got {
            rx.close().await;
        }
    }

    pub async fn stop(&self) {
        let _life = self.life.lock().await;
        let watch = {
            let mut st = self.lock();
            st.running = false;
            st.lost.clear();
            st.told.clear();
            st.watch.take()
        };
        if let Some(watch) = watch {
            watch.abort();
        }
        self.press(false, "");
        self.close().await;
    }

    pub async fn restart(&self) {
        let _life = self.life.lock().await;
        self.close().await;
        if self.lock().running {
            self.open();
        }
    }

    /// The settings were saved: reconnect only the receivers that moved, so the rest keep their readings.
    pub async fn apply_settings(&self) {
        let _life = self.life.lock().await;
        let wanted = self.wanted();
        let gone: Vec<Arc<Receiver>> = {
            let mut st = self.lock();
            let ids: Vec<String> = st.receivers.iter().filter(|(id, (at, _))| wanted.get(*id) != Some(at)).map(|(id, _)| id.clone()).collect();
            ids.iter().filter_map(|id| st.receivers.remove(id)).map(|(_, rx)| rx).collect()
        };
        for rx in gone {
            rx.close().await;
        }
        if self.lock().running {
            self.open();
        }
    }

    fn receiver(&self, id: &str) -> Option<Arc<Receiver>> {
        self.lock().receivers.get(id).map(|(_, rx)| Arc::clone(rx))
    }

    // ------------------------------------------------------------------ lost transmitters and who is told
    fn schedule_open(&self) -> bool {
        self.host.using::<ScheduleOpenCap>(SCHEDULE_OPEN).is_some_and(|f| (f.0)())
    }

    /// Whether this channel's transmitter counts as lost, decided once when it goes.
    fn judge(&self, key: &str, c: &Chan, low: i64) -> bool {
        if !c.gone {
            if self.lock().lost.remove(key) == Some(true) {
                self.told_timeline(c, Level::Info, "transmitter is back");
            }
            return false;
        }
        if let Some(lost) = self.lock().lost.get(key) {
            return *lost;
        }
        let lost = c.last_battery.is_some_and(|b| b <= low) || self.schedule_open();
        let (lost, first) = match self.lock().lost.entry(key.to_owned()) {
            Entry::Occupied(held) => (*held.get(), false),
            Entry::Vacant(free) => (*free.insert(lost), true),
        };
        if lost && first {
            self.told_timeline(c, Level::Warning, "transmitter lost");
        }
        lost
    }

    fn told_timeline(&self, c: &Chan, level: Level, what: &str) {
        let name = if c.name.is_empty() { "A mic's" } else { c.name.as_str() };
        timeline::add(&self.host, crate::MANIFEST.id, Kind::Mic, level, &format!("{name} {what}"));
    }

    /// The operator has seen it: stop alarming about this transmitter until it goes again.
    pub fn clear(&self, key: &str) {
        if let Some(lost) = self.lock().lost.get_mut(key) {
            *lost = false;
        }
    }

    /// The cards that need someone, as `(key, what to say)`. A receiver still on its first connection says nothing yet.
    fn bad(&self) -> Vec<(String, String)> {
        let connecting: Vec<String> = self.lock().receivers.iter().filter(|(_, (_, rx))| !rx.connected() && rx.error().is_empty()).map(|(id, _)| format!("{id}:")).collect();
        self.cards()
            .iter()
            .filter(|c| c["level"] == "bad")
            .filter_map(|c| {
                let key = c["key"].as_str()?;
                if connecting.iter().any(|id| key.starts_with(id)) {
                    return None;
                }
                let why = c["warnings"].as_array().into_iter().flatten().find(|w| w["level"] == "bad")?;
                Some((key.to_owned(), format!("{}: {}", c["name"].as_str().unwrap_or("A mic"), why["text"].as_str().unwrap_or(""))))
            })
            .collect()
    }

    /// Press the button and tell the people while a schedule is open.
    fn look(&self) {
        let s = self.settings();
        let bad = self.bad();
        let open = self.schedule_open();
        self.press(open && !bad.is_empty(), s["button"].as_str().unwrap_or(""));
        let fresh: Vec<String> = {
            let mut st = self.lock();
            let fresh = bad.iter().filter(|(key, _)| open && !st.told.contains(key)).map(|(_, text)| text.clone()).collect();
            st.told = bad.iter().filter(|_| open).map(|(key, _)| key.clone()).collect();
            fresh
        };
        let ids: Vec<i64> = s["notify"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        if fresh.is_empty() || ids.is_empty() {
            return;
        }
        if let Some(cap) = self.host.using::<CrewNotify>(CREW_NOTIFY) {
            tokio::spawn((cap.0)(format!("Wireless mics: {}.", fresh.join("; ")), ids));
        }
    }

    fn button_id(&self, setting: &str) -> Option<String> {
        let buttons = self.host.using::<AlertButtonsCap>(ALERT_BUTTONS)?.0.buttons();
        let by_id = buttons.iter().find(|(id, _)| id == setting);
        by_id.or_else(|| buttons.iter().find(|(_, name)| same_name(name, setting))).map(|(id, _)| id.clone())
    }

    fn press(&self, on: bool, setting: &str) {
        let Some(buttons) = self.host.using::<AlertButtonsCap>(ALERT_BUTTONS) else { return };
        let mine = self.lock().pressed.clone();
        match (on, mine) {
            (true, None) => {
                let Some(id) = self.button_id(setting) else { return };
                if !buttons.0.is_on(&id) {
                    buttons.0.press(&id, BY);
                    self.lock().pressed = Some(id);
                }
            }
            (false, Some(id)) => {
                if buttons.0.is_on(&id) {
                    buttons.0.cancel(&id);
                }
                self.lock().pressed = None;
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------ who is scheduled
    /// The people on the followed Planning Center plan (read at most every few seconds); none without it.
    fn scheduled(&self) -> Arc<Vec<Value>> {
        let mut st = self.lock();
        if st.people_at.is_some_and(|at| at.elapsed() < PERSON_CACHE) {
            return Arc::clone(&st.people);
        }
        st.people_at = Some(Instant::now());
        drop(st);
        let people = Arc::new(self.host.using::<RundownNow>(RUNDOWN_NOW).map_or_default(|f| (f.0)("", "")["people"].as_array().cloned().unwrap_or_default()));
        self.lock().people = Arc::clone(&people);
        people
    }

    fn person_for(people: &[Value], position: &str) -> Value {
        if position.is_empty() {
            return Value::Null;
        }
        for p in people {
            let name = p["name"].as_str().unwrap_or("");
            if !name.is_empty() && p["status"] != "declined" && same_name(p["position"].as_str().unwrap_or(""), position) {
                return json!({"name": name, "photo": p["photo"].as_str().unwrap_or("")});
            }
        }
        Value::Null
    }

    // ------------------------------------------------------------------ what the page shows
    fn place(&self, s: &Value, people: &[Value], key: &str) -> Value {
        let Some(a) = s["assign"].get(key) else { return json!({"position_ref": "", "position": "", "missing": false, "unmatched": false, "person": null}) };
        let (reference, saved) = (a["position_ref"].as_str().unwrap_or(""), a["position_name"].as_str().unwrap_or(""));
        let d = self.host.using::<DirectoryCap>(DIRECTORY).map(|d| d.0.describe(reference, saved));
        let (name, missing, unmatched) = d.map_or((saved.to_owned(), false, false), |d| (d.name, d.missing, d.unmatched));
        json!({"position_ref": reference, "position": name, "missing": missing, "unmatched": unmatched, "person": Self::person_for(people, &name)})
    }

    pub fn cards(&self) -> Vec<Value> {
        let s = self.settings();
        let (low, weak) = (s["low_battery"].as_i64().unwrap_or(LOW_BATTERY), s["weak_rf_dbm"].as_i64().unwrap_or(-85));
        let people = self.scheduled();
        let mut out = Vec::new();
        for r in s["receivers"].as_array().into_iter().flatten() {
            let rx = self.receiver(r["id"].as_str().unwrap_or(""));
            let up = rx.as_ref().is_some_and(|rx| rx.connected());
            for n in 1..=r["channels"].as_i64().unwrap_or(4) {
                let key = format!("{}:{n}", r["id"].as_str().unwrap_or(""));
                let c = rx.as_ref().and_then(|rx| rx.chan(usize::try_from(n).unwrap_or(0)));
                let live = up && c.as_ref().is_some_and(|c| c.present);
                let shown = c.as_ref().filter(|_| live);
                let mut warn = shown.map_or_else(Vec::new, |c| warnings_for(c, low, weak));
                let lost = c.as_ref().filter(|_| up).is_some_and(|c| self.judge(&key, c, low));
                if lost {
                    warn.push(json!({"id": "lost", "level": "bad", "text": "Transmitter lost"}));
                }
                if rx.is_some() && !up {
                    warn = vec![json!({"id": "offline", "level": "bad", "text": "Receiver offline"})];
                }
                let rname = r["name"].as_str().unwrap_or("");
                let name = shown.map(|c| c.name.as_str()).filter(|n| !n.is_empty()).map_or_else(|| format!("{rname} {n}"), str::to_owned);
                let level = card_level(&warn);
                let mut card = json!({"key": key, "source": "shure", "kind": "mic", "receiver": rname, "channel": n, "name": name, "online": up, "present": live,
                                      "tx": c.as_ref().map_or("", |c| c.tx.as_str()), "battery": shown.and_then(|c| c.battery), "minutes": shown.and_then(|c| c.minutes),
                                      "rf_dbm": shown.and_then(|c| c.rf_dbm), "rf": shown.and_then(|c| rf_percent(c.rf_dbm)), "audio": shown.and_then(|c| audio_percent(c.audio)),
                                      "lost": lost, "muted": shown.is_some_and(|c| c.muted), "antenna": shown.map_or("", |c| c.antenna.as_str()), "warnings": warn, "level": level});
                if let (Some(o), Value::Object(p)) = (card.as_object_mut(), self.place(&s, &people, &key)) {
                    o.extend(p);
                }
                out.push(card);
            }
        }
        for m in s["manual"].as_array().into_iter().flatten() {
            let key = format!("manual:{}", m["id"].as_str().unwrap_or(""));
            let mut card = json!({"key": key, "source": "manual", "kind": m["kind"], "receiver": "", "channel": 0, "name": m["name"], "online": null, "present": false, "tx": "",
                                  "battery": null, "minutes": null, "rf_dbm": null, "rf": null, "audio": null, "muted": false, "antenna": "", "warnings": [], "level": "ok"});
            if let (Some(o), Value::Object(p)) = (card.as_object_mut(), self.place(&s, &people, &key)) {
                o.extend(p);
            }
            out.push(card);
        }
        out
    }

    /// What another module may read of each mic: whether it is on and heard, and its receiver's signal and battery.
    pub fn readings(&self) -> Vec<Value> {
        self.cards()
            .into_iter()
            .map(|c| json!({"name": c["name"], "present": c["present"], "online": c["online"], "rf_dbm": c["rf_dbm"], "battery": c["battery"]}))
            .collect()
    }

    /// Each receiver channel for the pre-service check: its receiver answering, its transmitter on, and its battery above the
    /// threshold. Manual mics report nothing, so they are left out.
    pub fn ready(&self) -> Vec<Value> {
        let low = self.settings()["low_battery"].as_i64().unwrap_or(LOW_BATTERY);
        let row = |c: Value| {
            let (ok, detail) = match (c["online"] == true, c["present"] == true, c["battery"].as_i64()) {
                (false, _, _) => (false, "Receiver offline".to_owned()),
                (_, false, _) => (false, "Transmitter off".to_owned()),
                (_, _, Some(b)) => (b > low, format!("Battery {b}%")),
                (_, _, None) => (true, "On, no battery reading".to_owned()),
            };
            json!({"name": c["name"], "ok": ok, "detail": detail})
        };
        self.cards().into_iter().filter(|c| c["source"] == "shure").map(row).collect()
    }

    pub fn snapshot(&self) -> Value {
        let s = self.settings();
        let receivers: Vec<Value> = s["receivers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                let rx = self.receiver(r["id"].as_str().unwrap_or(""));
                let mut out = r.clone();
                out["connected"] = json!(rx.as_ref().is_some_and(|rx| rx.connected()));
                out["error"] = json!(rx.map_or_else(String::new, |rx| rx.error()));
                out
            })
            .collect();
        let buttons: Vec<Value> = self.host.using::<AlertButtonsCap>(ALERT_BUTTONS).map_or_default(|b| b.0.buttons().into_iter().map(|(id, name)| json!({"id": id, "name": name})).collect());
        json!({"receivers": receivers, "manual": s["manual"], "low_battery": s["low_battery"], "weak_rf_dbm": s["weak_rf_dbm"], "cards": self.cards(), "unproven": true,
               "button": s["button"], "button_id": self.button_id(s["button"].as_str().unwrap_or("")), "buttons": buttons, "notify": s["notify"]})
    }

    pub fn health(&self) -> Health {
        let s = self.settings();
        let (rs, ms) = (s["receivers"].as_array().map_or(0, Vec::len), s["manual"].as_array().map_or(0, Vec::len));
        if rs == 0 && ms == 0 {
            return Health::new(HealthState::Warn, "Not set up: add a receiver or a manual mic");
        }
        if rs == 0 {
            return Health::owned(HealthState::Ok, format!("{ms} manual"));
        }
        let down = s["receivers"].as_array().into_iter().flatten().filter(|r| !self.receiver(r["id"].as_str().unwrap_or("")).is_some_and(|rx| rx.connected())).count();
        if down > 0 {
            return Health::owned(HealthState::Warn, format!("{down} of {rs} receivers not connected"));
        }
        let bad = self.bad();
        if !bad.is_empty() {
            let said: Vec<&str> = bad.iter().take(3).map(|(_, text)| text.as_str()).collect();
            let more = if bad.len() > said.len() { format!(" and {} more", bad.len() - said.len()) } else { String::new() };
            return Health::owned(HealthState::Warn, format!("{}{more}", said.join("; ")));
        }
        let button = s["button"].as_str().unwrap_or("");
        if !button.is_empty() && self.button_id(button).is_none() {
            return Health::owned(HealthState::Warn, format!("No alert button is named {button}."));
        }
        Health::owned(HealthState::Ok, format!("{rs} receiver{} connected (unproven on hardware)", if rs == 1 { "" } else { "s" }))
    }

    /// The connection test (`Module.test`).
    pub fn test(&self) -> Value {
        let snap = self.snapshot();
        let receivers = snap["receivers"].as_array().cloned().unwrap_or_default();
        if receivers.is_empty() {
            return json!({"ok": false, "detail": "Add a receiver first."});
        }
        let down: Vec<&str> = receivers.iter().filter(|r| r["connected"] != true).filter_map(|r| r["name"].as_str()).collect();
        if !down.is_empty() {
            return json!({"ok": false, "detail": format!("Not connected: {}", down.join(", "))});
        }
        json!({"ok": true, "detail": "Every receiver is connected."})
    }

    /// A position was renamed in Planning Center: bring the saved names up to date.
    pub fn refresh_saved(&self) {
        let Some(dir) = self.host.using::<DirectoryCap>(DIRECTORY) else { return };
        // The directory is asked first: it may read settings of its own, which `update_settings` must not be inside.
        let renamed: Vec<(String, String)> = self.settings()["assign"]
            .as_object()
            .into_iter()
            .flat_map(serde_json::Map::values)
            .filter_map(|a| {
                let at = a["position_ref"].as_str()?;
                let got = dir.0.item(at).filter(|g| Some(g.name.as_str()) != a["position_name"].as_str())?;
                Some((at.to_owned(), got.name))
            })
            .collect();
        if renamed.is_empty() {
            return;
        }
        // Applied to what is saved now, so a save made meanwhile is not undone.
        let _ = self.host.update_settings(KEY, |stored| {
            for a in stored["assign"].as_object_mut().into_iter().flat_map(serde_json::Map::values_mut) {
                if let Some((_, name)) = renamed.iter().find(|(at, _)| a["position_ref"] == json!(at)) {
                    a["position_name"] = json!(name);
                }
            }
            Ok::<(), ()>(())
        });
    }
}

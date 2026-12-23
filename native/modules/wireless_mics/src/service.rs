//! What runs while the module is on (`service.py` `Wireless`): one connection per Shure receiver, the people on the followed plan, and what the page shows.
//! Settings live under config `wireless_mics`; what a receiver says is kept in memory only.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use relay_core::caps::{DirectoryCap, RundownNow, DIRECTORY, RUNDOWN_NOW};
use relay_core::text::same_name;
use relay_core::{Health, HealthState, Host};
use serde_json::{json, Value};

use crate::settings::{clean_settings, LOW_BATTERY};
use crate::shure::{audio_percent, rf_percent, Chan, Receiver};
use crate::KEY;

pub const CRITICAL_BATTERY: i64 = 10;
/// The followed plan's people are read at most this often.
const PERSON_CACHE: Duration = Duration::from_secs(5);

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
    receivers: HashMap<String, Arc<Receiver>>,
    people_at: Option<Instant>,
    people: Arc<Vec<Value>>,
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
    pub async fn start(&self) {
        let _life = self.life.lock().await;
        self.close().await;
        self.lock().running = true;
        self.open();
    }

    fn open(&self) {
        let s = self.settings();
        let mut opened = HashMap::new();
        for r in s["receivers"].as_array().into_iter().flatten() {
            let id = r["id"].as_str().unwrap_or("");
            let rx = Receiver::new(id, usize::try_from(r["channels"].as_i64().unwrap_or(4)).unwrap_or(4));
            rx.start(self.host.net().clone(), r["host"].as_str().unwrap_or("").to_owned(), u16::try_from(r["port"].as_i64().unwrap_or(0)).unwrap_or(0));
            opened.insert(id.to_owned(), rx);
        }
        self.lock().receivers = opened;
    }

    async fn close(&self) {
        let got: Vec<Arc<Receiver>> = std::mem::take(&mut self.lock().receivers).into_values().collect();
        for rx in got {
            rx.close().await;
        }
    }

    pub async fn stop(&self) {
        let _life = self.life.lock().await;
        self.lock().running = false;
        self.close().await;
    }

    pub async fn restart(&self) {
        let _life = self.life.lock().await;
        self.close().await;
        if self.lock().running {
            self.open();
        }
    }

    fn receiver(&self, id: &str) -> Option<Arc<Receiver>> {
        self.lock().receivers.get(id).cloned()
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
                if rx.is_some() && !up {
                    warn = vec![json!({"id": "offline", "level": "bad", "text": "Receiver offline"})];
                }
                let rname = r["name"].as_str().unwrap_or("");
                let name = shown.map(|c| c.name.as_str()).filter(|n| !n.is_empty()).map_or_else(|| format!("{rname} {n}"), str::to_owned);
                let level = card_level(&warn);
                let mut card = json!({"key": key, "source": "shure", "kind": "mic", "receiver": rname, "channel": n, "name": name, "online": up, "present": live,
                                      "tx": c.as_ref().map_or("", |c| c.tx.as_str()), "battery": shown.and_then(|c| c.battery), "minutes": shown.and_then(|c| c.minutes),
                                      "rf_dbm": shown.and_then(|c| c.rf_dbm), "rf": shown.and_then(|c| rf_percent(c.rf_dbm)), "audio": shown.and_then(|c| audio_percent(c.audio)),
                                      "muted": shown.is_some_and(|c| c.muted), "antenna": shown.map_or("", |c| c.antenna.as_str()), "warnings": warn, "level": level});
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
        json!({"receivers": receivers, "manual": s["manual"], "low_battery": s["low_battery"], "weak_rf_dbm": s["weak_rf_dbm"], "cards": self.cards(), "unproven": true})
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

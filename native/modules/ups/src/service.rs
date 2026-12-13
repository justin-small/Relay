//! Asks every UPS on a timer, keeps what each said, and raises the alert button.

use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use relay_core::caps::{AlertButtonsCap, ALERT_BUTTONS};
use relay_core::net::{resolve_all, UdpOptions};
use relay_core::text::same_name;
use relay_core::{snmp, Health, HealthState, Host};
use serde_json::{json, Value};
use tokio::sync::Notify;
use tokio::task::{JoinHandle, JoinSet};

use crate::reading::{self, Reading, State};
use crate::{settings, KEY};

const WAIT: Duration = Duration::from_millis(1500);
const EVENTS: usize = 100;
const BY: &str = "UPS monitoring";

#[derive(Default)]
struct Held {
    /// By `host:port`.
    units: BTreeMap<String, State>,
    events: VecDeque<Value>,
    /// The alert button this module pressed, so it only ever stops its own.
    pressed: Option<String>,
}

pub struct Service {
    host: Host,
    held: Mutex<Held>,
    task: Mutex<Option<JoinHandle<()>>>,
    again: Notify,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn key(unit: &Value) -> String {
    format!("{}:{}", unit["host"].as_str().unwrap_or(""), unit["port"].as_u64().unwrap_or(161))
}

impl Service {
    pub fn new(host: Host) -> Arc<Self> {
        Arc::new(Self { host, held: Mutex::default(), task: Mutex::default(), again: Notify::new() })
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    pub fn settings(&self) -> Value {
        settings::clean(&self.host.settings(KEY).unwrap_or(Value::Null))
    }

    pub fn start(self: &Arc<Self>) {
        let mut task = lock(&self.task);
        if task.is_some() {
            return;
        }
        let service = Arc::clone(self);
        *task = Some(tokio::spawn(async move {
            loop {
                service.poll().await;
                let every = Duration::from_secs(service.settings()["interval_s"].as_u64().unwrap_or(15));
                let _ = tokio::time::timeout(every, service.again.notified()).await;
            }
        }));
    }

    pub async fn stop(&self) {
        let task = lock(&self.task).take();
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
        self.press(false, "");
        *lock(&self.held) = Held::default();
    }

    /// The settings changed: ask now.
    pub fn wake(&self) {
        self.again.notify_one();
    }

    /// One UPS, asked once.
    async fn ask(host: Host, unit: Value, community: String) -> Option<Reading> {
        let name = unit["host"].as_str()?;
        let port = u16::try_from(unit["port"].as_u64()?).ok()?;
        let address = resolve_all(name, port).await.ok()?.into_iter().find(std::net::IpAddr::is_ipv4)?;
        let socket = host.net().udp("ups", &UdpOptions::default()).ok()?;
        let reply = snmp::ask(&socket, SocketAddr::new(address, port), &community, false, &reading::ASK, WAIT).await?;
        reading::read(&reply.binds)
    }

    async fn ask_all(&self, settings: &Value) -> Vec<(Value, Option<Reading>)> {
        let community = settings["community"].as_str().filter(|c| !c.is_empty()).unwrap_or("public");
        let mut set = JoinSet::new();
        for unit in settings["units"].as_array().into_iter().flatten() {
            let (host, unit, community) = (self.host.clone(), unit.clone(), community.to_owned());
            set.spawn(async move { (unit.clone(), Self::ask(host, unit, community).await) });
        }
        set.join_all().await
    }

    pub async fn poll(&self) {
        let settings = self.settings();
        let answers = self.ask_all(&settings).await;
        let low_pct = settings["low_pct"].as_i64().unwrap_or(30);
        let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut said = Vec::new();
        let alarmed = {
            let mut held = lock(&self.held);
            let watched: Vec<String> = answers.iter().map(|(u, _)| key(u)).collect();
            held.units.retain(|k, _| watched.contains(k));
            for (unit, got) in answers {
                let state = held.units.entry(key(&unit)).or_default();
                let name = unit["name"].as_str().unwrap_or("UPS").to_owned();
                for what in reading::step(state, got, low_pct) {
                    said.push((name.clone(), what));
                }
            }
            for (name, what) in &said {
                held.events.push_front(json!({"at": at, "name": name, "what": what}));
            }
            held.events.truncate(EVENTS);
            held.units.values().any(State::alarmed)
        };
        for (name, what) in said {
            self.host.record("ups.event", &format!("{name} {what}"), &name).await;
        }
        self.press(alarmed, settings["button"].as_str().unwrap_or(""));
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

    /// The page: the settings without the community string, and what each UPS last said.
    pub fn view(&self) -> Value {
        let settings = self.settings();
        let held = lock(&self.held);
        let units: Vec<Value> = settings["units"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|u| {
                let state = held.units.get(&key(u));
                let reading = state.and_then(|s| s.reading.as_ref());
                let status = match state {
                    None => "waiting",
                    Some(s) if s.lost => "lost",
                    Some(s) if s.low => "low",
                    Some(s) if s.on_battery => "battery",
                    Some(_) => reading.map_or("waiting", |r| r.source.word()),
                };
                json!({"name": u["name"], "host": u["host"], "port": u["port"], "status": status,
                       "model": reading.map(|r| r.model.clone()), "charge": reading.and_then(|r| r.charge),
                       "minutes": reading.and_then(|r| r.minutes), "load": reading.and_then(|r| r.load)})
            })
            .collect();
        json!({"units": units, "events": held.events, "interval_s": settings["interval_s"], "low_pct": settings["low_pct"],
               "button": settings["button"], "has_community": settings["community"].as_str().is_some_and(|c| !c.is_empty()),
               "network": self.host.net().problem("ups")})
    }

    /// For the network map.
    pub fn gear(&self) -> Value {
        let view = self.view();
        let devices: Vec<Value> = view["units"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|u| {
                let host = u["host"].as_str().unwrap_or("");
                let address = if host.parse::<std::net::IpAddr>().is_ok() { "ip" } else { "host" };
                let mut device = json!({"name": u["name"], "kind": "other", "model": u["model"], "tags": ["UPS"], "identified_by": ["SNMP UPS"]});
                if let Some(map) = device.as_object_mut() {
                    map.insert(address.to_owned(), json!(host));
                }
                device
            })
            .collect();
        json!({"devices": devices})
    }

    pub async fn test(&self) -> Value {
        let settings = self.settings();
        let answers = self.ask_all(&settings).await;
        if answers.is_empty() {
            return json!({"ok": false, "detail": "Add a UPS first."});
        }
        let missing: Vec<&str> = answers.iter().filter(|(_, r)| r.is_none()).filter_map(|(u, _)| u["name"].as_str()).collect();
        if missing.is_empty() {
            json!({"ok": true, "detail": "Every UPS answered."})
        } else {
            json!({"ok": false, "detail": format!("No UPS reading from {}. Check the address, the community string and that SNMP v2c is on.", missing.join(", "))})
        }
    }

    pub fn health(&self) -> Health {
        let held = lock(&self.held);
        let any = |f: fn(&State) -> bool| held.units.values().any(f);
        if held.units.is_empty() {
            Health::idle()
        } else if any(|s| s.low) {
            Health::new(HealthState::Error, "A UPS battery is low.")
        } else if any(|s| s.lost) {
            Health::new(HealthState::Error, "A UPS is not answering.")
        } else if any(|s| s.on_battery) {
            Health::new(HealthState::Warn, "A UPS is running on battery.")
        } else {
            Health::new(HealthState::Ok, "Every UPS has mains power.")
        }
    }
}

//! Asks every UPS on a timer, keeps what each said, and raises the alert button.

use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use relay_core::caps::{AlertButtonsCap, ALERT_BUTTONS};
use relay_core::net::{resolve_all, UdpOptions};
use relay_core::text::same_name;
use relay_core::timeline::{self, Kind, Level};
use relay_core::{snmp, Health, HealthState, Host};
use serde_json::{json, Value};
use tokio::sync::Notify;
use tokio::task::{JoinHandle, JoinSet};

use crate::reading::{self, Reading, Source, State};
use crate::{settings, KEY};

const WAIT: Duration = Duration::from_millis(1500);
const EVENTS: usize = 100;
const BY: &str = "UPS monitoring";
/// How long after an alert nobody answered it is raised again, while the trouble lasts.
const REPEAT: Duration = Duration::from_secs(300);
/// What happened that is worse than before, so the alert is raised again even if the last one was answered.
const WORSE: [&str; 3] = ["stopped answering", "is running on battery", "has a low battery"];

/// How bad each change is on the incident timeline.
fn level(what: &str) -> Level {
    match what {
        "stopped answering" | "has a low battery" => Level::Error,
        "is running on battery" => Level::Warning,
        _ => Level::Info,
    }
}

/// Whether to raise the alert while the trouble lasts. `since` is how long ago this module raised one, if it has.
pub fn due(worse: bool, answered: bool, since: Option<Duration>) -> bool {
    worse || since.is_none_or(|ago| !answered && ago >= REPEAT)
}

/// The alert this module raised last.
#[derive(Clone)]
struct Raised {
    button: String,
    /// Which alert it was, when the board says.
    alert: Option<String>,
    at: Instant,
    /// Time a test says has passed since, on top of the clock's.
    skipped: Duration,
}

#[derive(Default)]
struct Held {
    /// By `host:port`.
    units: BTreeMap<String, State>,
    events: VecDeque<Value>,
    /// So it only ever stops its own.
    raised: Option<Raised>,
    /// Somebody saw or cancelled it: it is not repeated until something gets worse.
    answered: bool,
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
        self.press(false, false, "");
        *lock(&self.held) = Held::default();
    }

    /// As if `by` had passed since the alert was raised, so a test does not wait out the repeat time.
    #[doc(hidden)]
    pub fn skip(&self, by: Duration) {
        if let Some(raised) = lock(&self.held).raised.as_mut() {
            raised.skipped = raised.skipped.saturating_add(by);
        }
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
        let (mut said, mut first) = (Vec::new(), Vec::new());
        let alarmed = {
            let mut held = lock(&self.held);
            let watched: Vec<String> = answers.iter().map(|(u, _)| key(u)).collect();
            held.units.retain(|k, _| watched.contains(k));
            for (unit, got) in answers {
                let state = held.units.entry(key(&unit)).or_default();
                let name = unit["name"].as_str().unwrap_or("UPS").to_owned();
                let unheard = state.reading.is_none();
                let changes = reading::step(state, got, low_pct);
                // Trouble that ended while Relay was off is no change to this Relay, so a first answer with nothing wrong is told too.
                if let Some(reading) = state.reading.as_ref().filter(|_| unheard && changes.is_empty()) {
                    first.push(format!("{name}: Relay started watching it, {}", reading.source.at_first()));
                }
                said.extend(changes.into_iter().map(|what| (name.clone(), what)));
            }
            for (name, what) in &said {
                held.events.push_front(json!({"at": at, "name": name, "what": what}));
            }
            held.events.truncate(EVENTS);
            held.units.values().any(State::alarmed)
        };
        let worse = said.iter().any(|(_, what)| WORSE.contains(what));
        for text in first {
            timeline::add(&self.host, KEY, Kind::Connection, Level::Info, &text);
        }
        for (name, what) in said {
            let text = format!("{name} {what}");
            // The page's own list is gone after a restart; the timeline is not (#1232).
            timeline::add(&self.host, KEY, Kind::Connection, level(what), &text);
            self.host.record("ups.event", &text, &name).await;
        }
        self.press(alarmed, worse, settings["button"].as_str().unwrap_or(""));
    }

    /// The id of the button called `name`, if there is one.
    fn button(&self, name: &str) -> Option<String> {
        let buttons = self.host.using::<AlertButtonsCap>(ALERT_BUTTONS)?;
        buttons.0.buttons().into_iter().find(|(_, n)| same_name(n, name)).map(|(id, _)| id)
    }

    /// Raise the alert when it is new, when something got worse, or again after a while if nobody answered it. Stop it, if
    /// it is still the one raised here, once nothing is wrong.
    fn press(&self, on: bool, worse: bool, button: &str) {
        let Some(buttons) = self.host.using::<AlertButtonsCap>(ALERT_BUTTONS) else { return };
        let (mine, mut answered) = {
            let held = lock(&self.held);
            (held.raised.clone(), held.answered)
        };
        // What became of the alert raised here; `None` when a later one took its place or the board does not say.
        let state = mine.as_ref().and_then(|m| {
            let (alert, state) = buttons.0.latest(&m.button)?;
            (m.alert.as_deref() == Some(alert.as_str())).then_some(state)
        });
        if !on {
            if let Some(mine) = mine {
                let unknown = mine.alert.is_none() && buttons.0.is_on(&mine.button);
                if unknown || state.as_deref() == Some("on") {
                    buttons.0.cancel(&mine.button);
                }
            }
            let mut held = lock(&self.held);
            (held.raised, held.answered) = (None, false);
            return;
        }
        answered |= matches!(state.as_deref(), Some("seen" | "cancelled"));
        answered &= !worse;
        lock(&self.held).answered = answered;
        let due = due(worse, answered, mine.as_ref().map(|m| m.at.elapsed().saturating_add(m.skipped)));
        let Some(id) = self.button(button).filter(|id| due && !buttons.0.is_on(id)) else { return };
        if buttons.0.press(&id, BY) {
            let alert = buttons.0.latest(&id).map(|(alert, _)| alert);
            lock(&self.held).raised = Some(Raised { button: id, alert, at: Instant::now(), skipped: Duration::ZERO });
        }
    }

    /// The page: the settings without the community string, and what each UPS last said.
    pub fn view(&self) -> Value {
        let settings = self.settings();
        let buttons: Vec<String> = self.host.using::<AlertButtonsCap>(ALERT_BUTTONS).map_or_default(|b| b.0.buttons().into_iter().map(|(_, name)| name).collect());
        let missing = self.missing_button(&settings).is_some();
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
               "button": settings["button"], "buttons": buttons, "button_missing": missing, "has_community": settings["community"].as_str().is_some_and(|c| !c.is_empty()),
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
                let mut device = json!({"name": u["name"], "kind": "other", "model": u["model"], "tags": ["UPS"], "identified_by": ["SNMP UPS"], "offline": u["status"] == "lost"});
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

    /// The button name asked for when no alert button is called that.
    fn missing_button(&self, settings: &Value) -> Option<String> {
        let name = settings["button"].as_str().filter(|n| !n.is_empty())?;
        self.host.using::<AlertButtonsCap>(ALERT_BUTTONS)?;
        self.button(name).is_none().then(|| name.to_owned())
    }

    pub fn health(&self) -> Health {
        let settings = self.settings();
        let missing = self.missing_button(&settings).filter(|_| settings["units"].as_array().is_some_and(|u| !u.is_empty()));
        let health = self.units_health();
        let Some(name) = missing else { return health };
        let state = if health.state == HealthState::Error { HealthState::Error } else { HealthState::Warn };
        let detail = format!("There is no alert button named {name}, so nothing flashes. {}", health.detail);
        Health::owned(state, detail.trim().to_owned())
    }

    fn units_health(&self) -> Health {
        let held = lock(&self.held);
        let any = |f: fn(&State) -> bool| held.units.values().any(f);
        let source = |want: Source| held.units.values().any(|s| s.reading.as_ref().is_some_and(|r| r.source == want));
        if held.units.is_empty() {
            Health::idle()
        } else if any(|s| s.low) {
            Health::new(HealthState::Error, "A UPS battery is low.")
        } else if any(|s| s.lost) {
            Health::new(HealthState::Error, "A UPS is not answering.")
        } else if any(|s| s.on_battery) {
            Health::new(HealthState::Warn, "A UPS is running on battery.")
        } else if source(Source::Bypass) {
            Health::new(HealthState::Warn, "A UPS is on bypass: its battery would not take over.")
        } else if source(Source::Unknown) {
            Health::new(HealthState::Warn, "A UPS does not say where its power comes from.")
        } else if any(|s| s.reading.is_none()) {
            Health::new(HealthState::Idle, "Waiting for every UPS to answer.")
        } else {
            Health::new(HealthState::Ok, "Every UPS has mains power.")
        }
    }
}

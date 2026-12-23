//! Holds the link to the chain, asks each sequencer on a timer, carries out commands and raises the alert button.
//!
//! The line is half-duplex: every exchange, polled or commanded, holds [`Link::exchange`], so one request is in flight at a
//! time and a command waits its turn between two polls.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use relay_core::caps::{AlertButtonsCap, SerialConnectionsCap, SavedSerial, ALERT_BUTTONS, SERIAL_CONNECTIONS};
use relay_core::text::same_name;
use relay_core::{Health, HealthState, Host};
use relay_links::{serial, DEFAULT_TRAFFIC};
use serde_json::{json, Value};
use tokio::sync::{Mutex as AsyncMutex, Notify};
use tokio::task::JoinHandle;

use crate::proto::{Action, Query, Reply, Request, ENDS, LINES_MAX, LINE_MAX, OUTLETS};
use crate::unit::{Trouble, Unit, MISSES};
use crate::{settings, KEY};

const EVENTS: usize = 100;
/// Commands that may wait for the line at once.
const WAITING: usize = 8;
const BY: &str = "Furman sequencers";
/// How long after an alert nobody answered it is raised again, while the trouble lasts.
const REPEAT: Duration = Duration::from_secs(300);

const NOT_SET_UP: &str = "Choose the Furman's connection first.";
const DOWN: &str = "Relay is not connected to the sequencer.";
const SILENT: &str = "The sequencer did not confirm it in time. Check the outlets before trying again.";
const BUSY: &str = "Relay is still sending earlier commands.";

/// How long each kind of reply is waited for.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub query: Duration,
    /// A bank or all off command.
    pub switch: Duration,
    /// A sequence runs its outlets one after another down the chain before it says it is done.
    pub sequence: Duration,
    pub enumerate: Duration,
    /// How long a reply that is all there is still given for its `<EOT>`.
    pub quiet: Duration,
    pub connect: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            query: Duration::from_secs(2),
            switch: Duration::from_secs(5),
            sequence: Duration::from_secs(90),
            enumerate: Duration::from_secs(20),
            quiet: Duration::from_millis(300),
            connect: Duration::from_secs(5),
        }
    }
}

/// The link and what it was made from, so an edit of the saved connection makes a new one.
struct Wired {
    saved: SavedSerial,
    link: Arc<serial::Link>,
}

/// Whether to raise the alert while the trouble lasts. `since` is how long ago this module raised one, if it has.
pub fn due(worse: bool, answered: bool, since: Option<Duration>) -> bool {
    worse || since.is_none_or(|ago| !answered && ago >= REPEAT)
}

#[derive(Clone)]
struct Raised {
    button: String,
    alert: Option<String>,
    at: Instant,
}

#[derive(Default)]
struct Held {
    units: BTreeMap<u8, Unit>,
    said: BTreeMap<u8, Trouble>,
    /// Roll calls in a row with no answer.
    misses: u8,
    /// The connection id the above belongs to.
    connection: i64,
    missing: bool,
    /// Why the link is down, as its own fixed sentence.
    link_error: String,
    line_wrong: bool,
    events: VecDeque<Value>,
    /// `*` lines the sequencer sent by itself.
    device_events: VecDeque<Value>,
    raised: Option<Raised>,
    answered: bool,
}

impl Held {
    fn lost(&self) -> bool {
        self.misses >= MISSES
    }
}

pub struct Service {
    host: Host,
    held: Mutex<Held>,
    wired: AsyncMutex<Option<Wired>>,
    task: Mutex<Option<JoinHandle<()>>>,
    again: Notify,
    waiting: AtomicUsize,
    timing: Timing,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn name_of(unit: u8) -> String {
    if unit == 0 {
        "Furman primary".to_owned()
    } else {
        format!("Furman secondary {unit}")
    }
}

/// A local serial port that is not set as the sequencer talks (a serial server's own settings cannot be seen from here).
fn wrong_line(settings: &serial::Settings) -> bool {
    matches!(settings, serial::Settings::Serial { baud, databits, parity, stopbits, flow, .. }
        if (*baud, *databits, parity.as_str(), *stopbits, flow.as_str()) != (19200, 8, "none", 1, "none"))
}

impl Service {
    pub fn new(host: Host) -> Arc<Self> {
        Self::with_timing(host, Timing::default())
    }

    pub fn with_timing(host: Host, timing: Timing) -> Arc<Self> {
        Arc::new(Self { host, held: Mutex::default(), wired: AsyncMutex::default(), task: Mutex::default(), again: Notify::new(), waiting: AtomicUsize::new(0), timing })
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
                let every = Duration::from_secs(service.settings()["interval_s"].as_u64().unwrap_or(settings::EVERY_S));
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
        if let Some(wired) = self.wired.lock().await.take() {
            wired.link.close().await;
        }
        self.press(false, false, "");
        *lock(&self.held) = Held::default();
    }

    /// The settings changed: ask now.
    pub fn wake(&self) {
        self.again.notify_one();
    }

    /// The network ports were reassigned: connect again.
    pub async fn reconnect(&self) {
        let link = self.wired.lock().await.as_ref().map(|w| Arc::clone(&w.link));
        if let Some(link) = link {
            link.reconnect().await;
        }
    }

    /// The saved serial connections; `None` when they cannot be read just now.
    async fn connections(&self) -> Option<Vec<SavedSerial>> {
        match self.host.using::<SerialConnectionsCap>(SERIAL_CONNECTIONS) {
            Some(cap) => cap.0.list().await,
            None => None,
        }
    }

    /// The link for the chosen connection, made again when the choice or the saved connection has changed.
    async fn link(&self) -> Option<Arc<serial::Link>> {
        let chosen = self.settings()["connection"].as_i64().unwrap_or(0);
        let mut wired = self.wired.lock().await;
        let saved = match self.connections().await {
            Some(all) => all.into_iter().find(|c| c.id == chosen),
            // The database is busy or down: go on with what is connected.
            None => wired.as_ref().filter(|w| w.saved.id == chosen).map(|w| w.saved.clone()),
        };
        let usable = saved.and_then(|s| serial::Settings::clean(&s.link).ok().map(|settings| (s, settings)));
        if let (Some(w), Some((s, _))) = (wired.as_ref(), usable.as_ref()) {
            if w.saved == *s {
                return Some(Arc::clone(&w.link));
            }
        }
        if let Some(old) = wired.take() {
            old.link.close().await;
        }
        {
            let mut held = lock(&self.held);
            // Nothing is known of a chain that cannot be reached at all.
            if held.connection != chosen || usable.is_none() {
                held.units.clear();
                held.said.clear();
                held.connection = chosen;
            }
            held.misses = 0;
            held.missing = chosen != 0 && usable.is_none();
            held.line_wrong = usable.as_ref().is_some_and(|(_, s)| wrong_line(s));
            held.link_error.clear();
        }
        let (saved, settings) = usable?;
        // The operator's own choice of traffic wins; otherwise the module's class, so the Network page can route it.
        let traffic = if saved.traffic == DEFAULT_TRAFFIC { KEY } else { saved.traffic.as_str() };
        let link = Arc::new(serial::Link::new(settings, self.host.net().clone(), traffic));
        link.start().await;
        link.settle(self.timing.connect).await;
        *wired = Some(Wired { saved, link: Arc::clone(&link) });
        Some(link)
    }

    fn limit(&self, request: Request) -> Duration {
        match request {
            Request::Ask(_) => self.timing.query,
            Request::Do(Action::SequenceOn(_) | Action::SequenceOff(_)) => self.timing.sequence,
            Request::Do(Action::Enumerate) => self.timing.enumerate,
            Request::Do(_) => self.timing.switch,
        }
    }

    /// Send one request and gather its reply, holding the line throughout. `None` when nothing that answers it came.
    async fn exchange(&self, link: &serial::Link, request: Request) -> Option<Reply> {
        let _line = link.exchange().await;
        link.clear();
        link.send(request.wire().as_bytes()).await.ok()?;
        let deadline = tokio::time::Instant::now() + self.limit(request);
        let mut reply = Reply::new(request);
        // Bounded as well as timed: a device that never stops talking is not read for the whole of a long wait.
        for _ in 0..LINES_MAX * 4 {
            if reply.done() {
                break;
            }
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            let wait = if reply.whole() { left.min(self.timing.quiet) } else { left };
            let Ok(raw) = link.read_until(&ENDS, wait, LINE_MAX).await else { break };
            reply.push(&raw);
        }
        if !reply.events.is_empty() {
            let mut held = lock(&self.held);
            let at = now();
            for line in &reply.events {
                held.device_events.push_front(json!({"at": at, "line": line}));
            }
            held.device_events.truncate(EVENTS);
        }
        (reply.refused.is_some() || !reply.lines.is_empty()).then_some(reply)
    }

    /// One round: the roll call, then everything each unit says, then the alerts.
    pub async fn poll(&self) {
        let link = self.link().await;
        if let Some(link) = link {
            let roll = self.exchange(&link, Request::Ask(Query::RollCall)).await.map(|r| r.roll()).filter(|r| !r.is_empty());
            let listed = {
                let mut held = lock(&self.held);
                held.link_error = link.state().last_error;
                if let Some(roll) = roll {
                    held.misses = 0;
                    held.link_error.clear();
                    for (number, unit) in &mut held.units {
                        if !roll.iter().any(|l| l.unit == *number) {
                            unit.misses = unit.misses.saturating_add(1);
                        }
                    }
                    for found in &roll {
                        held.units.entry(found.unit).or_default().model.clone_from(&found.model);
                    }
                    roll.into_iter().map(|l| l.unit).collect::<Vec<_>>()
                } else {
                    held.misses = held.misses.saturating_add(1);
                    Vec::new()
                }
            };
            for number in listed {
                self.ask_unit(&link, number).await;
            }
        }
        self.judge().await;
    }

    async fn ask_unit(&self, link: &serial::Link, number: u8) {
        let status = self.exchange(link, Request::Ask(Query::Status(number))).await.filter(|r| r.refused.is_none()).map(|r| r.fields());
        {
            let mut held = lock(&self.held);
            let Some(unit) = held.units.get_mut(&number) else { return };
            let Some(fields) = status else {
                unit.misses = unit.misses.saturating_add(1);
                return;
            };
            (unit.misses, unit.heard) = (0, true);
            let on = |key: &str| fields.get(key).map(|v| v.eq_ignore_ascii_case("ON"));
            unit.protect = fields.get("PROTECT").cloned().or_else(|| unit.protect.take());
            unit.forced_off = on("ALARM").or(unit.forced_off);
            unit.outlets = [on("BANK1"), on("BANK2"), on("BANK3")];
        }
        let settings = self.exchange(link, Request::Ask(Query::Settings(number))).await.map(|r| r.fields());
        let volts = self.exchange(link, Request::Ask(Query::Voltage(number))).await.and_then(|r| r.value());
        let amps = self.exchange(link, Request::Ask(Query::Current(number))).await.and_then(|r| r.value());
        let watts = self.exchange(link, Request::Ask(Query::Power(number))).await.and_then(|r| r.value());
        let unnamed = lock(&self.held).units.get(&number).is_some_and(|u| u.serial.is_empty());
        let id = if unnamed { self.exchange(link, Request::Ask(Query::Id(number))).await.map(|r| r.id()) } else { None };
        let mut held = lock(&self.held);
        let Some(unit) = held.units.get_mut(&number) else { return };
        if let Some(key) = settings.and_then(|s| s.get("KEY").cloned()) {
            unit.key = Some(key);
        }
        (unit.volts, unit.amps, unit.watts) = (volts, amps, watts);
        if let Some((_, serial, firmware)) = id {
            (unit.serial, unit.firmware) = (serial, firmware);
        }
    }

    /// Say what changed and press or cancel the alert button.
    async fn judge(&self) {
        let (said, on, worse) = {
            let mut held = lock(&self.held);
            let lost = held.lost();
            let mut said = Vec::new();
            let mut worse = false;
            let mut now_said = BTreeMap::new();
            for (number, unit) in &held.units {
                let trouble = unit.trouble(lost);
                let (changes, got_worse) = trouble.since(held.said.get(number).copied().unwrap_or_default());
                worse |= got_worse;
                said.extend(changes.into_iter().map(|c| (name_of(*number), c)));
                now_said.insert(*number, trouble);
            }
            // With no unit ever heard there is nobody to name, so the chain is one trouble of its own, kept under 255.
            let silent = held.units.is_empty() && lost;
            let was = held.said.get(&u8::MAX).is_some_and(|t| t.lost);
            if silent {
                now_said.insert(u8::MAX, Trouble { lost: true, ..Trouble::default() });
                if !was {
                    said.push(("The Furman sequencer".to_owned(), "is not answering"));
                    worse = true;
                }
            }
            let on = now_said.values().any(|t| t.any());
            held.said = now_said;
            let at = now();
            for (name, what) in &said {
                held.events.push_front(json!({"at": at, "name": name, "what": what}));
            }
            held.events.truncate(EVENTS);
            (said, on, worse)
        };
        for (name, what) in said {
            self.host.record("furman.event", &format!("{name} {what}"), &name).await;
        }
        let button = self.settings()["button"].as_str().unwrap_or("").to_owned();
        self.press(on, worse, &button);
    }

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
        let state = mine.as_ref().and_then(|m| {
            let (alert, state) = buttons.0.latest(&m.button)?;
            (m.alert.as_deref() == Some(alert.as_str())).then_some(state)
        });
        if !on {
            if let Some(mine) = mine {
                if state.as_deref() == Some("on") || (mine.alert.is_none() && buttons.0.is_on(&mine.button)) {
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
        let due = due(worse, answered, mine.as_ref().map(|m| m.at.elapsed()));
        let Some(id) = self.button(button).filter(|id| due && !buttons.0.is_on(id)) else { return };
        if buttons.0.press(&id, BY) {
            let alert = buttons.0.latest(&id).map(|(alert, _)| alert);
            lock(&self.held).raised = Some(Raised { button: id, alert, at: Instant::now() });
        }
    }

    /// The link to send a command over, or why there is none.
    async fn ready(&self) -> Result<Arc<serial::Link>, &'static str> {
        let link = self.wired.lock().await.as_ref().map(|w| Arc::clone(&w.link)).ok_or(NOT_SET_UP)?;
        if !link.state().connected {
            return Err(DOWN);
        }
        Ok(link)
    }

    async fn send(&self, link: &serial::Link, action: Action) -> Result<(), &'static str> {
        let reply = self.exchange(link, Request::Do(action)).await.ok_or(SILENT)?;
        reply.refused.map_or(Ok(()), Err)
    }

    /// Carry out `actions` in order; the first that fails is the answer, after the rest have been tried.
    pub async fn run(&self, actions: &[Action]) -> Result<(), &'static str> {
        if self.waiting.fetch_add(1, Ordering::SeqCst) >= WAITING {
            self.waiting.fetch_sub(1, Ordering::SeqCst);
            return Err(BUSY);
        }
        let _place = Place(&self.waiting);
        let link = self.ready().await?;
        let mut answer = Ok(());
        for action in actions {
            let got = self.send(&link, *action).await;
            answer = answer.and(got);
        }
        self.wake();
        answer
    }

    /// The units known, the furthest down the chain first.
    pub fn units(&self) -> Vec<u8> {
        lock(&self.held).units.keys().rev().copied().collect()
    }

    /// Forget the units and call the roll again.
    pub fn discover(&self) {
        {
            let mut held = lock(&self.held);
            held.units.clear();
            held.said.clear();
            held.misses = 0;
        }
        self.wake();
    }

    /// `?ID 0`, for "Test connection".
    pub async fn test(&self) -> Value {
        if self.settings()["connection"].as_i64().unwrap_or(0) == 0 {
            return json!({"ok": false, "detail": NOT_SET_UP});
        }
        let Some(link) = self.link().await else { return json!({"ok": false, "detail": "The chosen connection no longer exists."}) };
        match self.exchange(&link, Request::Ask(Query::Id(0))).await.filter(|r| r.refused.is_none()) {
            Some(reply) => {
                let (model, serial, firmware) = reply.id();
                json!({"ok": true, "detail": format!("{model} answered, serial number {serial}, firmware {firmware}.")})
            }
            None => json!({"ok": false, "detail": "No sequencer answered. Check the cable and the serial server, that DIP switch 8 is on and the key switch is in REMOTE."}),
        }
    }

    /// The page.
    pub async fn view(&self) -> Value {
        let settings = self.settings();
        let connections: Vec<Value> = self.connections().await.unwrap_or_default().into_iter().map(|c| json!({"id": c.id, "name": c.name})).collect();
        let buttons: Vec<String> = self.host.using::<AlertButtonsCap>(ALERT_BUTTONS).map_or_default(|b| b.0.buttons().into_iter().map(|(_, name)| name).collect());
        let button = settings["button"].as_str().unwrap_or("");
        let missing = !button.is_empty() && self.host.using::<AlertButtonsCap>(ALERT_BUTTONS).is_some() && self.button(button).is_none();
        let held = lock(&self.held);
        let lost = held.lost();
        let units: Vec<Value> = held
            .units
            .iter()
            .map(|(number, u)| {
                let t = u.trouble(lost);
                json!({"unit": number, "name": name_of(*number), "model": u.model, "serial": u.serial, "firmware": u.firmware,
                       "lost": t.lost, "waiting": !u.heard, "protect_fault": t.protect, "protect": u.protect, "forced_off": t.forced_off,
                       "key_out": t.key, "key": u.key, "outlets": u.outlets, "volts": u.volts, "amps": u.amps, "watts": u.watts})
            })
            .collect();
        json!({"connection": settings["connection"], "connections": connections, "interval_s": settings["interval_s"], "button": button,
               "buttons": buttons, "button_missing": missing, "units": units, "lost": lost, "missing": held.missing,
               "line_wrong": held.line_wrong, "link_error": held.link_error, "events": held.events, "device_events": held.device_events,
               "network": self.host.net().problem(KEY)})
    }

    /// Each sequencer and its three switched outlets, for core's gear.
    pub fn gear(&self) -> Option<Value> {
        let held = lock(&self.held);
        if held.units.is_empty() {
            return None;
        }
        let groups: Vec<Value> = held
            .units
            .iter()
            .map(|(number, unit)| {
                let outlets: Vec<Value> = (1..=OUTLETS).map(|o| json!({"key": o.to_string(), "kind": "iec", "direction": "out", "gear_name": format!("DELAY {o}")})).collect();
                json!({"key": format!("furman:{}:{number}", held.connection), "name": name_of(*number), "kind": "other", "model": unit.model, "items": outlets})
            })
            .collect();
        Some(json!({"devices": [], "ports": groups}))
    }

    pub fn health(&self) -> Health {
        if self.settings()["connection"].as_i64().unwrap_or(0) == 0 {
            return Health::idle();
        }
        let held = lock(&self.held);
        let lost = held.lost();
        let any = |f: fn(Trouble) -> bool| held.units.values().any(|u| f(u.trouble(lost)));
        if held.missing {
            Health::new(HealthState::Warn, "The chosen connection no longer exists.")
        } else if lost || any(|t| t.lost) {
            Health::new(HealthState::Error, "A Furman sequencer is not answering.")
        } else if any(|t| t.protect) {
            Health::new(HealthState::Error, "A Furman sequencer reports a protection fault.")
        } else if any(|t| t.forced_off) {
            Health::new(HealthState::Error, "A Furman sequencer is forced off.")
        } else if any(|t| t.key) {
            Health::new(HealthState::Warn, "A Furman key switch is not in REMOTE.")
        } else if held.units.is_empty() || held.units.values().any(|u| !u.heard) {
            Health::new(HealthState::Idle, "Waiting for the sequencer to answer.")
        } else if held.line_wrong {
            Health::new(HealthState::Warn, "Set the serial port to 19200 baud, 8 data bits, no parity, 1 stop bit.")
        } else {
            Health::new(HealthState::Ok, "Every Furman sequencer is answering.")
        }
    }
}

/// Gives back a command's place in the queue, also when the request is dropped.
struct Place<'a>(&'a AtomicUsize);

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

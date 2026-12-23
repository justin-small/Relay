//! The REAPER computers together (`service.py`'s `Service`): one [`Machine`] each, restarted when the settings change, and what the rest of Relay asks of
//! them: record, stop, mark and run an action on every computer that answers, a marker for each new presentation and stage message, and the board's
//! widgets.
//!
//! Everything that starts, stops or marks from outside the admin page is a system audit entry naming where it came from.

use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};

use relay_core::caps::{AlertButtonsCap, HeldAir, ScheduleOpenCap, StreamRunningCap, StreamsCap, ALERT_BUTTONS, SCHEDULE_OPEN, STREAMS, STREAM_RUNNING};
use relay_core::Host;
use serde_json::{json, Value};
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use crate::client::{wall, Timing};
use crate::machine::{clock, Machine, Run};
use crate::settings::{clean_marker, clean_settings, TRACKS};
use crate::{KEY, RUN_KEY};

pub struct Service {
    host: Host,
    timing: Timing,
    machines: RwLock<Vec<Arc<Machine>>>,
    running: Mutex<bool>,
    task: Mutex<Option<JoinHandle<()>>>,
    handle: Mutex<Option<Handle>>,
    last_presentation: Mutex<String>,
    /// The stream on air, held while the board cannot tell.
    air: Mutex<HeldAir>,
    me: Weak<Service>,
    /// Held while the connections are closed and opened, so two restarts never leave one running unseen.
    changing: tokio::sync::Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a computer is listed on the network map: its address as an `ip` when it is one, else as a `host`.
fn addr(host: &str) -> Value {
    let h = host.trim();
    match h.parse::<IpAddr>() {
        Ok(ip) => json!({"ip": ip.to_string()}),
        Err(_) if h.is_empty() => json!({}),
        Err(_) => json!({"host": h}),
    }
}

impl Service {
    pub fn new(host: Host, timing: Timing) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            host,
            timing,
            machines: RwLock::new(Vec::new()),
            running: Mutex::new(false),
            task: Mutex::new(None),
            handle: Mutex::new(None),
            last_presentation: Mutex::new(String::new()),
            air: Mutex::default(),
            me: std::sync::Weak::clone(me),
            changing: tokio::sync::Mutex::new(()),
        })
    }

    /// The saved settings, cleaned.
    pub fn settings(&self) -> Value {
        clean_settings(&self.host.settings(KEY).unwrap_or(Value::Null))
    }

    pub fn machines(&self) -> Vec<Arc<Machine>> {
        self.machines.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// How long the admin page's test waits for REAPER.
    pub fn test_wait(&self) -> std::time::Duration {
        self.timing.test_wait
    }

    pub fn machine(&self, id: &str) -> Option<Arc<Machine>> {
        self.machines().into_iter().find(|m| m.id() == id)
    }

    // -- life ------------------------------------------------------------------------------------------------------------------------
    pub async fn start(&self) {
        *lock(&self.running) = true;
        *lock(&self.handle) = Handle::try_current().ok();
        self.restart().await;
    }

    pub async fn stop(&self) {
        *lock(&self.running) = false;
        let _one = self.changing.lock().await;
        self.close_all().await;
        if let Some(streams) = self.host.using::<StreamsCap>(STREAMS) {
            streams.0.recording("reaper", None);
        }
    }

    /// Which computers record because Relay asked, kept so a Relay restart still stops them.
    fn keep_ours(&self) {
        let machines = self.machines();
        if machines.is_empty() {
            return;
        }
        let ours = Value::Object(machines.iter().filter(|m| m.run().ours).map(|m| (m.id(), Value::Bool(true))).collect());
        if self.host.settings(RUN_KEY).unwrap_or_else(|| json!({})) != ours {
            // Not saved: only a restart before the next try forgets.
            let _ = self.host.replace_settings(RUN_KEY, &ours);
        }
    }

    async fn close_all(&self) {
        self.keep_ours();
        let task = lock(&self.task).take();
        if let Some(t) = task {
            t.abort();
            let _ = t.await;
        }
        let old: Vec<Arc<Machine>> = std::mem::take(&mut *self.machines.write().unwrap_or_else(PoisonError::into_inner));
        for m in old {
            m.stop().await;
        }
    }

    /// Open every computer again from the saved settings.
    pub async fn restart(&self) {
        let _one = self.changing.lock().await;
        let before: Vec<(String, Run)> = self.machines().iter().map(|m| (m.id(), m.run().clone())).collect();
        self.close_all().await;
        if !*lock(&self.running) {
            return;
        }
        let made: Vec<Arc<Machine>> = self.settings()["machines"].as_array().into_iter().flatten().map(|cfg| Machine::new(self.host.clone(), cfg, self.timing.clone())).collect();
        let saved = self.host.settings(RUN_KEY).unwrap_or(Value::Null);
        let now = wall();
        for m in &made {
            let id = m.id();
            if let Some((_, run)) = before.iter().find(|b| b.0 == id) {
                m.take_over(run.clone(), now);
            } else if saved[&id] == Value::Bool(true) {
                // The stop delay counts from now: what the service says may take a moment to come back.
                m.take_over(Run { ours: true, unwanted_since: now, ..Run::default() }, now);
            }
        }
        (*self.machines.write().unwrap_or_else(PoisonError::into_inner)).clone_from(&made);
        for m in &made {
            m.start().await;
        }
        let me = std::sync::Weak::clone(&self.me);
        let every = self.timing.tick;
        *lock(&self.task) = Some(tokio::spawn(async move {
            loop {
                match me.upgrade() {
                    Some(s) => s.tick(wall()).await,
                    None => break,
                }
                tokio::time::sleep(every).await;
            }
        }));
    }

    /// Look at every computer once: what the service says (the stream on air, Start pressed, a schedule window open), then each one's alarm.
    pub async fn tick(&self, now: f64) {
        let on_air = self.host.using::<StreamsCap>(STREAMS).is_some_and(|s| lock(&self.air).read(s.0.on_air(), now) == Some(true));
        let window = self.host.using::<ScheduleOpenCap>(SCHEDULE_OPEN).is_some_and(|c| (c.0)());
        let started = self.host.using::<StreamRunningCap>(STREAM_RUNNING).is_some_and(|c| (c.0)());
        for m in self.machines() {
            m.tick(on_air, window, now, started).await;
            m.alarm(now);
        }
        self.keep_ours();
        self.tell_status(now);
    }

    /// Tell the status view whether REAPER is recording, and since when (the longest take, when two computers record).
    fn tell_status(&self, now: f64) {
        let Some(streams) = self.host.using::<StreamsCap>(STREAMS) else { return };
        let since = self.machines().iter().filter_map(|m| {
            let recording = m.recording();
            recording.then(|| m.link.state().record_since.unwrap_or(now))
        }).reduce(f64::min);
        streams.0.recording("reaper", since);
    }

    // -- acting ----------------------------------------------------------------------------------------------------------------------
    /// The computer named, or every one that answers.
    fn targets(&self, id: &str) -> Vec<Arc<Machine>> {
        if !id.is_empty() {
            return self.machine(id).into_iter().collect();
        }
        self.machines().into_iter().filter(|m| m.reached()).collect()
    }

    /// Start recording; the names of the computers asked. A computer already recording is left alone.
    pub fn record(&self, id: &str) -> Vec<String> {
        let mut done = Vec::new();
        for m in self.targets(id) {
            // `/record` toggles: never send it to one that records, was just asked, or has not said.
            let waiting = m.recording() || m.run().asked_at != 0.0;
            let sent = !waiting && m.known(wall()) && m.link.record();
            if waiting || sent {
                let mut r = m.run();
                if sent {
                    r.asked_at = wall();
                }
                r.held = false;
                r.unexpected_at = 0.0;
                done.push(m.cfg().name);
            }
        }
        done
    }

    pub fn stop_recording(&self, id: &str) -> Vec<String> {
        let mut done = Vec::new();
        for m in self.targets(id) {
            if m.known(wall()) && !m.link.state().recording && m.run().asked_at == 0.0 {
                done.push(m.cfg().name);
                continue;
            }
            if m.link.stop() {
                let mut r = m.run();
                r.stopping = true;
                r.stop_sent_at = wall();
                r.asked_at = 0.0;
                r.held = r.wanted; // stopped by hand while the service is live: do not start again
                r.ours = false;
                done.push(m.cfg().name);
            }
        }
        done
    }

    pub async fn marker(&self, name: &str, id: &str) -> Vec<String> {
        let mut done = Vec::new();
        for m in self.targets(id) {
            if m.link.marker(name).await {
                done.push(m.cfg().name);
            }
        }
        done
    }

    pub fn action(&self, command: i32, id: &str) -> Vec<String> {
        self.targets(id).into_iter().filter(|m| m.link.action(command)).map(|m| m.cfg().name).collect()
    }

    // -- hooks into core -------------------------------------------------------------------------------------------------------------
    /// What core's `control_recording` asks for: `record`, `stop`, `marker` (named by `value`) or `action` (a REAPER command id), on every computer that
    /// answers. A system audit entry says where it came from. The names of the computers that did it, or a sentence.
    pub async fn control(&self, command: &str, value: &str, source: &str) -> Result<Vec<String>, String> {
        let command = command.trim().to_lowercase();
        if self.machines().is_empty() {
            return Err("No REAPER computer is set up.".to_owned());
        }
        let (done, what) = match command.as_str() {
            "record" => (self.record(""), "started recording".to_owned()),
            "stop" => (self.stop_recording(""), "stopped recording".to_owned()),
            "marker" => {
                let name = clean_marker(value);
                (self.marker(&name, "").await, if name.is_empty() { "marker".to_owned() } else { format!("marker {name}") })
            }
            "action" => {
                let Some(n) = action_number(value) else { return Err("Give REAPER's action number, like action=40157.".to_owned()) };
                (self.action(n, ""), format!("ran action {n}"))
            }
            _ => return Err("REAPER can record, stop, marker or action.".to_owned()),
        };
        if done.is_empty() {
            return Err("No REAPER computer answered.".to_owned());
        }
        let from = if source.is_empty() { String::new() } else { format!(" (from {source})") };
        self.host.record(&format!("reaper.{command}"), &format!("REAPER ({}): {what}{from}", done.join(", ")), &command).await;
        Ok(done)
    }

    /// A marker named `name` on every computer that is recording and wants it.
    fn mark_where(&self, name: String, wants: impl Fn(&crate::machine::Cfg) -> bool) {
        let Some(handle) = lock(&self.handle).clone() else { return };
        for m in self.machines() {
            if wants(&m.cfg()) && m.reached() && m.link.state().recording {
                let name = name.clone();
                handle.spawn(async move { m.link.marker(&name).await });
            }
        }
    }

    /// A new presentation is up in ProPresenter: a marker named after it on every computer that wants one.
    pub fn presentation(&self, name: &str) {
        let name = clean_marker(name);
        {
            let mut last = lock(&self.last_presentation);
            if name.is_empty() || *last == name {
                return;
            }
            last.clone_from(&name);
        }
        self.mark_where(name, |c| c.song_markers);
    }

    /// A stage message was sent.
    pub fn stage_message(&self, text: &str) {
        self.mark_where(clean_marker(&format!("Message: {text}")), |c| c.message_markers);
    }

    // -- reading ---------------------------------------------------------------------------------------------------------------------
    /// The worst health of any computer, with each computer's own sentence (named when there are several).
    pub fn health(&self) -> (&'static str, String) {
        let machines = self.machines();
        if machines.is_empty() {
            return ("idle", "Add a REAPER computer".to_owned());
        }
        let rank = |h: &str| ["idle", "ok", "warn", "error"].iter().position(|x| *x == h).unwrap_or(0);
        let (mut worst, mut parts) = ("idle", Vec::new());
        for m in &machines {
            let (level, detail) = m.health();
            if rank(level) > rank(worst) {
                worst = level;
            }
            parts.push(if machines.len() > 1 { format!("{}: {detail}", m.cfg().name) } else { detail });
        }
        (worst, parts.join(" "))
    }

    pub fn recording(&self) -> bool {
        self.machines().iter().any(|m| m.recording())
    }

    pub fn snapshot(&self) -> Value {
        let mut s = self.settings();
        let live: Vec<(String, Value)> = self.machines().iter().map(|m| (m.id(), m.snapshot())).collect();
        for m in s["machines"].as_array_mut().into_iter().flatten() {
            let id = m["id"].as_str().unwrap_or("").to_owned();
            m["state"] = live.iter().find(|l| l.0 == id).map_or(Value::Null, |l| l.1.clone());
        }
        s["alert_buttons"] = self.host.using::<AlertButtonsCap>(ALERT_BUTTONS).map_or_else(|| json!([]), |b| Value::Array(b.0.buttons().into_iter().map(|(id, name)| json!({"id": id, "name": name})).collect()));
        s["now"] = json!(wall());
        s["tracks_max"] = json!(TRACKS);
        s
    }

    /// The computers it records on, for the network map (`gear.reaper`).
    pub fn gear_list(&self) -> Value {
        let devices: Vec<Value> = self.settings()["machines"].as_array().into_iter().flatten().filter(|m| m["host"].as_str().is_some_and(|h| !h.is_empty())).map(|m| {
            let mut d = addr(m["host"].as_str().unwrap_or(""));
            d["name"] = m["name"].clone();
            d["kind"] = json!("computer");
            d["tags"] = json!(["REAPER"]);
            d["offline"] = json!(m["id"].as_str().and_then(|id| self.machine(id)).is_some_and(|x| !x.reached()));
            d
        }).collect();
        json!({"devices": devices})
    }

    // -- the board -------------------------------------------------------------------------------------------------------------------
    /// What each REAPER item on a board shows now: `{item id: data}`.
    pub fn board_data(&self, items: &[Value]) -> Value {
        let ms = self.machines();
        let mut out = serde_json::Map::new();
        let bar = |vu: f64| {
            let n = (vu * 10.0).round_ties_even().clamp(0.0, 10.0) as usize;
            format!("{}{}", "▮".repeat(n), "▯".repeat(10 - n))
        };
        let now = wall();
        for it in items {
            let Some(id) = it["id"].as_str() else { continue };
            match it["type"].as_str().unwrap_or("") {
                "reaper.record" => {
                    out.insert(id.to_owned(), json!({"lit": ms.iter().any(|m| m.recording())}));
                }
                "reaper.status" => {
                    let mut lines: Vec<String> = Vec::new();
                    for m in &ms {
                        let name = m.cfg().name;
                        let who = if ms.len() > 1 { format!("  {name}") } else { String::new() };
                        let (recording, since) = {
                            let st = m.link.state();
                            (st.recording, st.record_since)
                        };
                        if !m.reached() {
                            lines.push(format!("{name}: not answering"));
                        } else if recording {
                            lines.push(format!("● REC {}{who}", clock(now - since.unwrap_or(now))));
                        } else {
                            lines.push(format!("Stopped{who}"));
                        }
                        let tracks = m.tracks();
                        lines.push(format!("Armed {} of {}", tracks.iter().filter(|t| t["armed"] == json!(true)).count(), tracks.len()));
                    }
                    if lines.is_empty() {
                        lines.push("No REAPER set up".to_owned());
                    }
                    out.insert(id.to_owned(), json!({"lines": lines}));
                }
                "reaper.meters" => {
                    let mut lines: Vec<String> = Vec::new();
                    for m in &ms {
                        for t in m.tracks().iter().filter(|t| t["armed"] == json!(true)) {
                            let name: String = t["name"].as_str().unwrap_or("").chars().take(14).collect();
                            lines.push(format!("{name:<14} {}", bar(t["vu"].as_f64().unwrap_or(0.0))));
                        }
                    }
                    if lines.is_empty() {
                        lines.push("No armed tracks".to_owned());
                    }
                    out.insert(id.to_owned(), json!({"lines": lines}));
                }
                _ => {}
            }
        }
        Value::Object(out)
    }

    /// A board button's press: the names of the computers that did it, or a sentence. With `request`, the audit entry names who pressed.
    pub async fn board_press(&self, kind: &str, props: &Value, request: Option<&axum::http::request::Parts>) -> Result<Vec<String>, String> {
        let (done, what) = match kind {
            "reaper.record" => (self.record(""), "started recording".to_owned()),
            "reaper.stop" => (self.stop_recording(""), "stopped recording".to_owned()),
            "reaper.marker" => {
                let name = clean_marker(props["name"].as_str().unwrap_or(""));
                (self.marker(&name, "").await, if name.is_empty() { "marker".to_owned() } else { format!("marker {name}") })
            }
            "reaper.action" => {
                let Some(n) = action_number(props["action"].as_str().unwrap_or("")) else { return Err("Set REAPER's action number for this button.".to_owned()) };
                (self.action(n, ""), format!("ran action {n}"))
            }
            _ => return Err("That button does nothing.".to_owned()),
        };
        if done.is_empty() {
            return Err("No REAPER computer answered.".to_owned());
        }
        let verb = kind.split_once('.').map_or(kind, |p| p.1);
        let (action, said) = (format!("reaper.{verb}"), format!("REAPER ({}): {what} (from a board)", done.join(", ")));
        match request {
            Some(parts) => self.host.note(parts, &action, &said, "", None).await,
            None => self.host.record(&action, &said, "").await,
        }
        Ok(done)
    }
}

/// REAPER's action number from text of digits, 1 to 99,999,999.
pub fn action_number(text: &str) -> Option<i32> {
    let t = text.trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse::<i32>().ok().filter(|n| (1..=99_999_999).contains(n))
}

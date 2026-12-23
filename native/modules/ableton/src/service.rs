//! Asks the Live computer's helper how Live is doing on a timer, keeps the answer for the page, and passes the operator's
//! controls back. Relay never talks to Live itself: the helper beside it does (`docs/helper.md`, capability `ableton`).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use relay_core::caps::{HelpersCap, HELPERS};
use relay_core::{Health, HealthState, Host};
use serde_json::{json, Value};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::{section, settings, KEY};

pub const NO_HELPER: &str = "No Relay Helper with Ableton Live is connected. Run relay-helper ableton on the Live computer.";
/// What the page may ask Live to do; the helper checks each one's arguments again.
pub const CONTROLS: &[&str] = &["play", "stop", "stop_all", "set_tempo", "fire_scene", "set_mixer", "add_cue", "jump_to_cue"];
pub const ACTIONS: &[&str] = &["launch", "open", "quit"];

#[derive(Default)]
struct Held {
    helper: bool,
    status: Value,
    snapshot: Value,
    error: String,
    /// The marker last announced; `None` until the first answer, so starting Relay announces nothing.
    section: Option<String>,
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
                let every = Duration::from_secs(service.settings()["poll_s"].as_u64().unwrap_or(2));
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
        *lock(&self.held) = Held::default();
    }

    /// Something changed: ask now.
    pub fn wake(&self) {
        self.again.notify_one();
    }

    /// One operation of the `ableton` capability, on whichever connected helper offers it.
    pub async fn helper(&self, op: &str, args: Value) -> Result<Value, String> {
        let helpers = self.host.using::<HelpersCap>(HELPERS).filter(|h| h.0.find("ableton", op).is_some()).ok_or_else(|| NO_HELPER.to_owned())?;
        helpers.0.call("ableton", op, args).await.map_err(|e| e.0)
    }

    pub async fn control(&self, op: &str, args: Value) -> Result<Value, String> {
        if !CONTROLS.contains(&op) {
            return Err("Relay does not send that to Live.".to_owned());
        }
        let out = self.helper("bridge", json!({"op": op, "args": args})).await;
        self.wake();
        out
    }

    pub async fn app(&self, action: &str, name: &str) -> Result<Value, String> {
        if !ACTIONS.contains(&action) {
            return Err("Relay does not do that to Live.".to_owned());
        }
        let out = self.helper(action, json!({"name": name})).await;
        self.wake();
        out
    }

    pub async fn poll(&self) {
        let offered = self.host.using::<HelpersCap>(HELPERS).is_some_and(|h| h.0.find("ableton", "status").is_some());
        if !offered {
            *lock(&self.held) = Held::default();
            return;
        }
        let (mut status, mut snapshot, mut error) = (Value::Null, Value::Null, String::new());
        match self.helper("status", json!({})).await {
            Ok(s) => status = s,
            Err(e) => error = e,
        }
        if status["bridge"] == json!(true) {
            match self.helper("bridge", json!({"op": "snapshot", "args": {}})).await {
                Ok(s) => snapshot = s,
                Err(e) => error = e,
            }
        }
        let now = {
            let cues = section::parse(&snapshot["song"]["cues"]);
            let (here, _) = section::at(&cues, snapshot["song"]["time"].as_f64().unwrap_or(0.0));
            here.map(|c| c.0.clone())
        };
        let announce = {
            let mut held = lock(&self.held);
            // No marker is held as `""`, so before the first one is the same answer twice, not a change.
            let marker = now.clone().unwrap_or_default();
            let changed = snapshot.is_object() && held.section.as_ref().is_some_and(|s| *s != marker);
            if snapshot.is_object() {
                held.section = Some(marker);
            }
            (held.helper, held.status, held.snapshot, held.error) = (true, status, snapshot, error);
            changed
        };
        if announce && self.settings()["announce"] == json!(true) {
            let name = now.unwrap_or_default();
            let text = if name.is_empty() { "Ableton is before the first marker".to_owned() } else { format!("Ableton is at {name}") };
            self.host.record("ableton.section", &text, &name).await;
        }
    }

    /// The page: what Live said last, with the part of the song worked out.
    pub fn view(&self) -> Value {
        let settings = self.settings();
        let held = lock(&self.held);
        let cues = section::parse(&held.snapshot["song"]["cues"]);
        let (here, next) = section::at(&cues, held.snapshot["song"]["time"].as_f64().unwrap_or(0.0));
        json!({
            "helper": held.helper,
            "running": held.status["running"] == json!(true),
            "bridge": held.status["bridge"] == json!(true),
            "live": held.status["live"],
            "set": held.status["set"],
            "sets_folder": held.status["sets_folder"] == json!(true),
            "error": held.error,
            "song": held.snapshot["song"],
            "tracks": held.snapshot["tracks"],
            "scenes": held.snapshot["scenes"],
            "section": here.map(|c| c.0.clone()),
            "next": next.map(|c| json!({"name": c.0, "beats": c.1})),
            "poll_s": settings["poll_s"],
            "announce": settings["announce"],
        })
    }

    pub async fn test(&self) -> Value {
        self.poll().await;
        let v = self.view();
        if v["bridge"] == json!(true) {
            json!({"ok": true, "detail": "Live is answering."})
        } else {
            json!({"ok": false, "detail": self.health().detail.to_string()})
        }
    }

    pub fn health(&self) -> Health {
        let held = lock(&self.held);
        if !held.helper {
            Health::idle()
        } else if held.status.is_null() {
            // The helper could not say: that is not the same as Live being closed.
            Health::new(HealthState::Warn, "Live did not answer the last question.")
        } else if held.status["running"] != json!(true) {
            Health::new(HealthState::Idle, "Live is not open on its computer.")
        } else if held.status["bridge"] != json!(true) {
            Health::new(HealthState::Warn, "Live is open but is not running the Relay script.")
        } else if held.error.is_empty() {
            Health::new(HealthState::Ok, "Live is answering.")
        } else {
            Health::new(HealthState::Warn, "Live did not answer the last question.")
        }
    }
}

//! What runs while the module is on (`listener.py` `Service`): the listener for the address in the settings, and the camera list it publishes into core's
//! shared tally under the source `tally_arbiter`.

use std::sync::{Arc, Mutex, PoisonError};

use relay_core::caps::{TallyCap, TALLY};
use relay_core::{Health, HealthState, Host};
use serde_json::{json, Value};

use crate::listener::{Listener, Timing};
use crate::settings::{clean_settings, pins_of};
use crate::KEY;

pub const SOURCE: &str = "tally_arbiter";

pub struct Service {
    host: Host,
    timing: Timing,
    listener: Mutex<Option<Arc<Listener>>>,
    running: Mutex<bool>,
    /// Held across a start, stop or restart, so one closes what it opened before the next opens.
    life: tokio::sync::Mutex<()>,
}

impl Service {
    pub fn new(host: Host, timing: Timing) -> Arc<Self> {
        Arc::new(Self { host, timing, listener: Mutex::new(None), running: Mutex::new(false), life: tokio::sync::Mutex::default() })
    }

    pub fn settings(&self) -> Value {
        clean_settings(&self.host.settings(KEY).unwrap_or_default())
    }

    fn current(&self) -> Option<Arc<Listener>> {
        self.listener.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Hand the cameras to the tally while connected, and take them back when not.
    pub fn publish(&self) {
        let Some(tally) = self.host.using::<TallyCap>(TALLY) else { return };
        match self.current().filter(|l| l.connected()) {
            Some(l) => tally.0.publish(SOURCE, l.pinned(&pins_of(&self.settings()))),
            None => tally.0.clear(SOURCE),
        }
    }

    pub fn clear(&self) {
        if let Some(tally) = self.host.using::<TallyCap>(TALLY) {
            tally.0.clear(SOURCE);
        }
    }

    pub async fn start(self: &Arc<Self>) {
        let _life = self.life.lock().await;
        self.close().await;
        *self.running.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.open();
    }

    fn open(self: &Arc<Self>) {
        let s = self.settings();
        let running = *self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let host = s["host"].as_str().unwrap_or("");
        if !running || host.is_empty() {
            return;
        }
        let port = u16::try_from(s["port"].as_i64().unwrap_or(0)).unwrap_or(0);
        let me = Arc::downgrade(self);
        let on_change = Arc::new(move || {
            if let Some(me) = me.upgrade() {
                me.publish();
            }
        });
        let listener = Listener::new(self.host.net().clone(), host, port, self.timing.clone(), on_change);
        listener.start();
        *self.listener.lock().unwrap_or_else(PoisonError::into_inner) = Some(listener);
    }

    async fn close(&self) {
        let old = self.listener.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(l) = old {
            l.close().await;
        }
    }

    pub async fn stop(&self) {
        let _life = self.life.lock().await;
        *self.running.lock().unwrap_or_else(PoisonError::into_inner) = false;
        self.close().await;
        self.clear();
    }

    /// Connect again to what the settings say now.
    pub async fn restart(self: &Arc<Self>) {
        let _life = self.life.lock().await;
        self.close().await;
        self.clear();
        self.open();
    }

    /// What the admin page shows.
    pub fn snapshot(&self) -> Value {
        let s = self.settings();
        let l = self.current();
        let connected = l.as_ref().is_some_and(|l| l.connected());
        let devices = l.as_ref().and_then(|l| l.devices());
        let fixed = pins_of(&s);
        // `available` is null while the server has not said which devices it has.
        let pins: Vec<Value> = fixed
            .iter()
            .map(|p| {
                let found = devices.as_ref().map(|all| all.iter().find(|d| d["id"] == p.device));
                let name = found.flatten().map_or_else(|| json!(p.name), |d| d["name"].clone());
                json!({"n": p.n, "device": p.device, "name": name, "available": found.map(|f| f.is_some())})
            })
            .collect();
        json!({
            "pins": pins, "devices": devices.unwrap_or_default(),
            "host": s["host"], "port": s["port"], "configured": s["host"] != json!(""),
            "connected": connected,
            "error": l.as_ref().map_or("", |l| l.error()),
            "cameras": if connected { l.map_or_default(|l| l.pinned(&fixed)) } else { Vec::new() },
        })
    }

    /// The connection test (`Module.test`): what the page would show, in one sentence.
    pub fn test(&self) -> Value {
        let s = self.snapshot();
        if s["configured"] != json!(true) {
            return json!({"ok": false, "detail": "Enter Tally Arbiter's address first."});
        }
        if s["connected"] == json!(true) {
            return json!({"ok": true, "detail": "Connected."});
        }
        let why = s["error"].as_str().filter(|e| !e.is_empty()).unwrap_or("Not connected yet.");
        json!({"ok": false, "detail": why})
    }

    pub fn health(&self) -> Health {
        let s = self.settings();
        if s["host"] == json!("") {
            return Health::new(HealthState::Warn, "Not set up: enter Tally Arbiter's address");
        }
        match self.current() {
            Some(l) if l.connected() => {
                if let Some(devices) = l.devices() {
                    let gone: Vec<String> = pins_of(&s).iter().filter(|p| !devices.iter().any(|d| d["id"] == p.device)).map(|p| p.n.to_string()).collect();
                    if !gone.is_empty() {
                        return Health::owned(HealthState::Warn, format!("Connected, but the device pinned to camera {} is not listed", gone.join(", ")));
                    }
                }
                let n = l.cameras().len();
                Health::owned(HealthState::Ok, format!("Connected, {n} camera{}", if n == 1 { "" } else { "s" }))
            }
            Some(l) if !l.error().is_empty() => Health::new(HealthState::Error, l.error()),
            _ => Health::new(HealthState::Warn, "Connecting"),
        }
    }
}

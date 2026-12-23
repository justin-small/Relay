//! What runs while the module is on (`client.py` `Service`): the client for the address in the settings, and the readings it publishes to core's metering
//! under the source `prodmesh_rta`.

use std::sync::{Arc, Mutex, PoisonError};

use relay_core::caps::{MeteringCap, METERING};
use relay_core::{Health, HealthState, Host};
use serde_json::{json, Value};

use crate::client::{Client, Timing, SOURCE};
use crate::settings::clean_settings;
use crate::KEY;

pub const LABEL: &str = "ProdMesh RTA";

pub struct Service {
    host: Host,
    timing: Timing,
    client: Mutex<Option<Arc<Client>>>,
    running: Mutex<bool>,
    /// Held from closing the old client to opening the new one, so two restarts never leave two running.
    changing: tokio::sync::Mutex<()>,
}

impl Service {
    pub fn new(host: Host, timing: Timing) -> Arc<Self> {
        Arc::new(Self { host, timing, client: Mutex::new(None), running: Mutex::new(false), changing: tokio::sync::Mutex::new(()) })
    }

    pub fn settings(&self) -> Value {
        clean_settings(&self.host.settings(KEY).unwrap_or_default())
    }

    fn current(&self) -> Option<Arc<Client>> {
        self.client.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Offer the source to core's metering (it is withdrawn when the module goes off).
    pub fn register(&self) {
        if let Some(m) = self.host.using::<MeteringCap>(METERING) {
            m.0.register(SOURCE, LABEL);
        }
    }

    pub fn unregister(&self) {
        if let Some(m) = self.host.using::<MeteringCap>(METERING) {
            m.0.unregister(SOURCE);
        }
    }

    pub fn start(self: &Arc<Self>) {
        self.register();
        *self.running.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.open();
    }

    fn open(&self) {
        let s = self.settings();
        let running = *self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let url = s["url"].as_str().unwrap_or("");
        if !running || url.is_empty() {
            return;
        }
        let client = Client::new(self.host.clone(), url, s["warn_db"].as_f64().unwrap_or(85.0), s["limit_db"].as_f64().unwrap_or(95.0), self.timing.clone());
        client.start();
        *self.client.lock().unwrap_or_else(PoisonError::into_inner) = Some(client);
    }

    async fn close(&self) {
        let old = self.client.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(c) = old {
            c.close().await;
        }
    }

    pub async fn stop(&self) {
        *self.running.lock().unwrap_or_else(PoisonError::into_inner) = false;
        let _one = self.changing.lock().await;
        self.close().await;
    }

    /// Connect again to what the settings say now.
    pub async fn restart(&self) {
        let _one = self.changing.lock().await;
        self.close().await;
        self.open();
    }

    /// What the admin page shows.
    pub fn snapshot(&self) -> Value {
        let mut out = self.settings();
        let seen = self.current().map_or_default(|c| c.seen());
        out["configured"] = json!(out["url"] != json!(""));
        out["connected"] = json!(seen.connected);
        out["error"] = json!(seen.error);
        out["signal"] = json!(seen.signal);
        out["lufs"] = json!(seen.lufs);
        out["messages"] = json!(seen.messages);
        out["unknown"] = json!(seen.unknown);
        out["samples"] = json!(seen.samples);
        out
    }

    /// The connection test (`Module.test`): what the page would show, in one sentence.
    pub fn test(&self) -> Value {
        let s = self.snapshot();
        if s["configured"] != json!(true) {
            return json!({"ok": false, "detail": "Enter the analyser's address first."});
        }
        if s["connected"] == json!(true) {
            return json!({"ok": true, "detail": "Connected."});
        }
        let why = s["error"].as_str().filter(|e| !e.is_empty()).unwrap_or("Not connected yet.");
        json!({"ok": false, "detail": why})
    }

    pub fn health(&self) -> Health {
        let s = self.snapshot();
        if s["configured"] != json!(true) {
            return Health::new(HealthState::Warn, "Not set up: enter the analyser's address");
        }
        if s["connected"] == json!(true) {
            return match s["signal"].as_str().filter(|g| !g.is_empty()) {
                Some(signal) => Health::owned(HealthState::Ok, format!("Connected, signal {signal}")),
                None => Health::new(HealthState::Ok, "Connected"),
            };
        }
        match s["error"].as_str().filter(|e| !e.is_empty()) {
            Some(_) => Health::new(HealthState::Error, crate::client::UNREACHABLE),
            None => Health::new(HealthState::Warn, "Connecting"),
        }
    }
}

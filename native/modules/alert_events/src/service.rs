//! What sends: a listener the module adds to the alerts while it is on (it only queues), and a worker that delivers each event to the webhook and OSC the
//! settings name, one after another, as Python's did. Events arriving faster than they can be sent are dropped, with a sentence for the page.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use relay_core::caps::{AlertEventsCap, ALERT_EVENTS, TALKBACK_HIT};
use relay_core::net::{resolve_v4, UdpOptions};
use relay_core::Host;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::events::{self, clean_stored};
use crate::http::{self, Failed, TRAFFIC};
use crate::KEY;

pub const QUEUE_MAX: usize = 64;
const LISTENER: &str = "alert_events";
const WEBHOOK_DOWN: &str = "The webhook could not be reached.";
const WEBHOOK_ERROR: &str = "The webhook answered with an error.";
const OSC_DOWN: &str = "The OSC message could not be sent.";

#[derive(Default)]
struct Inner {
    /// The newest event, for Companion.
    last: Value,
    last_error: String,
    sent: u64,
}

pub struct Service {
    host: Host,
    inner: Mutex<Inner>,
    task: Mutex<Option<JoinHandle<()>>>,
    timeout: Duration,
}

impl Service {
    pub fn new(host: Host, timeout: Duration) -> Arc<Self> {
        Arc::new(Self { host, inner: Mutex::new(Inner::default()), task: Mutex::new(None), timeout })
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn settings(&self) -> Value {
        clean_stored(&self.host.settings(KEY).unwrap_or_default())
    }

    pub fn last_error(&self) -> String {
        self.inner().last_error.clone()
    }

    pub fn sent(&self) -> u64 {
        self.inner().sent
    }

    pub fn last(&self) -> Value {
        self.inner().last.clone()
    }

    /// Listen to the alerts and start the worker. Without the alerts' capability (the app runs them) nothing is heard.
    pub fn start(self: &Arc<Self>) {
        let (tx, rx) = mpsc::channel::<Value>(QUEUE_MAX);
        let me = Arc::clone(self);
        let worker = tokio::spawn(async move { me.work(rx).await });
        if let Some(old) = self.task.lock().unwrap_or_else(PoisonError::into_inner).replace(worker) {
            old.abort();
        }
        self.hear_keywords(tx.clone());
        let Some(cap) = self.host.using::<AlertEventsCap>(ALERT_EVENTS) else { return };
        let me = Arc::clone(self);
        cap.0.listen(
            LISTENER,
            Box::new(move |event: &Value| {
                me.inner().last = event.clone();
                if tx.try_send(event.clone()).is_err() {
                    "Events are arriving faster than they can be sent; one was dropped.".clone_into(&mut me.inner().last_error);
                }
            }),
        );
    }

    /// Queue each keyword hit while the operator has them on. They are not kept as `last`: Companion's readers need not be talkback's.
    fn hear_keywords(self: &Arc<Self>, tx: mpsc::Sender<Value>) {
        self.host.withdraw_all(KEY);
        let me = Arc::downgrade(self);
        self.host.listen(
            KEY,
            TALKBACK_HIT,
            Arc::new(move |hit: &str| {
                let Some(me) = me.upgrade().filter(|me| me.settings()["keywords"] == Value::Bool(true)) else { return };
                let Ok(Value::Object(mut event)) = serde_json::from_str::<Value>(hit) else { return };
                event.insert("event".to_owned(), Value::from(events::KEYWORD_HEARD));
                if tx.try_send(Value::Object(event)).is_err() {
                    "Events are arriving faster than they can be sent; one was dropped.".clone_into(&mut me.inner().last_error);
                }
            }),
        );
    }

    pub async fn stop(&self) {
        self.host.withdraw_all(KEY);
        if let Some(cap) = self.host.using::<AlertEventsCap>(ALERT_EVENTS) {
            cap.0.unlisten(LISTENER);
        }
        let task = self.task.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(t) = task {
            t.abort();
            let _ = t.await;
        }
    }

    async fn work(&self, mut rx: mpsc::Receiver<Value>) {
        while let Some(event) = rx.recv().await {
            let errors = self.deliver(&self.settings(), &event).await;
            let mut inner = self.inner();
            inner.sent += 1;
            errors.first().copied().unwrap_or_default().clone_into(&mut inner.last_error);
        }
    }

    /// Send `event` everywhere the settings say. Returns the fixed sentences for what failed.
    pub async fn deliver(&self, cfg: &Value, event: &Value) -> Vec<&'static str> {
        let mut errors = Vec::new();
        let url = cfg["webhook"]["url"].as_str().unwrap_or("");
        if cfg["webhook"]["enabled"] == Value::Bool(true) && !url.is_empty() {
            match http::post(self.host.net(), url, events::body(event), self.timeout).await {
                Ok(()) => {}
                Err(Failed::Refused) => errors.push(WEBHOOK_ERROR),
                Err(Failed::Unreachable) => errors.push(WEBHOOK_DOWN),
            }
        }
        let host = cfg["osc"]["host"].as_str().unwrap_or("");
        if cfg["osc"]["enabled"] == Value::Bool(true) && !host.is_empty() {
            let port = u16::try_from(cfg["osc"]["port"].as_i64().unwrap_or(events::DEFAULT_PORT)).unwrap_or(8000);
            if !self.send_osc(host, port, event).await {
                errors.push(OSC_DOWN);
            }
        }
        errors
    }

    async fn send_osc(&self, host: &str, port: u16, event: &Value) -> bool {
        let send = async {
            let to = resolve_v4(host, port).await.ok()?;
            let sock = self.host.net().udp(TRAFFIC, &UdpOptions::default()).ok()?;
            sock.send_to(&events::osc_for(event), to).await.ok()
        };
        matches!(tokio::time::timeout(self.timeout, send).await, Ok(Some(_)))
    }

    pub fn health(&self) -> relay_core::Health {
        use relay_core::{Health, HealthState};
        let error = self.last_error();
        if !error.is_empty() {
            return Health::owned(HealthState::Warn, error);
        }
        let cfg = self.settings();
        match (cfg["webhook"]["enabled"] == Value::Bool(true), cfg["osc"]["enabled"] == Value::Bool(true)) {
            (false, false) => Health::new(HealthState::Idle, "Nothing is switched on to send to; Companion can still read the state"),
            (true, true) => Health::new(HealthState::Ok, "Sending to webhook and OSC"),
            (true, false) => Health::new(HealthState::Ok, "Sending to webhook"),
            (false, true) => Health::new(HealthState::Ok, "Sending to OSC"),
        }
    }
}

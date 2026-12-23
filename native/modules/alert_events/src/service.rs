//! What sends: a listener the module adds to the alerts while it is on (it only queues), and a worker for each output, the webhook and OSC, so a webhook
//! that hangs holds up no OSC message. Each event is tried once. Events arriving faster than they can be sent are dropped, with a sentence for the page.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use relay_core::caps::{AlertEventsCap, ALERT_EVENTS, TALKBACK_HIT};
use relay_core::net::{resolve_v4, UdpOptions};
use relay_core::Host;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::events::{self, clean_stored};
use crate::http::{self, Failed, TRAFFIC};
use crate::KEY;

pub const QUEUE_MAX: usize = 64;
const LISTENER: &str = "alert_events";
const WEBHOOK_DOWN: &str = "The webhook could not be reached.";
const WEBHOOK_ERROR: &str = "The webhook answered with an error.";
const WEBHOOK_MOVED: &str = "The webhook's address has moved; enter the new one.";
const OSC_DOWN: &str = "The OSC message could not be sent.";
const DROPPED: &str = "Events are arriving faster than they can be sent; one was dropped.";
const NOTHING_ON: &str = "Nothing is switched on to send to. Switch on a webhook or OSC, save, then test.";

#[derive(Clone, Copy)]
enum Output {
    Webhook,
    Osc,
}

/// One queue for each output, indexed by [`Output`].
#[derive(Clone)]
struct Queues([mpsc::Sender<Value>; 2]);

#[derive(Default)]
struct Inner {
    /// The newest event, for Companion.
    last: Value,
    /// What went wrong last, for each output.
    errors: [&'static str; 2],
    sent: u64,
}

pub struct Service {
    host: Host,
    inner: Mutex<Inner>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    timeout: Duration,
}

impl Service {
    pub fn new(host: Host, timeout: Duration) -> Arc<Self> {
        Arc::new(Self { host, inner: Mutex::new(Inner::default()), tasks: Mutex::new(Vec::new()), timeout })
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tasks(&self) -> std::sync::MutexGuard<'_, Vec<JoinHandle<()>>> {
        self.tasks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn settings(&self) -> Value {
        clean_stored(&self.host.settings(KEY).unwrap_or_default())
    }

    pub fn last_error(&self) -> String {
        self.inner().errors.iter().find(|e| !e.is_empty()).copied().unwrap_or_default().to_owned()
    }

    /// Forget what went wrong: the settings have changed, or a test got through.
    pub fn clear_errors(&self) {
        self.inner().errors = [""; 2];
    }

    pub fn sent(&self) -> u64 {
        self.inner().sent
    }

    pub fn last(&self) -> Value {
        self.inner().last.clone()
    }

    /// Listen to the alerts and start the workers. Without the alerts' capability (the app runs them) nothing is heard.
    pub fn start(self: &Arc<Self>) {
        let (hook, hooks) = mpsc::channel::<Value>(QUEUE_MAX);
        let (osc, oscs) = mpsc::channel::<Value>(QUEUE_MAX);
        let workers = [(Output::Webhook, hooks), (Output::Osc, oscs)].map(|(out, rx)| {
            let me = Arc::clone(self);
            tokio::spawn(async move { me.work(out, rx).await })
        });
        for old in std::mem::replace(&mut *self.tasks(), workers.into()) {
            old.abort();
        }
        let queues = Queues([hook, osc]);
        self.hear_keywords(queues.clone());
        let Some(cap) = self.host.using::<AlertEventsCap>(ALERT_EVENTS) else { return };
        let me = Arc::clone(self);
        cap.0.listen(
            LISTENER,
            Box::new(move |event: &Value| {
                me.inner().last = event.clone();
                me.queue(&queues, event);
            }),
        );
    }

    fn queue(&self, queues: &Queues, event: &Value) {
        for (i, tx) in queues.0.iter().enumerate() {
            if tx.try_send(event.clone()).is_err() {
                if let Some(e) = self.inner().errors.get_mut(i) {
                    *e = DROPPED;
                }
            }
        }
    }

    /// Queue each keyword hit while the operator has them on. They are not kept as `last`: Companion's readers need not be talkback's.
    fn hear_keywords(self: &Arc<Self>, queues: Queues) {
        self.host.withdraw_all(KEY);
        let me = Arc::downgrade(self);
        self.host.listen(
            KEY,
            TALKBACK_HIT,
            Arc::new(move |hit: &str| {
                let Some(me) = me.upgrade().filter(|me| me.settings()["keywords"] == Value::Bool(true)) else { return };
                let Ok(Value::Object(mut event)) = serde_json::from_str::<Value>(hit) else { return };
                event.insert("event".to_owned(), Value::from(events::KEYWORD_HEARD));
                me.queue(&queues, &Value::Object(event));
            }),
        );
    }

    pub async fn stop(&self) {
        self.host.withdraw_all(KEY);
        if let Some(cap) = self.host.using::<AlertEventsCap>(ALERT_EVENTS) {
            cap.0.unlisten(LISTENER);
        }
        let tasks = std::mem::take(&mut *self.tasks());
        for t in tasks {
            t.abort();
            let _ = t.await;
        }
    }

    async fn work(&self, out: Output, mut rx: mpsc::Receiver<Value>) {
        while let Some(event) = rx.recv().await {
            let cfg = self.settings();
            let result = match out {
                Output::Webhook => self.send_webhook(&cfg, &event).await,
                Output::Osc => self.send_osc_if_on(&cfg, &event).await,
            };
            let mut inner = self.inner();
            // Every event passes through both queues; count it once.
            if matches!(out, Output::Webhook) {
                inner.sent += 1;
            }
            if let Some(e) = inner.errors.get_mut(out as usize) {
                *e = result.and_then(Result::err).unwrap_or_default();
            }
        }
    }

    /// `None` when the webhook is off.
    async fn send_webhook(&self, cfg: &Value, event: &Value) -> Option<Result<(), &'static str>> {
        let url = cfg["webhook"]["url"].as_str().unwrap_or("");
        if cfg["webhook"]["enabled"] != Value::Bool(true) || url.is_empty() {
            return None;
        }
        Some(http::post(self.host.net(), url, events::body(event), self.timeout).await.map_err(|e| match e {
            Failed::Moved => WEBHOOK_MOVED,
            Failed::Refused => WEBHOOK_ERROR,
            Failed::Unreachable => WEBHOOK_DOWN,
        }))
    }

    /// `None` when OSC is off.
    async fn send_osc_if_on(&self, cfg: &Value, event: &Value) -> Option<Result<(), &'static str>> {
        let host = cfg["osc"]["host"].as_str().unwrap_or("");
        if cfg["osc"]["enabled"] != Value::Bool(true) || host.is_empty() {
            return None;
        }
        let port = u16::try_from(cfg["osc"]["port"].as_i64().unwrap_or(events::DEFAULT_PORT)).unwrap_or(8000);
        Some(if self.send_osc(host, port, event).await { Ok(()) } else { Err(OSC_DOWN) })
    }

    /// Send a test event by the saved settings. It works only when something was tried and all of it got there.
    pub async fn test(&self) -> Value {
        let (cfg, event) = (self.settings(), events::test_event());
        let (hook, osc) = tokio::join!(self.send_webhook(&cfg, &event), self.send_osc_if_on(&cfg, &event));
        if hook.is_none() && osc.is_none() {
            return json!({"ok": false, "detail": NOTHING_ON});
        }
        if let Some(why) = [hook, osc].into_iter().flatten().find_map(Result::err) {
            return json!({"ok": false, "detail": why});
        }
        self.clear_errors();
        json!({"ok": true, "detail": "A test event was sent."})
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

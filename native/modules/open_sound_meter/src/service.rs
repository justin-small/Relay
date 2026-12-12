//! What runs while the module is on (`listener.py` `Service`): the socket for where Open Sound Meter is heard, and the readings it publishes to core's
//! metering under the source `open_sound_meter`.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use relay_core::caps::{MeteringCap, METERING};
use relay_core::net::UdpOptions;
use relay_core::{Health, HealthState, Host};
use serde_json::{json, Value};
use tokio::task::JoinHandle;

use crate::packet::{parse_packet, MAX_PACKET};
use crate::settings::clean_settings;
use crate::KEY;

pub const SOURCE: &str = "open_sound_meter";
pub const LABEL: &str = "Open Sound Meter";
const MAX_UNKNOWN: usize = 5;
const SAMPLE_BYTES: usize = 200;
const HEARD: Duration = Duration::from_secs(5);
const ERROR_PAUSE: Duration = Duration::from_millis(50);

struct State {
    settings: Value,
    packets: u64,
    unknown: u64,
    samples: Vec<String>,
    last: Option<Instant>,
    error: String,
    task: Option<JoinHandle<()>>,
    running: bool,
}

pub struct Service {
    host: Host,
    state: Mutex<State>,
}

impl Service {
    pub fn new(host: Host) -> Arc<Self> {
        let state = State { settings: clean_settings(&Value::Null), packets: 0, unknown: 0, samples: Vec::new(), last: None, error: String::new(), task: None, running: false };
        Arc::new(Self { host, state: Mutex::new(state) })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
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
        self.lock().running = true;
        self.open();
    }

    /// Listen where the settings say now: close what was open, forget what was counted, bind.
    fn open(self: &Arc<Self>) {
        let settings = clean_settings(&self.host.settings(KEY).unwrap_or_default());
        let mut st = self.lock();
        if let Some(t) = st.task.take() {
            t.abort();
        }
        st.settings = settings.clone();
        st.error.clear();
        st.packets = 0;
        st.unknown = 0;
        st.samples.clear();
        st.last = None;
        let port = u16::try_from(settings["port"].as_i64().unwrap_or(0)).unwrap_or(0);
        let group = settings["group"].as_str().filter(|g| !g.is_empty()).and_then(|g| g.parse().ok());
        let options = UdpOptions { port, reuse: true, group, ..UdpOptions::default() };
        let socket = match self.host.net().udp(SOURCE, &options) {
            Ok(s) => s,
            Err(e) => {
                st.error = e.message;
                return;
            }
        };
        let me = Arc::downgrade(self);
        st.task = Some(tokio::spawn(async move {
            let mut buf = vec![0u8; MAX_PACKET];
            loop {
                match socket.recv_from(&mut buf).await {
                    Ok((n, _)) => match me.upgrade() {
                        Some(s) => s.packet(&buf[..n]),
                        None => return,
                    },
                    // A UDP error says nothing about the next packet: keep listening, without spinning.
                    Err(_) => tokio::time::sleep(ERROR_PAUSE).await,
                }
            }
        }));
    }

    pub async fn stop(&self) {
        let task = {
            let mut st = self.lock();
            st.running = false;
            st.task.take()
        };
        if let Some(t) = task {
            t.abort();
            let _ = t.await;
        }
    }

    /// Listen again on where it goes now. Nothing while the module is off.
    pub fn restart(self: &Arc<Self>) {
        let running = self.lock().running;
        if running {
            self.open();
        }
    }

    /// One packet: count it, and publish what it says or keep the start of it for the page.
    pub fn packet(&self, data: &[u8]) {
        let (weighting, response, warn, limit) = {
            let mut st = self.lock();
            st.packets += 1;
            let s = &st.settings;
            (s["weighting"].as_str().unwrap_or("A").to_owned(), s["response"].as_str().unwrap_or("slow").to_owned(), s["warn_db"].clone(), s["limit_db"].clone())
        };
        let Some(mut reading) = parse_packet(data, &weighting, &response) else {
            let mut st = self.lock();
            st.unknown += 1;
            if st.samples.len() < MAX_UNKNOWN {
                st.samples.push(String::from_utf8_lossy(&data[..data.len().min(SAMPLE_BYTES)]).into_owned());
            }
            return;
        };
        self.lock().last = Some(Instant::now());
        reading.insert("warn_db".into(), warn);
        reading.insert("limit_db".into(), limit);
        if let Some(m) = self.host.using::<MeteringCap>(METERING) {
            m.0.publish(SOURCE, &Value::Object(reading));
        }
    }

    /// What the admin page shows.
    pub fn snapshot(&self) -> Value {
        let st = self.lock();
        let mut out = st.settings.clone();
        out["listening"] = json!(st.task.as_ref().is_some_and(|t| !t.is_finished()));
        out["error"] = json!(st.error);
        out["packets"] = json!(st.packets);
        out["unknown"] = json!(st.unknown);
        out["samples"] = json!(st.samples);
        out["heard"] = json!(st.last.is_some_and(|t| t.elapsed() < HEARD));
        out
    }

    pub fn health(&self) -> Health {
        let s = self.snapshot();
        if let Some(e) = s["error"].as_str().filter(|e| !e.is_empty()) {
            return Health::owned(HealthState::Error, e.to_owned());
        }
        if s["listening"] != json!(true) {
            return Health::new(HealthState::Warn, "Not listening");
        }
        if s["heard"] == json!(true) {
            return Health::new(HealthState::Ok, "Receiving readings");
        }
        Health::new(HealthState::Warn, "Listening, nothing heard yet")
    }

    /// The connection test (`Module.test`).
    pub fn test(&self) -> Value {
        let s = self.snapshot();
        if let Some(e) = s["error"].as_str().filter(|e| !e.is_empty()) {
            return json!({"ok": false, "detail": e});
        }
        if s["heard"] == json!(true) {
            return json!({"ok": true, "detail": "Readings are arriving."});
        }
        json!({"ok": false, "detail": "Nothing heard yet. Check Open Sound Meter is broadcasting to this address and port."})
    }
}

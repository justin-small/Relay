//! What runs while the module is on (`listener.py` `Service`): the socket for where Open Sound Meter is heard, and the readings it publishes to core's
//! metering under the source `open_sound_meter`.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use relay_core::caps::{MeteringCap, METERING};
use relay_core::net::UdpOptions;
use relay_core::{Health, HealthState, Host};
use serde_json::{json, Value};
use tokio::task::JoinHandle;

use crate::packet::{read_packet, Packet, MAX_PACKET};
use crate::settings::clean_settings;
use crate::KEY;

pub const SOURCE: &str = "open_sound_meter";
pub const LABEL: &str = "Open Sound Meter";
const MAX_UNKNOWN: usize = 5;
const SAMPLE_BYTES: usize = 200;
/// How long a reading counts as current: as long as core's meters show one (`relay-audio`'s `EXTERNAL_STALE`).
pub const FRESH: Duration = Duration::from_secs(5);
const ERROR_PAUSE: Duration = Duration::from_millis(50);

/// What the packets amount to. A packet arriving is not a reading: only one with a level in it is, however low the level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feed {
    /// No packet yet.
    Never,
    /// Packets have come, and none held a level.
    Unrecognized,
    Receiving,
    /// There were readings. Nothing at all arrives now.
    Lost,
    /// There were readings. Packets still arrive, and none holds a level.
    LostUnrecognized,
}

impl Feed {
    pub fn id(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::Unrecognized => "unrecognized",
            Self::Receiving => "receiving",
            Self::Lost | Self::LostUnrecognized => "lost",
        }
    }

    /// What the page and the test say.
    pub fn sentence(self) -> &'static str {
        match self {
            Self::Never => "Nothing heard yet. Check Open Sound Meter is broadcasting to this address and port.",
            Self::Unrecognized => "Packets have arrived, but Relay found no sound level in them.",
            Self::Receiving => "Readings are arriving.",
            Self::Lost => "The readings have stopped. Nothing is arriving now.",
            Self::LostUnrecognized => "The readings have stopped. Packets still arrive, but Relay finds no sound level in them.",
        }
    }
}

struct State {
    settings: Value,
    packets: u64,
    unknown: u64,
    samples: Vec<String>,
    /// When the last packet of any kind came.
    heard: Option<Instant>,
    /// When the last packet with a level in it came.
    last: Option<Instant>,
    error: String,
    task: Option<JoinHandle<()>>,
    running: bool,
}

impl State {
    fn feed(&self, fresh: Duration) -> Feed {
        let recent = |at: Option<Instant>| at.is_some_and(|t| t.elapsed() <= fresh);
        match (self.last.is_some(), self.heard.is_some()) {
            (true, _) if recent(self.last) => Feed::Receiving,
            (true, _) if recent(self.heard) => Feed::LostUnrecognized,
            (true, _) => Feed::Lost,
            (false, true) => Feed::Unrecognized,
            (false, false) => Feed::Never,
        }
    }
}

pub struct Service {
    host: Host,
    fresh: Duration,
    state: Mutex<State>,
}

impl Service {
    pub fn new(host: Host, fresh: Duration) -> Arc<Self> {
        let state = State { settings: clean_settings(&Value::Null), packets: 0, unknown: 0, samples: Vec::new(), heard: None, last: None, error: String::new(), task: None, running: false };
        Arc::new(Self { host, fresh, state: Mutex::new(state) })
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
        // Listening again in the same place (its network port moved) does not make a feed that worked a feed never heard.
        if (&st.settings["port"], &st.settings["group"]) != (&settings["port"], &settings["group"]) {
            st.last = None;
        }
        st.settings = settings.clone();
        st.error.clear();
        st.packets = 0;
        st.unknown = 0;
        st.samples.clear();
        st.heard = None;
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
            st.last = None;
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
            st.heard = Some(Instant::now());
            let s = &st.settings;
            (s["weighting"].as_str().unwrap_or("A").to_owned(), s["response"].as_str().unwrap_or("slow").to_owned(), s["warn_db"].clone(), s["limit_db"].clone())
        };
        let mut reading = match read_packet(data, &weighting, &response) {
            Packet::Reading(reading) => reading,
            Packet::NoLevel => return,
            Packet::Unknown => {
                let mut st = self.lock();
                st.unknown += 1;
                if st.samples.len() < MAX_UNKNOWN {
                    st.samples.push(String::from_utf8_lossy(&data[..data.len().min(SAMPLE_BYTES)]).into_owned());
                }
                return;
            }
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
        let feed = st.feed(self.fresh);
        out["heard"] = json!(feed == Feed::Receiving);
        out["feed"] = json!(feed.id());
        out["feed_detail"] = json!(feed.sentence());
        out["reading_age"] = json!(st.last.map(|t| t.elapsed().as_secs()));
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
        let detail = match s["feed"].as_str() {
            Some("lost") => "Listening, but the readings have stopped",
            Some("unrecognized") => "Listening, but no sound level was found in what arrived",
            _ => "Listening, nothing heard yet",
        };
        Health::new(HealthState::Warn, detail)
    }

    /// The connection test (`Module.test`).
    pub fn test(&self) -> Value {
        let s = self.snapshot();
        if let Some(e) = s["error"].as_str().filter(|e| !e.is_empty()) {
            return json!({"ok": false, "detail": e});
        }
        json!({"ok": s["heard"], "detail": s["feed_detail"]})
    }
}

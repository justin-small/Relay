#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! A fake REAPER OSC surface on 127.0.0.1 (`tests/test_reaper.py`'s `FakeReaper`): a real UDP socket that answers as REAPER's control surface does, and
//! a rig that gives the module recording stand-ins for what core offers it (stream status, alert buttons, the audit log, the schedule and Start).
#![allow(dead_code, reason = "a helper that not every test uses")]

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::caps::*;
use relay_core::future::BoxFuture;
use relay_core::{Authorizer, Host, SettingsStore, Shutdown};
use relay_module_reaper::client::{Timing, A_MARKER, A_REFRESH};
pub use relay_module_reaper::osc::{self, Arg}; // pub: relay-mock includes this file and may not name the crate itself
use relay_module_reaper::Reaper;
use serde_json::{json, Value};
use tokio::net::UdpSocket;
use tower::ServiceExt;

pub struct FState {
    pub recording: bool,
    /// `[time, name]`
    pub markers: Vec<(f64, String)>,
    /// name, armed
    pub tracks: BTreeMap<u32, (String, f64)>,
    pub bank: u32,
    pub vu: BTreeMap<u32, f64>,
    pub ignore_record: bool,
    /// Hears everything and answers nothing.
    pub silent: bool,
    pub got: Vec<(String, Vec<Arg>)>,
}

pub struct Fake {
    pub port: u16,
    sock: UdpSocket,
    relay: SocketAddr,
    state: Mutex<FState>,
}

impl Fake {
    pub async fn start(relay_port: u16) -> Arc<Self> {
        let sock = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
        let port = sock.local_addr().expect("addr").port();
        let state = FState {
            recording: false,
            markers: Vec::new(),
            tracks: BTreeMap::from([(1, ("Pastor".to_owned(), 1.0)), (2, ("Band".to_owned(), 0.0)), (3, ("Room".to_owned(), 0.0))]),
            bank: 8,
            vu: BTreeMap::from([(1, 0.5)]),
            ignore_record: false,
            silent: false,
            got: Vec::new(),
        };
        let fake = Arc::new(Self { port, sock, relay: SocketAddr::from(([127, 0, 0, 1], relay_port)), state: Mutex::new(state) });
        let me = Arc::clone(&fake);
        tokio::spawn(async move {
            let mut buf = vec![0u8; 65536];
            while let Ok((n, _)) = me.sock.recv_from(&mut buf).await {
                for (address, args) in osc::parse(&buf[..n]) {
                    me.answer(&address, &args);
                }
            }
        });
        fake
    }

    pub fn lock(&self) -> MutexGuard<'_, FState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Send messages to Relay as REAPER would.
    pub fn say(&self, msgs: &[(&str, Vec<Arg>)]) {
        for (address, args) in msgs {
            let _ = self.sock.try_send_to(&osc::message(address, args), self.relay);
        }
    }

    fn state_messages(&self) -> Vec<(String, Vec<Arg>)> {
        let s = self.lock();
        let rec = |on: bool| Arg::Float(if on { 1.0 } else { 0.0 });
        let mut out = vec![("/record".to_owned(), vec![rec(s.recording)]), ("/stop".to_owned(), vec![rec(!s.recording)]), ("/play".to_owned(), vec![rec(s.recording)]), ("/time".to_owned(), vec![Arg::Float(6.0)])];
        for n in 1..=s.bank {
            if let Some((name, armed)) = s.tracks.get(&n) {
                out.push((format!("/track/{n}/name"), vec![Arg::from(name.as_str())]));
                out.push((format!("/track/{n}/recarm"), vec![Arg::Float(*armed as f32)]));
                out.push((format!("/track/{n}/mute"), vec![Arg::Float(0.0)]));
                out.push((format!("/track/{n}/volume/db"), vec![Arg::Float(0.0)]));
                out.push((format!("/track/{n}/pan2/str"), vec![Arg::from("100W")]));
            } else {
                out.push((format!("/track/{n}/name"), vec![Arg::Str(format!("Track {n}"))]));
                out.push((format!("/track/{n}/recarm"), vec![Arg::Float(0.0)]));
                out.push((format!("/track/{n}/volume/db"), vec![Arg::Float(-150.0)]));
                out.push((format!("/track/{n}/pan2/str"), vec![Arg::from("0W")]));
            }
            if let Some(v) = s.vu.get(&n) {
                out.push((format!("/track/{n}/vu"), vec![Arg::Float(*v as f32)]));
            }
        }
        out
    }

    fn answer(&self, address: &str, args: &[Arg]) {
        let first_int = || args.first().and_then(Arg::num).map(|v| v as i64);
        self.lock().got.push((address.to_owned(), args.to_vec()));
        if self.lock().silent {
            return;
        }
        let f = |v: f32| vec![Arg::Float(v)];
        if address == "/device/track/count" {
            self.lock().bank = u32::try_from(first_int().unwrap_or(8)).unwrap_or(8).min(16);
        } else if address == "/action" && first_int() == Some(i64::from(A_REFRESH)) {
            let msgs = self.state_messages();
            self.say(&msgs.iter().map(|(a, v)| (a.as_str(), v.clone())).collect::<Vec<_>>());
        } else if address == "/record" && !self.lock().ignore_record {
            self.lock().recording = true;
            self.say(&[("/record", f(1.0)), ("/play", f(1.0)), ("/stop", f(0.0))]);
        } else if address == "/stop" {
            self.lock().recording = false;
            self.say(&[("/record", f(0.0)), ("/play", f(0.0)), ("/stop", f(1.0))]);
        } else if address == "/action" && first_int() == Some(i64::from(A_MARKER)) {
            let n = {
                let mut s = self.lock();
                s.markers.push((7.0, String::new()));
                s.markers.len()
            };
            self.say(&[("/lastmarker/number/str", vec![Arg::Str(n.to_string())]), ("/lastmarker/time", f(7.0))]);
        } else if address == "/lastmarker/name" {
            let name = args.first().and_then(Arg::text).unwrap_or("").to_owned();
            let named = self.lock().markers.last_mut().map(|m| m.1.clone_from(&name)).is_some();
            if named {
                self.say(&[("/lastmarker/name", vec![Arg::Str(name)])]);
            }
        } else if let Some(n) = address.strip_suffix("/recarm").and_then(|a| a.split('/').nth(2)).and_then(|n| n.parse::<u32>().ok()) {
            let armed = args.first().and_then(Arg::num).unwrap_or(0.0);
            let known = self.lock().tracks.get_mut(&n).map(|t| t.1 = armed).is_some();
            if known {
                self.say(&[(address, vec![Arg::Float(armed as f32)])]);
            }
        }
    }

    /// How many times Relay sent `address`.
    pub fn sent(&self, address: &str) -> usize {
        self.lock().got.iter().filter(|(a, _)| a == address).count()
    }

    pub fn got(&self, address: &str, args: &[Arg]) -> bool {
        self.lock().got.iter().any(|(a, v)| a == address && v == args)
    }

    /// How many refreshes of the whole state Relay asked for.
    pub fn refreshes(&self) -> usize {
        self.lock().got.iter().filter(|(a, v)| a == "/action" && *v == [Arg::Int(A_REFRESH)]).count()
    }

    pub fn last_marker(&self) -> Option<String> {
        self.lock().markers.last().map(|m| m.1.clone())
    }
}

/// A UDP port nobody holds right now.
pub fn free_udp_port() -> u16 {
    let s = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind");
    s.local_addr().expect("addr").port()
}

// ------------------------------------------------------------------------------------------------------------------- stand-ins for core
#[derive(Default)]
pub struct Board {
    pub presses: Mutex<Vec<(String, String)>>,
    pub on: Mutex<Vec<String>>,
    pub audit: Mutex<Vec<(String, String, String)>>,
    pub notes: Mutex<Vec<(String, String)>>,
    pub refuse: Mutex<Vec<&'static str>>,
    pub on_air: AtomicBool,
    /// The board cannot tell: the source that was on air has lost its connection.
    pub air_unknown: AtomicBool,
    pub window: AtomicBool,
    pub started: AtomicBool,
    /// What the module last told the status view about recording.
    pub recording: Mutex<Option<f64>>,
}

pub struct Streams(pub Arc<Board>);
impl StreamBoard for Streams {
    fn publish(&self, _source: &str, _e: StreamEntry) -> Result<(), &'static str> {
        Ok(())
    }
    fn clear(&self, _source: &str) {}
    fn recording(&self, _source: &str, since: Option<f64>) {
        *self.0.recording.lock().unwrap() = since;
    }
    fn on_air(&self) -> Option<bool> {
        (!self.0.air_unknown.load(Ordering::SeqCst)).then(|| self.0.on_air.load(Ordering::SeqCst))
    }
}

pub struct Buttons(pub Arc<Board>);
impl AlertButtons for Buttons {
    fn buttons(&self) -> Vec<(String, String)> {
        vec![("bad".into(), "Bad".into()), ("booth".into(), "Booth".into())]
    }
    fn exists(&self, id: &str) -> bool {
        id == "bad" || id == "booth"
    }
    fn is_on(&self, id: &str) -> bool {
        self.0.on.lock().unwrap().iter().any(|x| x == id)
    }
    fn press(&self, id: &str, sender: &str) -> bool {
        self.0.presses.lock().unwrap().push((id.to_owned(), sender.to_owned()));
        true
    }
}

impl Authorizer for Board {
    fn require<'a>(&'a self, _r: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            if self.refuse.lock().unwrap().contains(&permission) {
                let mut r = Response::new(Body::empty());
                *r.status_mut() = StatusCode::FORBIDDEN;
                return Err(r);
            }
            Ok(())
        })
    }
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, summary: &'a str, _t: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.notes.lock().unwrap().push((action.to_owned(), summary.to_owned())) })
    }
    fn record<'a>(&'a self, action: &'a str, summary: &'a str, target: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.audit.lock().unwrap().push((action.to_owned(), summary.to_owned(), target.to_owned())) })
    }
}

pub struct Store(pub Mutex<HashMap<String, Value>>);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn save(&self, key: &str, changes: &Value) -> Result<(), relay_core::AppError> {
        let mut m = self.0.lock().unwrap();
        let mut cur = m.get(key).cloned().unwrap_or_else(|| json!({}));
        for (k, v) in changes.as_object().into_iter().flatten() {
            cur[k] = v.clone();
        }
        m.insert(key.to_owned(), cur);
        Ok(())
    }
    fn replace(&self, key: &str, value: &Value) -> Result<(), relay_core::AppError> {
        self.0.lock().unwrap().insert(key.to_owned(), value.clone());
        Ok(())
    }
    fn add_secret(&self, _key: &str, _field: &str) {}
}

pub struct Rig {
    pub module: Arc<Reaper>,
    pub host: Host,
    pub store: Arc<Store>,
    pub board: Arc<Board>,
    pub fake: Arc<Fake>,
    pub relay_port: u16,
}

/// Short waits; the tick is an hour, so a test ticks the service itself with the time it wants.
pub fn quick() -> Timing {
    Timing {
        tick: Duration::from_secs(3600),
        quiet: 20.0,
        lost: 45.0,
        marker_gap: Duration::from_millis(10),
        start_grace: 15.0,
        stop_confirm: 30.0,
        unexpected: 600.0,
        heartbeat: Duration::from_secs(3600),
        retry: Duration::from_millis(50),
        test_wait: Duration::from_millis(400),
    }
}

pub async fn rig() -> Rig {
    rig_with(quick()).await
}

pub async fn rig_with(timing: Timing) -> Rig {
    let relay_port = free_udp_port();
    let fake = Fake::start(relay_port).await;
    let store = Arc::new(Store(Mutex::new(HashMap::new())));
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    host.provide("core", STREAMS, Arc::new(StreamsCap(Arc::new(Streams(std::sync::Arc::clone(&board))))));
    host.provide("core", ALERT_BUTTONS, Arc::new(AlertButtonsCap(Arc::new(Buttons(std::sync::Arc::clone(&board))))));
    let (b1, b2) = (std::sync::Arc::clone(&board), std::sync::Arc::clone(&board));
    host.provide("core", SCHEDULE_OPEN, Arc::new(ScheduleOpenCap(Box::new(move || b1.window.load(Ordering::SeqCst)))));
    host.provide("core", STREAM_RUNNING, Arc::new(StreamRunningCap(Box::new(move || b2.started.load(Ordering::SeqCst)))));
    let module = Arc::new(Reaper::new().with_timing(timing));
    relay_core::Module::attach(&*module, &host);
    Rig { module, host, store, board, fake, relay_port }
}

impl Rig {
    /// Save one computer pointing at the fake, with `extra` on top.
    pub fn configure(&self, extra: Value) {
        let mut m = json!({"id": "rec1", "name": "Record PC", "host": "127.0.0.1", "port": self.fake.port, "listen_port": self.relay_port, "stop_delay": 0, "expect": ["Pastor"], "silent_s": 5});
        for (k, v) in extra.as_object().into_iter().flatten() {
            m[k] = v.clone();
        }
        self.store.replace("reaper", &json!({"machines": [m]})).unwrap();
    }

    pub async fn start(&self) {
        relay_core::Module::start(&*self.module, self.host.clone(), json!({})).await.expect("start");
    }

    pub async fn stop(&self) {
        relay_core::Module::stop(&*self.module).await;
    }

    pub fn service(&self) -> Arc<relay_module_reaper::service::Service> {
        Arc::clone(&self.module.ctx().unwrap().service)
    }

    pub fn machine(&self) -> Arc<relay_module_reaper::machine::Machine> {
        self.service().machine("rec1").expect("machine rec1")
    }

    pub fn audit_actions(&self) -> Vec<String> {
        self.board.audit.lock().unwrap().iter().map(|a| a.0.clone()).collect()
    }

    pub async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let req = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("host", "relay.local:8443").body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        let res = relay_core::Module::routes(&*self.module).oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
}

/// Wait up to `secs` for `cond`; polls, never a fixed sleep.
pub async fn until(secs: f64, mut cond: impl FnMut() -> bool) -> bool {
    let end = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
    while tokio::time::Instant::now() < end {
        if cond() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    cond()
}

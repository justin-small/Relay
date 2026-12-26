//! The listener (`listener.py` `Listener`): joins a Tally Arbiter server as a listener client, the way a tally light does (no login), and keeps what it
//! hears: the devices, the busses and which bus each device is on. It reconnects on its own with a growing wait, and says why it is not connected in a
//! fixed sentence.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use relay_core::backoff::Backoff;
use relay_core::Net;
use serde_json::{json, Value};
use tokio::net::TcpStream; // allow-socket: the type of the stream Host::net() hands back, never opened here
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use crate::proto::{cameras_from, decode, encode_event, pinned, Frame, Pin, MAX_BUSES, MAX_DEVICES};

/// The traffic class its connection leaves by (the port the operator assigned).
pub const TRAFFIC: &str = "tally_arbiter";
const MAX_FRAME: usize = 1_000_000;
const SEND_TIMEOUT: Duration = Duration::from_secs(5);

pub const UNREACHABLE: &str = "Could not reach Tally Arbiter";
pub const CLOSED: &str = "Tally Arbiter closed the connection";
pub const LOST: &str = "Lost the connection";

/// The waits, as Python's constants. A test makes them milliseconds.
#[derive(Clone, Debug)]
pub struct Timing {
    /// Between asking for the devices and bus options again.
    pub refresh: Duration,
    /// Without a word from the server for this long the connection is dropped (more than its ping interval and timeout).
    pub quiet: Duration,
    /// Without the devices this long after asking for them, the connection is dropped: a server that fell off the
    /// network says nothing, and its last tally must not stay lit.
    pub answer: Duration,
    /// The wait before each new try; the last repeats.
    pub backoff: Vec<Duration>,
    /// Connecting and the WebSocket handshake.
    pub open: Duration,
    /// How long one read waits before the listener looks at the clock again.
    pub poll: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self { refresh: Duration::from_secs(3), quiet: Duration::from_secs(60), answer: Duration::from_secs(5), backoff: [1, 2, 4, 8, 15].map(Duration::from_secs).to_vec(), open: Duration::from_secs(5), poll: Duration::from_secs(1) }
    }
}

#[derive(Default)]
pub struct State {
    pub connected: bool,
    pub error: &'static str,
    /// The server has said which devices it has, on this connection.
    listed: bool,
    devices: Vec<Value>,
    buses: Vec<Value>,
    states: BTreeMap<String, BTreeSet<String>>,
    joined: BTreeSet<String>,
}

impl State {
    pub fn cameras(&self) -> Vec<Value> {
        cameras_from(&self.devices, &self.buses, &self.states)
    }
}

pub type OnChange = Arc<dyn Fn() + Send + Sync>;

pub struct Listener {
    pub state: Arc<Mutex<State>>,
    task: Mutex<Option<JoinHandle<()>>>,
    on_change: OnChange,
    host: String,
    port: u16,
    net: Net,
    timing: Timing,
}

fn lock(state: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Listener {
    pub fn new(net: Net, host: &str, port: u16, timing: Timing, on_change: OnChange) -> Arc<Self> {
        Arc::new(Self { state: Arc::default(), task: Mutex::new(None), on_change, host: host.to_owned(), port, net, timing })
    }

    pub fn start(self: &Arc<Self>) {
        let mut task = self.task.lock().unwrap_or_else(PoisonError::into_inner);
        if task.is_none() {
            let me = Arc::clone(self);
            *task = Some(tokio::spawn(async move { me.run().await }));
        }
    }

    pub async fn close(&self) {
        let task = self.task.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(t) = task {
            t.abort();
            let _ = t.await;
        }
        self.lost();
    }

    pub fn connected(&self) -> bool {
        lock(&self.state).connected
    }

    pub fn error(&self) -> &'static str {
        lock(&self.state).error
    }

    pub fn cameras(&self) -> Vec<Value> {
        lock(&self.state).cameras()
    }

    /// The cameras with the pinned numbers put in.
    pub fn pinned(&self, pins: &[Pin]) -> Vec<Value> {
        let s = lock(&self.state);
        pinned(s.cameras(), &s.devices, pins)
    }

    /// The devices with an id, `{"id", "name", "at"}` with the place in the list; `None` until the server has listed them.
    pub fn devices(&self) -> Option<Vec<Value>> {
        let s = lock(&self.state);
        s.listed.then(|| (1..).zip(&s.devices).filter_map(|(at, d): (u64, _)| Some(json!({"id": d["id"].as_str()?, "name": d["name"].as_str().unwrap_or(""), "at": at}))).collect())
    }

    fn lost(&self) {
        let was = {
            let mut s = lock(&self.state);
            let was = s.connected;
            s.connected = false;
            s.listed = false;
            s.devices.clear();
            s.buses.clear();
            s.states.clear();
            s.joined.clear();
            was
        };
        if was {
            (self.on_change)();
        }
    }

    async fn run(&self) {
        let mut backoff = Backoff::default();
        loop {
            let began = Instant::now();
            if let Err(why) = self.once().await {
                lock(&self.state).error = why;
            }
            self.lost();
            tokio::time::sleep(backoff.pause(&self.timing.backoff, began.elapsed())).await;
        }
    }

    /// One connection, from the handshake until it ends. `Ok` is the server closing it politely; `Err` is the sentence for why it ended.
    async fn once(&self) -> Result<(), &'static str> {
        let url = format!("ws://{}:{}/socket.io/?EIO=4&transport=websocket", self.host, self.port);
        let tcp = self.net.connect_tcp(TRAFFIC, &self.host, self.port, self.timing.open).await.map_err(|_| UNREACHABLE)?;
        let config = WebSocketConfig::default().max_message_size(Some(MAX_FRAME)).max_frame_size(Some(MAX_FRAME));
        let (mut ws, _) = tokio::time::timeout(self.timing.open, tokio_tungstenite::client_async_with_config(url, tcp, Some(config))).await.map_err(|_| UNREACHABLE)?.map_err(|_| UNREACHABLE)?;
        let mut heard = Instant::now();
        let mut next_refresh = Instant::now();
        let mut greeted = false;
        // When the oldest unanswered request for the devices went.
        let mut asked: Option<Instant> = None;
        loop {
            if heard.elapsed() > self.timing.quiet || asked.is_some_and(|at| at.elapsed() > self.timing.answer) {
                return Err(UNREACHABLE);
            }
            if greeted && Instant::now() >= next_refresh {
                asked.get_or_insert_with(Instant::now);
                send(&mut ws, encode_event("devices", &[])).await?;
                send(&mut ws, encode_event("bus_options", &[])).await?;
                next_refresh = Instant::now() + self.timing.refresh;
            }
            let frame = match tokio::time::timeout(self.timing.poll, ws.next()).await {
                Err(_) => continue,
                Ok(None | Some(Err(_))) => return Err(CLOSED),
                Ok(Some(Ok(frame))) => frame,
            };
            let text = match frame {
                Message::Text(t) => t,
                Message::Close(_) => return Err(CLOSED),
                _ => continue,
            };
            heard = Instant::now();
            match decode(text.as_str()) {
                Frame::Open(_) => send(&mut ws, "40".to_owned()).await?,
                Frame::Ping => send(&mut ws, "3".to_owned()).await?,
                Frame::Connect => {
                    greeted = true;
                    let mut s = lock(&self.state);
                    s.connected = true;
                    s.error = "";
                }
                Frame::Close => return Ok(()),
                Frame::Event(name, args) => {
                    if name == "devices" {
                        asked = None;
                    }
                    self.event(&mut ws, &name, &args).await?;
                }
                Frame::Pong | Frame::Other => {}
            }
        }
    }

    async fn event(&self, ws: &mut Ws, name: &str, args: &[Value]) -> Result<(), &'static str> {
        let list = args.first().and_then(Value::as_array);
        match (name, list) {
            ("bus_options", Some(buses)) => {
                lock(&self.state).buses = buses.iter().take(MAX_BUSES).cloned().collect();
                (self.on_change)();
            }
            ("devices", Some(devices)) => {
                let devices: Vec<Value> = devices.iter().take(MAX_DEVICES).cloned().collect();
                let fresh: Vec<String> = {
                    let mut s = lock(&self.state);
                    let ids: Vec<String> = devices.iter().filter_map(|d| d["id"].as_str().map(str::to_owned)).collect();
                    s.devices = devices;
                    s.listed = true;
                    ids.into_iter().filter(|id| s.joined.insert(id.clone())).collect()
                };
                for id in fresh {
                    let join = json!({"deviceId": id, "listenerType": "relay", "canBeReassigned": false, "canBeFlashed": false, "supportsChat": false});
                    send(ws, encode_event("listenerclient_connect", &[join])).await?;
                }
                (self.on_change)();
            }
            ("device_states", Some(changes)) => {
                {
                    let mut s = lock(&self.state);
                    for st in changes {
                        let (Some(device), Some(bus)) = (st["deviceId"].as_str(), st["busId"].as_str()) else { continue };
                        let on = s.states.entry(device.to_owned()).or_default();
                        // Python's `sources` is a list: on while it is not empty (or any other truthy value).
                        if truthy(&st["sources"]) {
                            on.insert(bus.to_owned());
                        } else {
                            on.remove(bus);
                        }
                    }
                }
                (self.on_change)();
            }
            _ => {}
        }
        Ok(())
    }
}

type Ws = WebSocketStream<TcpStream>;

async fn send(ws: &mut Ws, text: String) -> Result<(), &'static str> {
    tokio::time::timeout(SEND_TIMEOUT, ws.send(Message::text(text))).await.map_err(|_| LOST)?.map_err(|_| CLOSED)
}

/// Python's truth of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

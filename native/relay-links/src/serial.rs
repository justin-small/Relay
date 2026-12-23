//! Byte links (`app/serialio.py`): serial over TCP or UDP, and a local serial port, with framing and reconnect.
//!
//! A `Link` keeps itself connected (backing off between tries), says whether it is connected and why not (`state()`), and
//! runs one request at a time, because a serial line is half-duplex.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use relay_core::{backoff::HEALTHY, net::resolve_v4, Net, UdpOptions};
use serde_json::{json, Map, Value};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::UdpSocket; // allow-socket: the socket is made by the routed Net
use tokio::sync::{watch, Mutex as AsyncMutex, MutexGuard as AsyncGuard};
use tokio::task::JoinHandle;
use tokio::time::{timeout, Instant};
use crate::parity::{Stick, STICK_PARITY};
use tokio_serial::{DataBits, FlowControl, Parity as SerialParity, SerialPortBuilderExt, SerialPortType, StopBits};

use crate::{epoch, host_of, int_of, text_of, Error, BACKOFF};

pub const TERMINATORS: [(&str, &[u8]); 4] = [("cr", b"\r"), ("lf", b"\n"), ("nul", b"\x00"), ("crlf", b"\r\n")];
const PARITIES: [&str; 5] = ["none", "even", "odd", "mark", "space"];
const FLOWS: [&str; 3] = ["none", "rtscts", "xonxoff"];
/// Bytes kept for a reader that has not asked yet; the oldest go first.
pub const BUFFER_MAX: usize = 65536;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// The bytes a named terminator stands for.
pub fn terminator(name: &str) -> Option<&'static [u8]> {
    TERMINATORS.iter().find(|(n, _)| *n == name).map(|(_, t)| *t)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Settings {
    Tcp { host: String, port: u16 },
    Udp { host: String, port: u16 },
    Serial { device: String, baud: u32, databits: u8, parity: String, stopbits: u8, flow: String },
}

fn number(raw: Option<&Value>, key: &str, low: i64, high: i64, default: Option<i64>) -> Result<i64, Error> {
    let empty = matches!(raw, None | Some(Value::Null)) || raw.and_then(Value::as_str) == Some("");
    if let (true, Some(d)) = (empty, default) {
        return Ok(d);
    }
    let value = raw.and_then(int_of).ok_or_else(|| Error::new(format!("Enter a whole number for {key}.")))?;
    if !(low..=high).contains(&value) {
        let mut name = key.to_owned();
        name[..1].make_ascii_uppercase();
        return Err(Error::new(format!("{name} must be from {low} to {high}.")));
    }
    Ok(value)
}

impl Settings {
    /// Settings from what an operator typed (`clean_link`). Only the keys of the chosen kind are kept.
    pub fn clean(raw: &Value) -> Result<Self, Error> {
        let get = |k: &str| raw.get(k);
        let or = |k: &str, d: &str| {
            let t = text_of(get(k));
            if t.is_empty() { d.to_owned() } else { t.to_lowercase() }
        };
        let kind = or("kind", "tcp");
        if kind == "tcp" || kind == "udp" {
            let host = host_of(get("host")).ok_or_else(|| Error::new("Enter the address of the serial server."))?;
            let port = number(get("port"), "port", 1, 65535, None)? as u16;
            return Ok(if kind == "tcp" { Self::Tcp { host, port } } else { Self::Udp { host, port } });
        }
        if kind != "serial" {
            return Err(Error::new("Choose serial over TCP, serial over UDP or a local serial port."));
        }
        let device = text_of(get("device")).split_whitespace().collect::<Vec<_>>().join(" ");
        if device.is_empty() || device.chars().count() > 200 {
            return Err(Error::new("Choose a serial port."));
        }
        let (parity, flow) = (or("parity", "none"), or("flow", "none"));
        if !PARITIES.contains(&parity.as_str()) {
            return Err(Error::new("Parity is none, even, odd, mark or space."));
        }
        if !FLOWS.contains(&flow.as_str()) {
            return Err(Error::new("Flow control is none, rtscts or xonxoff."));
        }
        let stopbits = match get("stopbits") {
            None | Some(Value::Null) => 1,
            Some(v) => match (v.as_i64(), v.as_str()) {
                (Some(1), _) | (_, Some("" | "1")) => 1,
                (Some(2), _) | (_, Some("2")) => 2,
                _ => return Err(Error::new("Stop bits are 1 or 2.")),
            },
        };
        let baud = number(get("baud"), "baud rate", 50, 4_000_000, Some(9600))? as u32;
        let databits = number(get("databits"), "data bits", 5, 8, Some(8))? as u8;
        Ok(Self::Serial { device, baud, databits, parity, stopbits, flow })
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Tcp { .. } => "tcp",
            Self::Udp { .. } => "udp",
            Self::Serial { .. } => "serial",
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::Tcp { host, port } | Self::Udp { host, port } => json!({"kind": self.kind(), "host": host, "port": port}),
            Self::Serial { device, baud, databits, parity, stopbits, flow } => {
                let mut m = Map::new();
                for (k, v) in [
                    ("kind", json!("serial")),
                    ("device", json!(device)),
                    ("baud", json!(baud)),
                    ("databits", json!(databits)),
                    ("parity", json!(parity)),
                    ("stopbits", json!(stopbits)),
                    ("flow", json!(flow)),
                ] {
                    m.insert(k.to_owned(), v);
                }
                Value::Object(m)
            }
        }
    }
}

/// The serial ports this computer has: `[{"device", "description"}]`. A listing the OS cannot make is an empty list.
pub async fn list_ports() -> Vec<Value> {
    // The operating system's enumeration blocks.
    let mut found = tokio::task::spawn_blocking(tokio_serial::available_ports).await.ok().and_then(Result::ok).unwrap_or_default();
    // macOS lists each port twice; the "cu" one is the one that opens without waiting for a carrier.
    found.retain(|p| !(cfg!(target_os = "macos") && p.port_name.starts_with("/dev/tty.")));
    found.sort_by(|a, b| a.port_name.cmp(&b.port_name));
    found
        .into_iter()
        .map(|p| {
            let description = match p.port_type {
                SerialPortType::UsbPort(u) => u.product.unwrap_or_default(),
                _ => String::new(),
            };
            json!({"device": p.port_name, "description": description})
        })
        .collect()
}

/// (index, length) of the earliest terminator in `buf`, the longest one where several start at the same place.
pub fn find(buf: &[u8], terminators: &[&[u8]]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for t in terminators.iter().filter(|t| !t.is_empty()) {
        if let Some(at) = buf.windows(t.len()).position(|w| w == *t) {
            if best.is_none_or(|(b, len)| at < b || (at == b && t.len() > len)) {
                best = Some((at, t.len()));
            }
        }
    }
    best
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub connected: bool,
    pub last_error: String,
    pub last_error_at: f64,
    pub since: f64,
    pub attempts: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

impl State {
    pub fn to_json(&self) -> Value {
        json!({"connected": self.connected, "last_error": self.last_error,
               "last_error_at": (self.last_error_at > 0.0).then_some(self.last_error_at),
               "connected_since": self.connected.then_some(self.since), "attempts": self.attempts,
               "bytes_in": self.bytes_in, "bytes_out": self.bytes_out})
    }
}

type Writer = Box<dyn AsyncWrite + Send + Unpin>;

enum Out {
    Stream(Writer),
    Udp(Arc<UdpSocket>),
}

enum In {
    Stream(Box<dyn AsyncRead + Send + Unpin>),
    Udp(Arc<UdpSocket>),
}

#[derive(Default)]
struct Shared {
    state: State,
    buf: Vec<u8>,
    /// How many bytes have left the front of `buf`, so a reader can tell where it had got to.
    gone: u64,
}

impl Shared {
    fn forget(&mut self) {
        self.gone += self.buf.len() as u64;
        self.buf.clear();
    }

    fn take(&mut self, n: usize) -> Vec<u8> {
        let n = n.min(self.buf.len());
        self.gone += n as u64;
        self.buf.drain(..n).collect()
    }
}

struct Inner {
    settings: Settings,
    traffic: String,
    net: Net,
    backoff: (Duration, Duration),
    shared: Mutex<Shared>,
    /// Bumped on every change to `shared`, so a waiting reader looks again.
    changed: watch::Sender<u64>,
    writer: AsyncMutex<Option<Out>>,
    exchange: AsyncMutex<()>,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn bump(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    fn fail(&self, sentence: &str) {
        let mut s = self.lock();
        sentence.clone_into(&mut s.state.last_error);
        s.state.last_error_at = epoch();
        drop(s);
        self.bump();
    }

    fn feed(&self, data: &[u8]) {
        let mut s = self.lock();
        s.state.bytes_in += data.len() as u64;
        s.buf.extend_from_slice(data);
        let extra = s.buf.len().saturating_sub(BUFFER_MAX);
        s.gone += extra as u64;
        s.buf.drain(..extra);
        drop(s);
        self.bump();
    }

    async fn open(&self) -> Result<(In, Out), String> {
        match &self.settings {
            Settings::Tcp { host, port } => {
                let stream = self.net.connect_tcp(&self.traffic, host, *port, CONNECT_TIMEOUT).await.map_err(|e| e.message)?;
                let (r, w) = stream.into_split();
                Ok((In::Stream(Box::new(r)), Out::Stream(Box::new(w))))
            }
            Settings::Udp { host, port } => {
                let to = tokio::time::timeout(CONNECT_TIMEOUT, resolve_v4(host, *port))
                    .await
                    .map_err(|_| "The serial server could not be reached.".to_owned())?
                    .map_err(|e| e.message)?;
                let sock = self.net.udp(&self.traffic, &UdpOptions::default()).map_err(|e| e.message)?;
                sock.connect(to).await.map_err(|_| "The serial server could not be reached.".to_owned())?;
                let sock = Arc::new(sock);
                Ok((In::Udp(std::sync::Arc::clone(&sock)), Out::Udp(sock)))
            }
            Settings::Serial { device, baud, databits, parity, stopbits, flow } => {
                let refused = || format!("Could not open the serial port {device}.");
                let stuck = matches!(parity.as_str(), "mark" | "space");
                let mark = parity == "mark";
                let cannot = || "This computer's serial driver cannot use mark or space parity.".to_owned();
                if stuck && !STICK_PARITY {
                    return Err(cannot());
                }
                let parity = match parity.as_str() {
                    "even" => SerialParity::Even,
                    "odd" => SerialParity::Odd,
                    _ => SerialParity::None,
                };
                let bits = match databits {
                    5 => DataBits::Five,
                    6 => DataBits::Six,
                    7 => DataBits::Seven,
                    _ => DataBits::Eight,
                };
                let flow = match flow.as_str() {
                    "rtscts" => FlowControl::Hardware,
                    "xonxoff" => FlowControl::Software,
                    _ => FlowControl::None,
                };
                let builder = tokio_serial::new(device, *baud)
                    .data_bits(bits)
                    .parity(parity)
                    .stop_bits(if *stopbits == 2 { StopBits::Two } else { StopBits::One })
                    .flow_control(flow);
                // Opening a device can block, so it is done off the async workers.
                let name = device.clone();
                let opened = tokio::task::spawn_blocking(move || {
                    let refused = || format!("Could not open the serial port {name}.");
                    // Held until the parity is set (`parity`): opened first, because the library then has the port to itself.
                    let stick = if stuck { Some(Stick::prepare(&name).ok_or_else(refused)?) } else { None };
                    let port = builder.open_native_async().map_err(|_| refused())?;
                    if stick.is_some_and(|s| !s.apply(&port, mark)) {
                        return Err(cannot());
                    }
                    Ok(port)
                });
                let port = opened.await.map_err(|_| refused())??;
                let (r, w) = tokio::io::split(port);
                Ok((In::Stream(Box::new(r)), Out::Stream(Box::new(w))))
            }
        }
    }

    /// Feed what arrives until the connection ends; returns the sentence for why it ended.
    async fn pump(&self, mut from: In) -> &'static str {
        let serial = matches!(self.settings, Settings::Serial { .. });
        let mut chunk = vec![0u8; 65536];
        loop {
            match &mut from {
                In::Stream(r) => match r.read(&mut chunk).await {
                    Ok(0) if serial => return "The serial port was closed.",
                    Ok(0) => return "The serial server closed the connection.",
                    Ok(n) => self.feed(&chunk[..n]),
                    Err(_) if serial => return "The serial port stopped answering.",
                    Err(_) => return "The connection to the serial server was lost.",
                },
                In::Udp(s) => match s.recv(&mut chunk).await {
                    Ok(n) => self.feed(&chunk[..n]),
                    Err(_) => return "The serial server could not be reached.",
                },
            }
        }
    }

    async fn drop_channel(&self) {
        self.lock().state.connected = false;
        self.bump();
        self.writer.lock().await.take();
    }

    async fn run(self: Arc<Self>) {
        let (low, high) = self.backoff;
        let mut wait = low;
        loop {
            self.lock().state.attempts += 1;
            match self.open().await {
                Err(sentence) => self.fail(&sentence),
                Ok((from, to)) => {
                    *self.writer.lock().await = Some(to);
                    {
                        let mut s = self.lock();
                        s.forget();
                        s.state.connected = true;
                        s.state.since = epoch();
                        s.state.attempts = 0;
                        s.state.last_error.clear();
                    }
                    self.bump();
                    let up = Instant::now();
                    let why = self.pump(from).await;
                    // Only a link that stayed up starts the waits over: a server that accepts and hangs up does not.
                    if up.elapsed() >= HEALTHY {
                        wait = low;
                    }
                    self.fail(why);
                    self.drop_channel().await;
                }
            }
            tokio::time::sleep(wait).await; // allow-sleep: the pause before the next try
            wait = high.min(wait * 2);
        }
    }
}

/// One serial connection. Start it, use it, close it. Dropping it closes it.
pub struct Link {
    inner: Arc<Inner>,
    task: AsyncMutex<Option<JoinHandle<()>>>,
    abort: Mutex<Option<tokio::task::AbortHandle>>,
}

impl Link {
    pub fn new(settings: Settings, net: Net, traffic: &str) -> Self {
        Self::with_backoff(settings, net, traffic, BACKOFF)
    }

    pub fn with_backoff(settings: Settings, net: Net, traffic: &str, backoff: (Duration, Duration)) -> Self {
        let inner = Arc::new(Inner {
            settings,
            traffic: traffic.to_owned(),
            net,
            backoff,
            shared: Mutex::default(),
            changed: watch::Sender::new(0),
            writer: AsyncMutex::new(None),
            exchange: AsyncMutex::new(()),
        });
        Self { inner, task: AsyncMutex::new(None), abort: Mutex::new(None) }
    }

    pub fn settings(&self) -> &Settings {
        &self.inner.settings
    }

    fn spawn(&self) -> JoinHandle<()> {
        let task = tokio::spawn(std::sync::Arc::clone(&self.inner).run());
        *self.abort.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(task.abort_handle());
        task
    }

    pub async fn start(&self) {
        let mut task = self.task.lock().await;
        if task.is_none() {
            *task = Some(self.spawn());
        }
    }

    async fn stop(&self, task: Option<JoinHandle<()>>) {
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
        self.inner.drop_channel().await;
    }

    pub async fn close(&self) {
        let mut task = self.task.lock().await;
        let running = task.take();
        self.stop(running).await;
    }

    /// Drop the connection and try again now (the network port it uses changed).
    pub async fn reconnect(&self) {
        let mut task = self.task.lock().await;
        if task.is_some() {
            let running = task.take();
            self.stop(running).await;
            *task = Some(self.spawn());
        }
    }

    pub fn state(&self) -> State {
        self.inner.lock().state.clone()
    }

    /// Wait until it has connected, or (with `or_failed`) until its first try has failed. True when it is connected.
    async fn wait(&self, limit: Duration, or_failed: bool) -> bool {
        let mut seen = self.inner.changed.subscribe();
        let deadline = Instant::now() + limit;
        loop {
            let s = self.state();
            if s.connected || (or_failed && !s.last_error.is_empty()) {
                return s.connected;
            }
            if tokio::time::timeout_at(deadline, seen.changed()).await.is_err() {
                return self.state().connected;
            }
        }
    }

    pub async fn wait_connected(&self, limit: Duration) -> bool {
        self.wait(limit, false).await
    }

    /// For a Test: it keeps retrying, but a Test must not wait for that.
    pub async fn settle(&self, limit: Duration) -> bool {
        self.wait(limit, true).await
    }

    /// Forget what has arrived and not been read.
    pub fn clear(&self) {
        self.inner.lock().forget();
    }

    /// Holds the line for one request and its reply. `request` does this itself.
    pub async fn exchange(&self) -> AsyncGuard<'_, ()> {
        self.inner.exchange.lock().await
    }

    pub async fn send(&self, data: &[u8]) -> Result<(), Error> {
        let serial = matches!(self.inner.settings, Settings::Serial { .. });
        let failed = || Error::new(if serial { "Could not write to the serial port." } else { "Could not send to the serial server." });
        let mut writer = self.inner.writer.lock().await;
        if !self.state().connected {
            return Err(Error::new("Not connected."));
        }
        match writer.as_mut() {
            None => return Err(Error::new("Not connected.")),
            Some(Out::Udp(s)) => {
                // A datagram that cannot go is lost, as any datagram may be.
                let _ = s.send(data).await;
            }
            Some(Out::Stream(w)) => {
                let write = async {
                    w.write_all(data).await?;
                    w.flush().await
                };
                if !matches!(timeout(WRITE_TIMEOUT, write).await, Ok(Ok(()))) {
                    return Err(failed());
                }
            }
        }
        drop(writer);
        self.inner.lock().state.bytes_out += data.len() as u64;
        Ok(())
    }

    /// Wait until `ready` says how many bytes of the buffer to take, then take them.
    async fn read(&self, mut ready: impl FnMut(&[u8], u64) -> Result<Option<usize>, Error>, limit: Duration) -> Result<Vec<u8>, Error> {
        let mut seen = self.inner.changed.subscribe();
        let deadline = Instant::now() + limit;
        loop {
            {
                let mut s = self.inner.lock();
                if let Some(n) = ready(&s.buf, s.gone)? {
                    return Ok(s.take(n));
                }
                if !s.state.connected {
                    return Err(Error::new("The connection was lost."));
                }
            }
            if tokio::time::timeout_at(deadline, seen.changed()).await.is_err() {
                return Err(Error::new("The device did not answer in time."));
            }
        }
    }

    pub async fn read_exactly(&self, n: usize, limit: Duration) -> Result<Vec<u8>, Error> {
        self.read(|buf, _| Ok((buf.len() >= n).then_some(n)), limit).await
    }

    /// Everything up to and including the first terminator. `most` bytes with none is an error.
    pub async fn read_until(&self, terminators: &[&[u8]], limit: Duration, most: usize) -> Result<Vec<u8>, Error> {
        // Only what is new is searched, with enough before it for a terminator that arrived in two pieces.
        let tail = terminators.iter().map(|t| t.len()).max().unwrap_or(1).saturating_sub(1);
        let mut searched = 0u64;
        self.read(
            move |buf, gone| {
                let from = usize::try_from(searched.saturating_sub(gone)).unwrap_or(0).min(buf.len());
                match find(buf.get(from..).unwrap_or_default(), terminators) {
                    Some((at, len)) => Ok(Some(from + at + len)),
                    None if buf.len() > most => Err(Error::new("The reply had no end.")),
                    None => {
                        searched = gone + buf.len().saturating_sub(tail) as u64;
                        Ok(None)
                    }
                }
            },
            limit,
        )
        .await
    }

    /// Send `data` and wait for a reply ended by `until`. One request is in flight at a time; anything unread from before is
    /// dropped first.
    pub async fn request(&self, data: &[u8], until: &[&[u8]], limit: Duration, most: usize) -> Result<Vec<u8>, Error> {
        let _line = self.exchange().await;
        self.clear();
        self.send(data).await?;
        self.read_until(until, limit, most).await
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        if let Some(task) = self.abort.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            task.abort();
        }
    }
}

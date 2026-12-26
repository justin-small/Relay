//! The client (`client.py` `Client`): follows one analyser over a WebSocket through the `prodmesh_rta` traffic class's network port, publishes what it
//! measures to core's metering, and reconnects on its own with a growing wait. The reason it is not connected is a fixed sentence.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use relay_core::caps::{MeteringCap, METERING};
use relay_core::{Host, Net};
use rustls::pki_types::ServerName;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::WebSocketStream;
use url::Url;

use crate::message::parse_message;

/// The traffic class its connection leaves by (the port the operator assigned).
pub const TRAFFIC: &str = "prodmesh_rta";
pub const SOURCE: &str = "prodmesh_rta";
pub const MAX_FRAME: usize = 200_000;
pub const UNREACHABLE: &str = "Could not reach the analyser";
const MAX_UNKNOWN: usize = 5;
const SAMPLE_CHARS: usize = 200;

/// The waits, as Python's constants. A test makes them milliseconds.
#[derive(Clone, Debug)]
pub struct Timing {
    /// The wait before each new try; the last repeats.
    pub backoff: Vec<Duration>,
    /// Without a text message for this long the connection is dropped.
    pub quiet: Duration,
    /// Connecting, the TLS handshake and the WebSocket handshake.
    pub open: Duration,
    /// How long one read waits before the client looks at the clock again.
    pub poll: Duration,
    /// How long a reading counts as current: as long as core's meters show one (`relay-audio`'s `EXTERNAL_STALE`).
    pub fresh: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self { backoff: [1, 2, 4, 8, 15].map(Duration::from_secs).to_vec(), quiet: Duration::from_secs(30), open: Duration::from_secs(5), poll: Duration::from_secs(1), fresh: Duration::from_secs(5) }
    }
}

/// What the analyser's messages amount to, apart from whether it is connected. Only a level or a spectrum is a reading: a signal state or a loudness
/// figure is not one, and neither is a message Relay cannot read. A very quiet reading is still a reading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Feed {
    /// No message yet.
    #[default]
    Never,
    /// Messages arrive, and none could be read.
    Unrecognized,
    /// Messages are read, and none has held a level or a spectrum.
    SignalOnly,
    Receiving,
    /// There were readings, and there are none now. This outlives a connection, so an analyser that comes back without them is not called new.
    Lost,
}

impl Feed {
    pub fn id(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::Unrecognized => "unrecognized",
            Self::SignalOnly => "signal_only",
            Self::Receiving => "receiving",
            Self::Lost => "lost",
        }
    }

    /// What the page, the status and the test say while connected.
    pub fn sentence(self) -> &'static str {
        match self {
            Self::Never => "Connected, but nothing has arrived yet.",
            Self::Unrecognized => "Connected, but Relay cannot read what arrives.",
            Self::SignalOnly => "Connected, but no sound level or spectrum has arrived.",
            Self::Receiving => "Readings are arriving.",
            Self::Lost => "Connected, but the readings have stopped.",
        }
    }
}

#[derive(Default)]
struct State {
    connected: bool,
    error: &'static str,
    signal: String,
    lufs: Option<(f64, Instant)>,
    messages: u64,
    unknown: u64,
    samples: Vec<String>,
    /// When the last level or spectrum came, on this connection or an earlier one.
    read: Option<Instant>,
}

impl State {
    fn feed(&self, fresh: Duration) -> Feed {
        match self.read {
            Some(at) if at.elapsed() <= fresh => Feed::Receiving,
            Some(_) => Feed::Lost,
            None if self.messages == 0 => Feed::Never,
            None if self.messages == self.unknown => Feed::Unrecognized,
            None => Feed::SignalOnly,
        }
    }
}

/// What the admin page shows of a client.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub connected: bool,
    pub error: &'static str,
    pub signal: String,
    pub lufs: Option<f64>,
    pub messages: u64,
    pub unknown: u64,
    pub samples: Vec<String>,
    pub feed: Feed,
    /// Whole seconds since the last reading.
    pub reading_age: Option<u64>,
}

pub struct Client {
    host: Host,
    url: String,
    warn_db: f64,
    limit_db: f64,
    timing: Timing,
    state: Mutex<State>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Client {
    pub fn new(host: Host, url: &str, warn_db: f64, limit_db: f64, timing: Timing) -> Arc<Self> {
        Arc::new(Self { host, url: url.to_owned(), warn_db, limit_db, timing, state: Mutex::default(), task: Mutex::new(None) })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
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
        self.lock().connected = false;
    }

    pub fn seen(&self) -> Seen {
        let s = self.lock();
        Seen {
            connected: s.connected,
            error: s.error,
            signal: s.signal.clone(),
            lufs: s.lufs.filter(|(_, at)| at.elapsed() <= self.timing.fresh).map(|(v, _)| v),
            messages: s.messages,
            unknown: s.unknown,
            samples: s.samples.clone(),
            feed: s.feed(self.timing.fresh),
            reading_age: s.read.map(|at| at.elapsed().as_secs()),
        }
    }

    /// Take over when the last reading came from the client this one replaces, when both follow the same address: a changed network port does not make
    /// a feed that worked a feed never heard.
    pub fn follow_on(&self, old: &Self) {
        if self.url == old.url {
            let read = old.lock().read;
            self.lock().read = read;
        }
    }

    async fn run(&self) {
        let mut attempt = 0usize;
        loop {
            match self.once().await {
                Connected::Yes => attempt = 0,
                Connected::No => {}
            }
            self.lock().connected = false;
            let wait = self.timing.backoff.get(attempt.min(self.timing.backoff.len().saturating_sub(1))).copied().unwrap_or(Duration::from_secs(1));
            attempt += 1;
            tokio::time::sleep(wait).await;
        }
    }

    /// One connection, from the handshake until it ends. It always ends (the analyser closing is as good as it vanishing), with the sentence for why.
    async fn once(&self) -> Connected {
        let Ok(url) = Url::parse(&self.url) else {
            self.lock().error = UNREACHABLE;
            return Connected::No;
        };
        match tokio::time::timeout(self.timing.open, connect(self.host.net(), &url, &self.url)).await {
            Ok(Some(Socket::Plain(ws))) => self.follow(*ws).await,
            Ok(Some(Socket::Tls(ws))) => self.follow(*ws).await,
            _ => {
                self.lock().error = UNREACHABLE;
                Connected::No
            }
        }
    }

    async fn follow<S: AsyncRead + AsyncWrite + Unpin>(&self, mut ws: WebSocketStream<S>) -> Connected {
        {
            let mut s = self.lock();
            s.connected = true;
            s.error = "";
        }
        let mut heard = Instant::now();
        loop {
            if heard.elapsed() > self.timing.quiet {
                break;
            }
            let frame = match tokio::time::timeout(self.timing.poll, ws.next()).await {
                Err(_) => continue,
                Ok(Some(Ok(frame))) => frame,
                Ok(_) => break,
            };
            match frame {
                Frame::Text(t) => {
                    heard = Instant::now();
                    self.message(t.as_str());
                }
                Frame::Close(_) => break,
                _ => {}
            }
        }
        // What it said belongs to that connection: the page must not show a signal from an analyser that has gone.
        let mut s = self.lock();
        s.error = UNREACHABLE;
        (s.messages, s.unknown, s.lufs) = (0, 0, None);
        s.signal.clear();
        drop(s);
        Connected::Yes
    }

    /// One text message: count it, and publish what it says or keep the start of it for the page.
    pub fn message(&self, frame: &str) {
        let got = parse_message(frame);
        let mut s = self.lock();
        s.messages += 1;
        let Some(got) = got else {
            s.unknown += 1;
            if s.samples.len() < MAX_UNKNOWN {
                s.samples.push(frame.chars().take(SAMPLE_CHARS).collect());
            }
            return;
        };
        if !got.signal.is_empty() {
            s.signal = got.signal;
        }
        if let Some(lufs) = got.lufs {
            s.lufs = Some((lufs, Instant::now()));
        }
        if !got.reading.is_empty() {
            s.read = Some(Instant::now());
        }
        drop(s);
        if !got.reading.is_empty() {
            let mut reading = got.reading;
            reading.insert("warn_db".into(), Value::from(self.warn_db));
            reading.insert("limit_db".into(), Value::from(self.limit_db));
            if let Some(m) = self.host.using::<MeteringCap>(METERING) {
                m.0.publish(SOURCE, &Value::Object(reading));
            }
        }
    }
}

enum Connected {
    Yes,
    No,
}

enum Socket {
    Plain(Box<WebSocketStream<tokio::net::TcpStream>>), // allow-socket: the type of the stream Host::net() hands back, never opened here
    Tls(Box<WebSocketStream<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>>), // allow-socket: as above
}

/// The routed connection and the WebSocket handshake over it, through TLS for `wss`. `None` for anything that goes wrong.
async fn connect(net: &Net, url: &Url, request: &str) -> Option<Socket> {
    let secure = match url.scheme() {
        "ws" => false,
        "wss" => true,
        _ => return None,
    };
    let host = url.host_str()?.trim_start_matches('[').trim_end_matches(']').to_owned();
    let port = url.port_or_known_default()?;
    let tcp = net.connect_tcp(TRAFFIC, &host, port, Duration::from_secs(5)).await.ok()?;
    let config = WebSocketConfig::default().max_message_size(Some(MAX_FRAME)).max_frame_size(Some(MAX_FRAME));
    if secure {
        let name = ServerName::try_from(host).ok()?;
        let stream = relay_core::http::public_tls().connect(name, tcp).await.ok()?;
        let (ws, _) = tokio_tungstenite::client_async_with_config(request, stream, Some(config)).await.ok()?;
        Some(Socket::Tls(Box::new(ws)))
    } else {
        let (ws, _) = tokio_tungstenite::client_async_with_config(request, tcp, Some(config)).await.ok()?;
        Some(Socket::Plain(Box::new(ws)))
    }
}

//! MQTT 3.1.1 over a routed TCP or TLS connection (`app/mqttclient.py`). It connects by itself, reconnects with a backoff
//! and subscribes again after a reconnect. QoS 0 and 1; a subscription asks for at most 1.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use relay_core::{backoff::HEALTHY, Net};
use rustls::pki_types::{pem::PemObject, CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use serde_json::{json, Map, Value};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot, watch, Mutex as AsyncMutex, OwnedSemaphorePermit, Semaphore};
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::{timeout, Instant};
use tokio_rustls::TlsConnector;

use crate::{epoch, host_of, int_of, text_of, truthy, Error, BACKOFF};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const ACK_TIMEOUT: Duration = Duration::from_secs(10);
pub const MAX_PAYLOAD: usize = 1 << 20;
pub const MAX_PACKET: usize = 4 * MAX_PAYLOAD;

pub const CONNECT: u8 = 1;
pub const CONNACK: u8 = 2;
pub const PUBLISH: u8 = 3;
pub const PUBACK: u8 = 4;
pub const SUBSCRIBE: u8 = 8;
pub const SUBACK: u8 = 9;
pub const UNSUBSCRIBE: u8 = 10;
pub const UNSUBACK: u8 = 11;
pub const PINGREQ: u8 = 12;
pub const PINGRESP: u8 = 13;
pub const DISCONNECT: u8 = 14;

const NOT_MQTT: &str = "The broker sent something that is not MQTT.";

fn refused(code: u8) -> &'static str {
    match code {
        1 => "The broker does not accept MQTT 3.1.1.",
        2 => "The broker refused this client id.",
        3 => "The broker is not available.",
        4 => "The broker refused the user name or password.",
        5 => "The broker did not authorise this client.",
        _ => "The broker refused the connection.",
    }
}

// ------------------------------------------------------------------ settings and topics

/// A topic name to publish to: no wildcards, no NUL, 1 to 65535 bytes of UTF-8.
pub fn valid_topic(topic: &str) -> bool {
    !topic.is_empty() && topic.len() <= 65535 && !topic.contains(['+', '#', '\0'])
}

/// A topic filter to subscribe to: `+` stands for one whole level, `#` only as the last level.
pub fn valid_filter(filter: &str) -> bool {
    if filter.is_empty() || filter.len() > 65535 || filter.contains('\0') {
        return false;
    }
    let levels: Vec<&str> = filter.split('/').collect();
    levels.iter().enumerate().all(|(i, level)| {
        let hash = !level.contains('#') || (*level == "#" && i == levels.len() - 1);
        hash && (!level.contains('+') || *level == "+")
    })
}

/// Whether `topic` is covered by `filter`. A topic starting with `$` (the broker's own) is not matched by a filter that
/// starts with a wildcard.
pub fn topic_matches(filter: &str, topic: &str) -> bool {
    let f: Vec<&str> = filter.split('/').collect();
    let t: Vec<&str> = topic.split('/').collect();
    if t[0].starts_with('$') && (f[0] == "+" || f[0] == "#") {
        return false;
    }
    for (i, level) in f.iter().enumerate() {
        if *level == "#" {
            return true;
        }
        if i >= t.len() || (*level != "+" && *level != t[i]) {
            return false;
        }
    }
    f.len() == t.len()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Will {
    pub topic: String,
    pub payload: String,
    pub qos: u8,
    pub retain: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Settings {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub username: String,
    /// A secret: sealed at rest, never sent to a browser or printed.
    pub password: String,
    pub client_id: String,
    pub keepalive: u16,
    /// A certificate authority the operator pasted, for a broker with its own certificate.
    pub ca: String,
    pub will: Option<Will>,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings").field("host", &self.host).field("port", &self.port).field("tls", &self.tls).finish_non_exhaustive()
    }
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

impl Settings {
    /// MQTT settings from what an operator typed (`clean_mqtt`).
    pub fn clean(raw: &Value) -> Result<Self, Error> {
        let host = host_of(raw.get("host")).ok_or_else(|| Error::new("Enter the address of the MQTT broker."))?;
        let tls = truthy(raw.get("tls"));
        let number = |key: &str, d: i64| match raw.get(key) {
            v if !truthy(v) => Some(d),
            Some(v) => int_of(v),
            None => Some(d),
        };
        let (Some(port), Some(keepalive)) = (number("port", if tls { 8883 } else { 1883 }), number("keepalive", 60)) else {
            return Err(Error::new("Port and keep-alive must be numbers."));
        };
        if !(1..=65535).contains(&port) {
            return Err(Error::new("Port must be from 1 to 65535."));
        }
        if !(5..=3600).contains(&keepalive) {
            return Err(Error::new("Keep-alive is from 5 to 3600 seconds."));
        }
        let ca = cut(text_of(raw.get("ca")).trim(), 20000);
        if !ca.is_empty() && !ca.contains("BEGIN CERTIFICATE") {
            return Err(Error::new("The broker's certificate must be in PEM form."));
        }
        let mut out = Self {
            host,
            port: port as u16,
            tls,
            username: cut(text_of(raw.get("username")).trim(), 200),
            password: cut(&text_of(raw.get("password")), 200),
            client_id: cut(text_of(raw.get("client_id")).trim(), 100),
            keepalive: keepalive as u16,
            ca,
            will: None,
        };
        if let Some(will) = raw.get("will").filter(|w| w.is_object() && truthy(w.get("topic"))) {
            let topic = text_of(will.get("topic"));
            if !valid_topic(&topic) {
                return Err(Error::new("The last-will topic cannot hold + or #."));
            }
            let qos = if truthy(will.get("qos")) { will.get("qos").and_then(int_of) } else { Some(0) };
            let Some(qos @ (0 | 1)) = qos else { return Err(Error::new("The last-will QoS is 0 or 1.")) };
            out.will = Some(Will { topic, payload: cut(&text_of(will.get("payload")), 2000), qos: qos as u8, retain: truthy(will.get("retain")) });
        }
        Ok(out)
    }

    /// Every setting, password included: for the database (which seals it), never for a browser.
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        for (k, v) in [
            ("host", json!(self.host)),
            ("port", json!(self.port)),
            ("tls", json!(self.tls)),
            ("username", json!(self.username)),
            ("password", json!(self.password)),
            ("client_id", json!(self.client_id)),
            ("keepalive", json!(self.keepalive)),
            ("ca", json!(self.ca)),
        ] {
            m.insert(k.to_owned(), v);
        }
        if let Some(w) = &self.will {
            m.insert("will".into(), json!({"topic": w.topic, "payload": w.payload, "qos": w.qos, "retain": w.retain}));
        }
        Value::Object(m)
    }
}

// ------------------------------------------------------------------ packets

fn string(text: &[u8]) -> Vec<u8> {
    let n = text.len().min(65535);
    let mut out = (n as u16).to_be_bytes().to_vec();
    out.extend(&text[..n]);
    out
}

pub fn packet(kind: u8, flags: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind << 4 | flags];
    let mut n = body.len();
    loop {
        let digit = (n % 128) as u8;
        n /= 128;
        out.push(digit | if n > 0 { 0x80 } else { 0 });
        if n == 0 {
            break;
        }
    }
    out.extend(body);
    out
}

/// A packet as read off the wire.
#[derive(Debug, PartialEq, Eq)]
pub struct Packet {
    pub kind: u8,
    pub flags: u8,
    pub body: Vec<u8>,
}

/// The first packet in `buf` and how many bytes it took; `None` while more are needed; an error for bytes that are not MQTT.
pub fn decode(buf: &[u8]) -> Result<Option<(Packet, usize)>, Error> {
    let Some(&first) = buf.first() else { return Ok(None) };
    let mut length = 0usize;
    for i in 0..4 {
        let Some(&digit) = buf.get(1 + i) else { return Ok(None) };
        length |= usize::from(digit & 0x7F) << (7 * i);
        if digit & 0x80 == 0 {
            if length > MAX_PACKET {
                return Err(Error::new("The broker sent a message that is too large."));
            }
            let start = 2 + i;
            let Some(body) = buf.get(start..start + length) else { return Ok(None) };
            return Ok(Some((Packet { kind: first >> 4, flags: first & 0x0F, body: body.to_vec() }, start + length)));
        }
    }
    Err(Error::new(NOT_MQTT))
}

pub fn connect_packet(s: &Settings, client_id: &str) -> Vec<u8> {
    let mut flags = 0x02u8; // a clean session: the client keeps its own subscriptions
    let mut payload = string(client_id.as_bytes());
    if let Some(w) = &s.will {
        flags |= 0x04 | w.qos << 3 | if w.retain { 0x20 } else { 0 };
        payload.extend(string(w.topic.as_bytes()));
        payload.extend(string(w.payload.as_bytes()));
    }
    if !s.username.is_empty() {
        flags |= 0x80;
        payload.extend(string(s.username.as_bytes()));
        if !s.password.is_empty() {
            flags |= 0x40;
            payload.extend(string(s.password.as_bytes()));
        }
    }
    let mut body = string(b"MQTT");
    body.extend([4, flags]);
    body.extend(s.keepalive.to_be_bytes());
    body.extend(payload);
    packet(CONNECT, 0, &body)
}

pub fn publish_packet(topic: &str, payload: &[u8], qos: u8, retain: bool, id: u16) -> Vec<u8> {
    let mut body = string(topic.as_bytes());
    if qos > 0 {
        body.extend(id.to_be_bytes());
    }
    body.extend(payload);
    packet(PUBLISH, qos << 1 | u8::from(retain), &body)
}

/// A received PUBLISH: its topic, the id to acknowledge (QoS 1) and the payload.
pub fn published(flags: u8, body: &[u8]) -> Result<(String, Option<u16>, Vec<u8>), Error> {
    let bad = || Error::new(NOT_MQTT);
    let qos = (flags >> 1) & 3;
    let n = u16::from_be_bytes(body.get(..2).ok_or_else(bad)?.try_into().map_err(|_| bad())?) as usize;
    let topic = String::from_utf8_lossy(body.get(2..2 + n).ok_or_else(bad)?).into_owned();
    let mut rest = &body[2 + n..];
    let mut id = None;
    if qos > 0 {
        let word: [u8; 2] = rest.get(..2).ok_or_else(bad)?.try_into().map_err(|_| bad())?;
        id = (qos == 1).then(|| u16::from_be_bytes(word));
        rest = &rest[2..];
    }
    Ok((topic, id, rest.to_vec()))
}

// ------------------------------------------------------------------ the client

pub type Handler = Arc<dyn Fn(&str, &[u8], bool) + Send + Sync>;

#[derive(Clone, Debug, Default)]
pub struct State {
    pub connected: bool,
    pub last_error: String,
    pub last_error_at: f64,
    pub since: f64,
    pub attempts: u64,
    pub received: u64,
    pub sent: u64,
}

#[derive(Default)]
struct Shared {
    state: State,
    pending: HashMap<u16, oneshot::Sender<Vec<u8>>>,
    subs: BTreeMap<String, (u8, Handler)>,
}

type Writer = Box<dyn AsyncWrite + Send + Unpin>;
type Reader = Box<dyn AsyncRead + Send + Unpin>;

/// Messages waiting for their handlers, at most.
const QUEUE: usize = 1024;
/// And the most bytes they may hold together.
const QUEUE_BYTES: usize = 2 * MAX_PACKET;

struct Delivery {
    handlers: Vec<Handler>,
    topic: String,
    payload: Vec<u8>,
    retain: bool,
    _room: OwnedSemaphorePermit,
}

struct Inbox {
    queue: mpsc::Sender<Delivery>,
    room: Arc<Semaphore>,
}

/// The task running the handlers, stopped with whatever holds this.
struct Delivering(JoinHandle<()>);

impl Drop for Delivering {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Inbox {
    fn open() -> (Self, Delivering) {
        let (queue, mut waiting) = mpsc::channel::<Delivery>(QUEUE);
        let task = tokio::spawn(async move {
            while let Some(d) = waiting.recv().await {
                for handler in &d.handlers {
                    handler(&d.topic, &d.payload, d.retain);
                }
                tokio::task::yield_now().await; // where a close can stop it
            }
        });
        (Self { queue, room: Arc::new(Semaphore::new(QUEUE_BYTES)) }, Delivering(task))
    }

    /// Queue a message, or drop it when the handlers are too far behind.
    fn offer(&self, handlers: Vec<Handler>, topic: &str, payload: &[u8], retain: bool) {
        let size = u32::try_from(topic.len() + payload.len()).unwrap_or(u32::MAX);
        let queued = Arc::clone(&self.room).try_acquire_many_owned(size).is_ok_and(|room| {
            self.queue.try_send(Delivery { handlers, topic: topic.to_owned(), payload: payload.to_vec(), retain, _room: room }).is_ok()
        });
        if !queued {
            tracing::warn!("An MQTT message was dropped: its handlers are not keeping up.");
        }
    }
}

struct Inner {
    settings: Settings,
    traffic: String,
    net: Net,
    client_id: String,
    backoff: (Duration, Duration),
    shared: Mutex<Shared>,
    changed: watch::Sender<u64>,
    writer: AsyncMutex<Option<Writer>>,
    next_id: AtomicU16,
}

/// Reads whole packets, keeping what it has so far, so a wait that is given up on loses nothing.
struct Packets {
    from: Reader,
    buf: Vec<u8>,
}

impl Packets {
    async fn next(&mut self) -> Result<Packet, Error> {
        let closed = || Error::new("The broker closed the connection.");
        loop {
            if let Some((p, used)) = decode(&self.buf)? {
                self.buf.drain(..used);
                return Ok(p);
            }
            let mut chunk = [0u8; 8192];
            match self.from.read(&mut chunk).await {
                Ok(0) | Err(_) => return Err(closed()),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
            }
        }
    }
}

/// The public roots' settings are built once and shared; a pasted certificate is read for its broker.
fn tls_config(ca: &str) -> Result<Arc<ClientConfig>, Error> {
    if ca.is_empty() {
        return Ok(relay_core::http::public_tls_config());
    }
    let unreadable = || Error::new("The broker certificate you pasted could not be read.");
    let mut roots = RootCertStore::empty();
    for cert in CertificateDer::pem_slice_iter(ca.as_bytes()) {
        roots.add(cert.map_err(|_| unreadable())?).map_err(|_| unreadable())?;
    }
    if roots.is_empty() {
        return Err(unreadable());
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| Error::new("TLS could not be set up."))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn bump(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    async fn write(&self, data: &[u8]) -> Result<(), Error> {
        let mut writer = self.writer.lock().await;
        let w = writer.as_mut().ok_or_else(|| Error::new("Not connected."))?;
        let write = async {
            w.write_all(data).await?;
            w.flush().await
        };
        match timeout(ACK_TIMEOUT, write).await {
            Ok(Ok(())) => Ok(()),
            _ => Err(Error::new("Could not send to the broker.")),
        }
    }

    /// Send a packet that carries an id and wait for the broker's acknowledgement of it.
    async fn ask(&self, make: impl FnOnce(u16) -> Vec<u8>) -> Result<Vec<u8>, Error> {
        let (tx, rx) = oneshot::channel();
        let id = {
            let mut s = self.lock();
            if !s.state.connected {
                return Err(Error::new("Not connected."));
            }
            let id = (0..u16::MAX)
                .map(|_| self.next_id.fetch_add(1, Ordering::Relaxed) % u16::MAX + 1)
                .find(|id| !s.pending.contains_key(id))
                .ok_or_else(|| Error::new("Too many requests are waiting for the broker."))?;
            s.pending.insert(id, tx);
            id
        };
        let answered = async {
            self.write(&make(id)).await?;
            match timeout(ACK_TIMEOUT, rx).await {
                Ok(Ok(body)) => Ok(body),
                Ok(Err(_)) => Err(Error::new("The connection was lost.")),
                Err(_) => Err(Error::new("The broker did not answer in time.")),
            }
        }
        .await;
        self.lock().pending.remove(&id);
        answered
    }

    /// `Ok(false)` when the broker refused the filter; `Err` when the request could not be made or answered.
    async fn subscribe_wire(&self, filter: &str, qos: u8) -> Result<bool, Error> {
        let reply = self
            .ask(|id| {
                let mut body = id.to_be_bytes().to_vec();
                body.extend(string(filter.as_bytes()));
                body.push(qos);
                packet(SUBSCRIBE, 2, &body)
            })
            .await?;
        Ok(reply.first().is_some_and(|code| *code != 0x80))
    }

    async fn handle(&self, p: Packet, inbox: &Inbox) -> Result<(), Error> {
        match p.kind {
            PUBLISH => {
                let (topic, ack, payload) = published(p.flags, &p.body)?;
                if let Some(id) = ack {
                    self.write(&packet(PUBACK, 0, &id.to_be_bytes())).await?;
                }
                let handlers: Vec<Handler> = {
                    let mut s = self.lock();
                    s.state.received += 1;
                    s.subs.iter().filter(|(f, _)| topic_matches(f, &topic)).map(|(_, (_, h))| std::sync::Arc::clone(h)).collect()
                };
                if !handlers.is_empty() {
                    inbox.offer(handlers, &topic, &payload, p.flags & 1 == 1);
                }
                self.bump();
            }
            PUBACK | SUBACK | UNSUBACK => {
                if p.body.len() >= 2 {
                    let waiting = self.lock().pending.remove(&u16::from_be_bytes([p.body[0], p.body[1]]));
                    if let Some(tx) = waiting {
                        let _ = tx.send(p.body[2..].to_vec());
                    }
                }
            }
            PINGRESP => {}
            _ => return Err(Error::new(NOT_MQTT)),
        }
        Ok(())
    }

    async fn open(&self) -> Result<(Reader, Writer), Error> {
        let s = &self.settings;
        let tls = if s.tls { Some(tls_config(&s.ca)?) } else { None };
        let stream = self.net.connect_tcp(&self.traffic, &s.host, s.port, CONNECT_TIMEOUT).await.map_err(|e| Error::new(e.message))?;
        match tls {
            None => {
                let (r, w) = stream.into_split();
                Ok((Box::new(r), Box::new(w)))
            }
            Some(config) => {
                let failed = || Error::new("Could not connect to the broker.");
                let name = ServerName::try_from(s.host.clone()).map_err(|_| failed())?;
                let secured = timeout(CONNECT_TIMEOUT, TlsConnector::from(config).connect(name, stream))
                    .await
                    .map_err(|_| failed())?
                    .map_err(|_| failed())?;
                let (r, w) = tokio::io::split(secured);
                Ok((Box::new(r), Box::new(w)))
            }
        }
    }

    async fn session(self: &Arc<Self>, inbox: &Inbox) -> Result<(), Error> {
        let (from, to) = self.open().await?;
        *self.writer.lock().await = Some(to);
        let mut packets = Packets { from, buf: Vec::new() };
        self.write(&connect_packet(&self.settings, &self.client_id)).await?;
        let first = timeout(CONNECT_TIMEOUT, packets.next()).await.map_err(|_| Error::new("The broker did not answer in time."))??;
        if first.kind != CONNACK || first.body.len() != 2 {
            return Err(Error::new("The broker did not answer like an MQTT broker."));
        }
        if first.body[1] != 0 {
            return Err(Error::new(refused(first.body[1])));
        }
        let subs: Vec<(String, u8)> = {
            let mut s = self.lock();
            s.state.connected = true;
            s.state.since = epoch();
            s.state.attempts = 0;
            s.state.last_error.clear();
            s.subs.iter().map(|(f, (q, _))| (f.clone(), *q)).collect()
        };
        self.bump();
        let keepalive = Duration::from_secs(u64::from(self.settings.keepalive));
        let reading = async {
            loop {
                let p = timeout(keepalive * 3 / 2, packets.next()).await.map_err(|_| Error::new("The broker stopped answering."))??;
                self.handle(p, inbox).await?;
            }
        };
        let pinging = async {
            loop {
                tokio::time::sleep(keepalive / 2).await; // allow-sleep: the keep-alive interval
                self.write(&packet(PINGREQ, 0, &[])).await?;
            }
        };
        // Runs beside the reader, which delivers the acknowledgements it waits for.
        let resubscribing = async {
            for (filter, qos) in subs {
                // A request that fails ends the session, so the next one subscribes to everything again.
                if !self.subscribe_wire(&filter, qos).await? {
                    tracing::warn!(filter, "The MQTT broker refused a subscription.");
                }
            }
            std::future::pending::<Result<(), Error>>().await
        };
        tokio::select! {
            r = reading => r,
            r = pinging => r,
            r = resubscribing => r,
        }
    }

    /// True when it was connected.
    async fn drop_session(&self) -> bool {
        let was = {
            let mut s = self.lock();
            s.pending.clear();
            std::mem::replace(&mut s.state.connected, false)
        };
        self.bump();
        self.writer.lock().await.take();
        was
    }

    async fn run(self: Arc<Self>) {
        let (low, high) = self.backoff;
        let mut wait = low;
        // Handlers run on a task of their own, which lasts as long as this one, so a slow one never holds up the reader.
        let (inbox, _delivering) = Inbox::open();
        loop {
            self.lock().state.attempts += 1;
            let began = Instant::now();
            if let Err(e) = self.session(&inbox).await {
                let mut s = self.lock();
                s.state.last_error = e.0;
                s.state.last_error_at = epoch();
            }
            // Only a session that stayed up starts the waits over: a broker that accepts and hangs up does not.
            if self.drop_session().await && began.elapsed() >= HEALTHY {
                wait = low;
            }
            tokio::time::sleep(wait).await; // allow-sleep: the pause before the next try
            wait = high.min(wait * 2);
        }
    }
}

/// One connection to a broker, kept up. Dropping it closes it.
pub struct Client {
    inner: Arc<Inner>,
    task: AsyncMutex<Option<JoinHandle<()>>>,
    abort: Mutex<Option<AbortHandle>>,
}

impl Client {
    pub fn new(settings: Settings, net: Net, traffic: &str) -> Self {
        Self::with_backoff(settings, net, traffic, BACKOFF)
    }

    pub fn with_backoff(settings: Settings, net: Net, traffic: &str, backoff: (Duration, Duration)) -> Self {
        let client_id = if settings.client_id.is_empty() {
            format!("relay-{:08x}", rand::random::<u32>())
        } else {
            settings.client_id.clone()
        };
        let inner = Arc::new(Inner {
            settings,
            traffic: traffic.to_owned(),
            net,
            client_id,
            backoff,
            shared: Mutex::default(),
            changed: watch::Sender::new(0),
            writer: AsyncMutex::new(None),
            next_id: AtomicU16::new(0),
        });
        Self { inner, task: AsyncMutex::new(None), abort: Mutex::new(None) }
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
        self.inner.drop_session().await;
    }

    pub async fn close(&self) {
        let mut task = self.task.lock().await;
        let running = task.take();
        if running.is_some() && self.state().connected {
            let _ = self.inner.write(&packet(DISCONNECT, 0, &[])).await;
        }
        self.stop(running).await;
    }

    /// Drop the connection and connect again now (the network port it uses changed).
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

    pub fn state_json(&self) -> Value {
        let s = self.inner.lock();
        let st = &s.state;
        json!({"connected": st.connected, "last_error": st.last_error,
               "last_error_at": (st.last_error_at > 0.0).then_some(st.last_error_at),
               "connected_since": st.connected.then_some(st.since), "attempts": st.attempts,
               "received": st.received, "sent": st.sent, "client_id": self.inner.client_id,
               "subscriptions": s.subs.keys().collect::<Vec<_>>()})
    }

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

    /// For a Test: wait until it connects or its first try fails.
    pub async fn settle(&self, limit: Duration) -> bool {
        self.wait(limit, true).await
    }

    /// Publish a message. QoS 1 waits for the broker to acknowledge it.
    pub async fn publish(&self, topic: &str, payload: &[u8], qos: u8, retain: bool) -> Result<(), Error> {
        if !valid_topic(topic) {
            return Err(Error::new("That is not a topic Relay can publish to."));
        }
        if qos > 1 {
            return Err(Error::new("Relay publishes with QoS 0 or 1."));
        }
        if payload.len() > MAX_PAYLOAD {
            return Err(Error::new("That message is too large."));
        }
        if !self.state().connected {
            return Err(Error::new("Not connected."));
        }
        if qos > 0 {
            self.inner.ask(|id| publish_packet(topic, payload, 1, retain, id)).await?;
        } else {
            self.inner.write(&publish_packet(topic, payload, 0, retain, 0)).await?;
        }
        self.inner.lock().state.sent += 1;
        Ok(())
    }

    /// Call `handler` for every message on `filter`, now and after every reconnect. Subscribing again replaces its handler.
    pub async fn subscribe(&self, filter: &str, qos: u8, handler: Handler) -> Result<(), Error> {
        if !valid_filter(filter) {
            return Err(Error::new("That is not a topic filter."));
        }
        if qos > 1 {
            return Err(Error::new("Relay subscribes with QoS 0 or 1."));
        }
        let (before, connected) = {
            let mut s = self.inner.lock();
            (s.subs.insert(filter.to_owned(), (qos, Arc::clone(&handler))), s.state.connected)
        };
        if !connected {
            return Ok(());
        }
        let failed = match self.inner.subscribe_wire(filter, qos).await {
            Ok(true) => return Ok(()),
            Ok(false) => Error::new("The broker refused that subscription."),
            Err(e) => e,
        };
        if !self.state().connected {
            return Ok(()); // it will subscribe when the connection is back
        }
        let mut s = self.inner.lock();
        // Only undo this call's own change: a later one may have replaced it meanwhile.
        if s.subs.get(filter).is_some_and(|(_, h)| Arc::ptr_eq(h, &handler)) {
            match before {
                Some(old) => s.subs.insert(filter.to_owned(), old),
                None => s.subs.remove(filter),
            };
        }
        Err(failed)
    }

    pub async fn unsubscribe(&self, filter: &str) -> Result<(), Error> {
        let (had, connected) = {
            let mut s = self.inner.lock();
            (s.subs.remove(filter).is_some(), s.state.connected)
        };
        if had && connected {
            self.inner
                .ask(|id| {
                    let mut body = id.to_be_bytes().to_vec();
                    body.extend(string(filter.as_bytes()));
                    packet(UNSUBSCRIBE, 2, &body)
                })
                .await?;
        }
        Ok(())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(task) = self.abort.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            task.abort();
        }
    }
}

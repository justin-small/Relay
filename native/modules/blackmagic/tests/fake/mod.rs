#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Fake Blackmagic devices on 127.0.0.1 (`tests/test_blackmagic.py`'s `FakeSwitcher`, `tests/test_blackmagic_text.py`'s `FakeDeck` and `FakeHub`): a real UDP
//! socket that speaks the ATEM protocol, and two real TCP listeners that speak the HyperDeck and Videohub text protocols; and a rig that gives the module
//! recording stand-ins for what core offers it (the shared tally, the audit log, permissions). No real devices.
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
pub use relay_module_blackmagic::atem as p; // pub: relay-mock includes this file and may not name the crate itself
use relay_module_blackmagic::timing::Timing;
use relay_module_blackmagic::Blackmagic;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, UdpSocket};
use tower::ServiceExt;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ------------------------------------------------------------------------------------------------------------------------------- ATEM
pub fn name20(text: &str) -> Vec<u8> {
    let mut v = text.as_bytes().to_vec();
    v.resize(20, 0);
    v
}

pub fn input_cmd(id: u16, long: &str, short: &str) -> Vec<u8> {
    let mut d = id.to_be_bytes().to_vec();
    d.extend(name20(long));
    let mut s = short.as_bytes().to_vec();
    s.resize(4, 0);
    d.extend(s);
    d.extend([0u8; 12]);
    p::command("InPr", &d)
}

pub fn tally_cmd(items: &[(u16, u8)]) -> Vec<u8> {
    let mut d = u16::try_from(items.len()).unwrap().to_be_bytes().to_vec();
    for (s, f) in items {
        d.extend(s.to_be_bytes());
        d.push(*f);
    }
    p::command("TlSr", &d)
}

#[derive(Default)]
pub struct SwState {
    /// Commands the client sent.
    pub got: Vec<(String, Vec<u8>)>,
    /// Ids the client acknowledged.
    pub acks: Vec<u16>,
    pub client: Option<SocketAddr>,
    pub hellos: usize,
    pub deaf: bool,
    pub next_id: u16,
}

/// Enough of an ATEM: answers hello, dumps its state (the second packet first), acknowledges commands.
pub struct Switcher {
    pub port: u16,
    sock: UdpSocket,
    session: u16,
    state: Mutex<SwState>,
}

impl Switcher {
    pub async fn start() -> Arc<Self> {
        let sock = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
        let port = sock.local_addr().unwrap().port();
        let me = Arc::new(Self { port, sock, session: 0x4321, state: Mutex::new(SwState::default()) });
        let hear = Arc::clone(&me);
        tokio::spawn(async move {
            let mut buf = vec![0u8; 4096];
            while let Ok((n, from)) = hear.sock.recv_from(&mut buf).await {
                hear.datagram(&buf[..n], from);
            }
        });
        me
    }

    pub fn state(&self) -> MutexGuard<'_, SwState> {
        lock(&self.state)
    }

    fn datagram(&self, data: &[u8], from: SocketAddr) {
        let mut st = self.state();
        if st.deaf {
            return;
        }
        st.client = Some(from);
        let Ok(head) = p::parse_header(data) else { return };
        if head.flags & p::NEW_SESSION != 0 {
            st.hellos += 1;
            st.next_id = 0;
            let _ = self.sock.try_send_to(&p::packet(p::NEW_SESSION, self.session, 0, 0, 0, &[]), from);
            return;
        }
        if head.flags & p::ACK_REPLY != 0 {
            st.acks.push(head.ack);
        }
        if head.flags & p::ACK_REQUEST != 0 {
            st.got.extend(p::split_commands(&head.payload));
            let _ = self.sock.try_send_to(&p::packet(p::ACK_REPLY, self.session, head.id, 0, 0, &[]), from);
        }
    }

    pub fn push(&self, cmds: &[Vec<u8>], pid: Option<u16>) {
        let mut st = self.state();
        st.next_id = pid.unwrap_or(st.next_id + 1);
        let Some(to) = st.client else { return };
        let _ = self.sock.try_send_to(&p::packet(p::ACK_REQUEST, self.session, 0, 0, st.next_id, &cmds.concat()), to);
    }

    /// The state of an ATEM Mini Pro: three inputs and black, two keyers, one macro. The second packet goes first: the client must hold it.
    pub fn dump(&self) {
        let first = [
            p::command("_ver", &p::V8_0_1.to_be_bytes()),
            p::command("_pin", &{
                let mut v = b"ATEM Mini Pro".to_vec();
                v.resize(44, 0);
                v
            }),
            p::command("_top", &[1, 20, 2, 3]),
            input_cmd(1, "Wide", "WID"),
            input_cmd(2, "Pastor", "PAS"),
            input_cmd(3, "Choir", "CHR"),
            input_cmd(1000, "Black", "BLK"),
        ];
        let mut macro_data = vec![0, 0, 1, 0, 0, 4, 0, 0];
        macro_data.extend(b"Open");
        let second = [tally_cmd(&[(1, 1), (2, 2), (1000, 0)]), p::command("PrgI", &[0, 0, 0, 1]), p::command("PrvI", &[0, 0, 0, 2]), p::command("MPrp", &macro_data), p::command("InCm", &[0; 4])];
        self.push(&second, Some(2));
        self.push(&first, Some(1));
        self.state().next_id = 2;
    }

    pub fn got(&self, name: &str, data: &[u8]) -> bool {
        self.state().got.iter().any(|(n, d)| n == name && d == data)
    }

    pub fn last(&self) -> Option<(String, Vec<u8>)> {
        self.state().got.last().cloned()
    }
}

// ------------------------------------------------------------------------------------------------------------------------- HyperDeck
pub const CRLF: &str = "\r\n";

pub fn deck_msg(code: u32, head: &str, fields: &[(&str, &str)]) -> Vec<u8> {
    let body: String = fields.iter().map(|(k, v)| format!("{k}: {v}{CRLF}")).collect();
    format!("{code} {head}:{CRLF}{body}{CRLF}").into_bytes()
}

pub fn greeting() -> Vec<u8> {
    deck_msg(500, "connection info", &[("protocol version", "1.11"), ("model", "HyperDeck Studio Mini")])
}

pub fn transport() -> Vec<u8> {
    deck_msg(208, "transport info", &[("status", "stopped"), ("speed", "0"), ("slot id", "1"), ("display timecode", "00:00:10:00"), ("timecode", "00:00:10:00"), ("clip id", "2"), ("video format", "1080p25"), ("loop", "false")])
}

pub fn slot1() -> Vec<u8> {
    deck_msg(202, "slot info", &[("slot id", "1"), ("status", "mounted"), ("volume name", "SSD"), ("recording time", "3600"), ("video format", "1080p25")])
}

pub fn slot2() -> Vec<u8> {
    deck_msg(202, "slot info", &[("slot id", "2"), ("status", "empty"), ("volume name", ""), ("recording time", "0")])
}

pub fn clips() -> Vec<u8> {
    b"205 clips info:\r\nclip count: 2\r\n1: Take one.mov 00:00:00:00 00:00:10:00\r\n2: Take two.mov 00:00:10:00 00:00:20:00\r\n\r\n".to_vec()
}

#[derive(Default)]
pub struct DeckState {
    pub status: String,
    pub clips: Vec<(String, u32)>,
    pub refuse: u32,
    pub seen: Vec<String>,
    pub quiet: bool,
    pub drop_all: bool,
}

pub struct Deck {
    pub port: u16,
    state: Mutex<DeckState>,
    kick: tokio::sync::broadcast::Sender<()>,
}

impl Deck {
    pub async fn start() -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().unwrap().port();
        let (kick, _) = tokio::sync::broadcast::channel(4);
        let me = Arc::new(Self { port, state: Mutex::new(DeckState { status: "stopped".into(), clips: vec![("Take one.mov".into(), 10)], ..DeckState::default() }), kick });
        let accept = Arc::clone(&me);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let conn = Arc::clone(&accept);
                tokio::spawn(async move { conn.handle(stream).await });
            }
        });
        me
    }

    pub fn state(&self) -> MutexGuard<'_, DeckState> {
        lock(&self.state)
    }

    /// Close every open connection.
    pub fn kick(&self) {
        let _ = self.kick.send(());
    }

    fn transport_of(&self, code: u32) -> Vec<u8> {
        let st = self.state();
        deck_msg(code, "transport info", &[("status", &st.status), ("speed", "0"), ("slot id", "1"), ("clip id", &st.clips.len().to_string()), ("display timecode", "00:00:01:00"), ("video format", "1080p25"), ("loop", "false")])
    }

    fn answer(&self, line: &str) -> Vec<u8> {
        if line == "transport info" {
            return self.transport_of(208);
        }
        if line.starts_with("slot info") {
            return if line.rsplit(':').next().is_some_and(|s| s.trim() == "1") { slot1() } else { slot2() };
        }
        if line == "clips get" {
            let st = self.state();
            let rows: String = st.clips.iter().enumerate().map(|(i, (n, d))| format!("{}: {n} 00:00:00:00 00:00:{d:02}:00\r\n", i + 1)).collect();
            return format!("205 clips info:\r\nclip count: {}\r\n{rows}\r\n", st.clips.len()).into_bytes();
        }
        if line == "record" {
            {
                let mut st = self.state();
                if st.refuse != 0 {
                    let code = std::mem::take(&mut st.refuse);
                    return format!("{code} refused\r\n").into_bytes();
                }
                st.status = "record".into();
            }
            return [b"200 ok\r\n".to_vec(), self.transport_of(508)].concat();
        }
        if line == "stop" {
            {
                let mut st = self.state();
                let was = std::mem::replace(&mut st.status, "stopped".into());
                if was == "record" {
                    let n = st.clips.len() + 1;
                    st.clips.push((format!("Take {n}.mov"), 5));
                }
            }
            return [b"200 ok\r\n".to_vec(), self.transport_of(508)].concat();
        }
        if line.starts_with("notify") || line.starts_with("play") || line.starts_with("ping") {
            return b"200 ok\r\n".to_vec();
        }
        b"100 syntax error\r\n".to_vec()
    }

    async fn handle<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(&self, stream: S) {
        let (rd, mut wr) = tokio::io::split(stream);
        let mut rd = BufReader::new(rd);
        let mut kick = self.kick.subscribe();
        let _ = wr.write_all(&greeting()).await;
        let mut line = String::new();
        loop {
            line.clear();
            tokio::select! {
                n = rd.read_line(&mut line) => {
                    if n.unwrap_or(0) == 0 { return; }
                    let l = line.trim().to_owned();
                    if l.is_empty() { continue; }
                    let quiet = { let mut st = self.state(); st.seen.push(l.clone()); st.quiet };
                    if quiet { continue; }
                    let _ = wr.write_all(&self.answer(&l)).await;
                }
                _ = kick.recv() => return,
            }
        }
    }

    pub fn seen(&self, line: &str) -> bool {
        self.state().seen.iter().any(|l| l == line)
    }
}

// ------------------------------------------------------------------------------------------------------------------------- Videohub
pub fn hub_block(head: &str, rows: &[String]) -> Vec<u8> {
    format!("{head}\n{}\n", rows.iter().map(|r| format!("{r}\n")).collect::<String>()).into_bytes()
}

pub fn prelude(routing: &BTreeMap<i64, i64>, locks: &BTreeMap<i64, &str>) -> Vec<u8> {
    let s = |v: &[&str]| v.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
    [
        hub_block("PROTOCOL PREAMBLE:", &s(&["Version: 2.8"])),
        hub_block("VIDEOHUB DEVICE:", &s(&["Device present: true", "Model name: Blackmagic Smart Videohub 20 x 20", "Unique ID: AABB11", "Video inputs: 3", "Video processing units: 0", "Video outputs: 3", "Video monitoring outputs: 0", "Serial ports: 0"])),
        hub_block("INPUT LABELS:", &s(&["0 Camera 1", "1 Camera 2", "2 Slides"])),
        hub_block("OUTPUT LABELS:", &s(&["0 Main", "1 Overflow", "2 Stream"])),
        hub_block("VIDEO OUTPUT LOCKS:", &(0..3).map(|o| format!("{o} {}", locks.get(&o).copied().unwrap_or("U"))).collect::<Vec<_>>()),
        hub_block("VIDEO OUTPUT ROUTING:", &routing.iter().map(|(o, i)| format!("{o} {i}")).collect::<Vec<_>>()),
        hub_block("END PRELUDE:", &[]),
    ]
    .concat()
}

pub struct HubState {
    pub routing: BTreeMap<i64, i64>,
    pub locks: BTreeMap<i64, String>,
    pub input_labels: BTreeMap<i64, String>,
    pub output_labels: BTreeMap<i64, String>,
    /// The next command is answered NAK.
    pub nak: bool,
    pub seen: Vec<String>,
}

pub struct Hub {
    pub port: u16,
    state: Mutex<HubState>,
}

impl Hub {
    pub async fn start() -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().unwrap().port();
        let state = HubState {
            routing: BTreeMap::from([(0, 0), (1, 1), (2, 2)]),
            locks: BTreeMap::new(),
            input_labels: BTreeMap::from([(0, "Camera 1".into()), (1, "Camera 2".into()), (2, "Slides".into())]),
            output_labels: BTreeMap::from([(0, "Main".into()), (1, "Overflow".into()), (2, "Stream".into())]),
            nak: false,
            seen: Vec::new(),
        };
        let me = Arc::new(Self { port, state: Mutex::new(state) });
        let accept = Arc::clone(&me);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let conn = Arc::clone(&accept);
                tokio::spawn(async move { conn.handle(stream).await });
            }
        });
        me
    }

    pub fn state(&self) -> MutexGuard<'_, HubState> {
        lock(&self.state)
    }

    fn prelude(&self) -> Vec<u8> {
        let st = self.state();
        let locks: BTreeMap<i64, &str> = st.locks.iter().map(|(o, m)| (*o, m.as_str())).collect();
        prelude(&st.routing, &locks)
    }

    /// A command block (head and its rows) as the router takes it.
    fn command(&self, head: &str, rows: &[String]) -> Vec<u8> {
        let mut st = self.state();
        if std::mem::take(&mut st.nak) {
            return b"NAK\n\n".to_vec();
        }
        let pairs: Vec<(i64, String)> = rows.iter().filter_map(|r| r.split_once(' ').and_then(|(a, b)| Some((a.parse().ok()?, b.to_owned())))).collect();
        let block = match head {
            "VIDEO OUTPUT ROUTING:" => {
                for (o, i) in &pairs {
                    if let Ok(i) = i.parse() {
                        st.routing.insert(*o, i);
                    }
                }
                hub_block(head, &pairs.iter().map(|(o, i)| format!("{o} {i}")).collect::<Vec<_>>())
            }
            "INPUT LABELS:" | "OUTPUT LABELS:" => {
                for (n, t) in &pairs {
                    if head == "INPUT LABELS:" { st.input_labels.insert(*n, t.clone()) } else { st.output_labels.insert(*n, t.clone()) };
                }
                hub_block(head, &pairs.iter().map(|(n, t)| format!("{n} {t}")).collect::<Vec<_>>())
            }
            "VIDEO OUTPUT LOCKS:" => {
                for (o, m) in &pairs {
                    st.locks.insert(*o, m.clone());
                }
                hub_block(head, &pairs.iter().map(|(o, m)| format!("{o} {m}")).collect::<Vec<_>>())
            }
            _ => Vec::new(),
        };
        [b"ACK\n\n".to_vec(), block].concat()
    }

    async fn handle<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(&self, stream: S) {
        let (rd, mut wr) = tokio::io::split(stream);
        let mut rd = BufReader::new(rd);
        let _ = wr.write_all(&self.prelude()).await;
        let mut head = String::new();
        let mut rows: Vec<String> = Vec::new();
        let mut line = String::new();
        loop {
            line.clear();
            if rd.read_line(&mut line).await.unwrap_or(0) == 0 {
                return;
            }
            let l = line.trim().to_owned();
            if head.is_empty() {
                if !l.is_empty() {
                    head = l;
                }
                continue;
            }
            if !l.is_empty() {
                rows.push(l);
                continue;
            }
            let (h, r) = (std::mem::take(&mut head), std::mem::take(&mut rows));
            self.state().seen.push(format!("{h} {}", r.join("|")));
            let reply = if h == "PING:" { b"ACK\n\n".to_vec() } else { self.command(&h, &r) };
            let _ = wr.write_all(&reply).await;
        }
    }

    pub fn seen(&self) -> Vec<String> {
        self.state().seen.clone()
    }
}

// ------------------------------------------------------------------------------------------------------------------- stand-ins for core
#[derive(Default)]
pub struct Board {
    pub notes: Mutex<Vec<(String, String, String)>>,
    pub refuse: Mutex<Vec<&'static str>>,
    pub tally: Mutex<BTreeMap<String, Vec<Value>>>,
    pub off: AtomicBool,
}

pub struct Tally(pub Arc<Board>);
impl TallyBoard for Tally {
    fn publish(&self, source: &str, cameras: Vec<Value>) {
        lock(&self.0.tally).insert(source.to_owned(), cameras);
    }
    fn clear(&self, source: &str) {
        lock(&self.0.tally).remove(source);
    }
    fn cameras(&self) -> Vec<Value> {
        let mut all: Vec<Value> = lock(&self.0.tally).values().flatten().cloned().collect();
        all.sort_by_key(|c| c["n"].as_i64().unwrap_or(0));
        all
    }
}

impl Authorizer for Board {
    fn require<'a>(&'a self, _r: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            if lock(&self.refuse).contains(&permission) {
                let mut r = Response::new(Body::empty());
                *r.status_mut() = StatusCode::FORBIDDEN;
                return Err(r);
            }
            Ok(())
        })
    }
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, summary: &'a str, target: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { lock(&self.notes).push((action.to_owned(), summary.to_owned(), target.to_owned())) })
    }
    fn record<'a>(&'a self, _action: &'a str, _summary: &'a str, _target: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

pub struct Store(pub Mutex<HashMap<String, Value>>);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        lock(&self.0).get(key).cloned()
    }
    fn save(&self, key: &str, changes: &Value) -> Result<(), relay_core::AppError> {
        let mut m = lock(&self.0);
        let mut cur = m.get(key).cloned().unwrap_or_else(|| json!({}));
        for (k, v) in changes.as_object().into_iter().flatten() {
            cur[k] = v.clone();
        }
        m.insert(key.to_owned(), cur);
        Ok(())
    }
    fn replace(&self, key: &str, value: &Value) -> Result<(), relay_core::AppError> {
        lock(&self.0).insert(key.to_owned(), value.clone());
        Ok(())
    }
    fn add_secret(&self, _key: &str, _field: &str) {}
}

pub struct Rig {
    pub module: Arc<Blackmagic>,
    pub host: Host,
    pub store: Arc<Store>,
    pub board: Arc<Board>,
}

/// Short waits.
pub fn quick() -> Timing {
    Timing {
        atem_quiet: Duration::from_secs(5),
        atem_resend: Duration::from_millis(60),
        text_quiet: Duration::from_secs(30),
        connect: Duration::from_secs(2),
        text_tick: Duration::from_millis(20),
        backoff: [Duration::from_millis(30); 5],
        refind_poll: Duration::from_secs(3600),
        channel_poll: Duration::from_millis(20),
        refind_after: 0.0,
        refind_every: 0.0,
        scale: 0.001,
    }
}

pub fn rig() -> Rig {
    rig_with(quick(), None)
}

pub fn rig_with(timing: Timing, finder: Option<relay_module_blackmagic::service::Finder>) -> Rig {
    let store = Arc::new(Store(Mutex::new(HashMap::new())));
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    host.provide("core", TALLY, Arc::new(TallyCap(Arc::new(Tally(std::sync::Arc::clone(&board))))));
    let mut m = Blackmagic::new().with_timing(timing);
    if let Some(f) = finder {
        m = m.with_finder(f);
    }
    let module = Arc::new(m);
    relay_core::Module::attach(&*module, &host);
    Rig { module, host, store, board }
}

impl Rig {
    /// Save the devices (each a JSON object).
    pub fn configure(&self, devices: Vec<Value>) {
        self.store.replace("blackmagic", &json!({"devices": devices})).unwrap();
    }

    pub async fn start(&self) {
        relay_core::Module::start(&*self.module, self.host.clone(), json!({})).await.expect("start");
    }

    pub async fn stop(&self) {
        relay_core::Module::stop(&*self.module).await;
    }

    pub fn service(&self) -> Arc<relay_module_blackmagic::service::Service> {
        Arc::clone(&self.module.ctx().unwrap().service)
    }

    pub fn notes(&self) -> Vec<String> {
        lock(&self.board.notes).iter().map(|n| n.0.clone()).collect()
    }

    pub fn tally(&self) -> Vec<Value> {
        Tally(std::sync::Arc::clone(&self.board)).cameras()
    }

    pub async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let req = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("host", "relay.local:8443").body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        let res = relay_core::Module::routes(&*self.module).oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
}

/// A device's settings, pointing at a fake on loopback.
pub fn dev(id: &str, kind: &str, port: u16, extra: Value) -> Value {
    let mut d = json!({"id": id, "kind": kind, "name": id, "host": "127.0.0.1", "port": port});
    for (k, v) in extra.as_object().into_iter().flatten() {
        d[k] = v.clone();
    }
    d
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

pub fn flag(b: &AtomicBool) -> bool {
    b.load(Ordering::SeqCst)
}

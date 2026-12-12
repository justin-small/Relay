//! The ATEM network protocol (#243) and a client that follows a switcher and sends it commands: UDP packets on port 9910.
//!
//! Written from the protocol's open description (the one atem-connection, the library the Bitfocus Companion ATEM module uses, documents), not copied from
//! any code. Only what Relay uses is here: tally, input names, the program and preview of each mix effect, macros, and the commands that cut, take and fade.
//!
//! A packet is a 12-byte header then commands. Bytes 0-1: the flags (top 5 bits) and the packet length (low 11 bits). 2-3 the session id the switcher
//! chose, 4-5 the id being acknowledged, 6-7 the id to resend from, 10-11 this packet's id. A command is: length (2 bytes, with its 8-byte header), 2
//! unused, a 4-letter name, the data.
//!
//! The client opens a session, acknowledges what the switcher sends (in order, holding back anything that arrives early), sends commands reliably (resent
//! until acknowledged), and starts again with a growing wait when the switcher goes quiet or a packet is lost for good.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use relay_core::backoff::Backoff;
use relay_core::net::{resolve_v4, Net, UdpOptions};
use tokio::task::JoinHandle;

use crate::timing::{mono, Timing};
use crate::TRAFFIC;

pub const PORT: u16 = 9910;
pub const HEADER: usize = 12;
pub const MAX_ID: u32 = 1 << 15;

pub const ACK_REQUEST: u16 = 0x01;
pub const NEW_SESSION: u16 = 0x02;
pub const IS_RETRANSMIT: u16 = 0x04;
pub const RETRANSMIT_REQUEST: u16 = 0x08;
pub const ACK_REPLY: u16 = 0x10;

/// The first packet a client sends: "new session".
pub const HELLO: [u8; 20] = [0x10, 0x14, 0x53, 0xAB, 0, 0, 0, 0, 0, 0x3A, 0, 0, 0x01, 0, 0, 0, 0, 0, 0, 0];

/// The first protocol version that sends a keyer index and direction with an auto downstream key (2.29).
pub const V8_0_1: u32 = 0x0002_001D;

/// Input ids 1..40 are the switcher's physical inputs; larger ids are black, colour bars, media, a mix's own output.
pub const MAX_CAMERA_INPUT: u16 = 40;

const MAX_AHEAD: u32 = 256;
const MAX_RESENDS: u32 = 10;
const MAX_QUEUE: usize = 64;
const MAX_INPUTS: usize = 200;
const MAX_MACROS: u16 = 100;

/// A packet or command that does not parse. The caller drops it.
#[derive(Debug, PartialEq, Eq)]
pub struct Malformed;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub flags: u16,
    pub length: usize,
    pub session: u16,
    pub ack: u16,
    pub resend_from: u16,
    pub id: u16,
    pub payload: Vec<u8>,
}

pub fn packet(flags: u16, session: u16, ack: u16, resend_from: u16, packet_id: u16, payload: &[u8]) -> Vec<u8> {
    let length = HEADER + payload.len();
    assert!(length <= 0x07FF, "packet too long");
    let mut out = Vec::with_capacity(length);
    for v in [(flags << 11) | u16::try_from(length).unwrap_or(0), session, ack, resend_from, 0, packet_id] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    out.extend_from_slice(payload);
    out
}

fn be16(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}

pub fn parse_header(data: &[u8]) -> Result<Header, Malformed> {
    if data.len() < HEADER {
        return Err(Malformed);
    }
    let first = be16(data, 0);
    let length = usize::from(first & 0x07FF);
    if length != data.len() {
        return Err(Malformed);
    }
    Ok(Header { flags: first >> 11, length, session: be16(data, 2), ack: be16(data, 4), resend_from: be16(data, 6), id: be16(data, 10), payload: data[HEADER..].to_vec() })
}

/// One command: its length, two unused bytes, the four-letter name, the data.
pub fn command(name: &str, data: &[u8]) -> Vec<u8> {
    assert_eq!(name.len(), 4, "a command name is four letters");
    let mut out = Vec::with_capacity(8 + data.len());
    out.extend_from_slice(&u16::try_from(8 + data.len()).unwrap_or(u16::MAX).to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(data);
    out
}

/// The commands in a packet's payload, in order. A bad length ends the list instead of failing.
pub fn split_commands(payload: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 8 <= payload.len() {
        let length = usize::from(be16(payload, at));
        if length < 8 || at + length > payload.len() {
            break;
        }
        out.push((String::from_utf8_lossy(&payload[at + 4..at + 8]).into_owned(), payload[at + 8..at + length].to_vec()));
        at += length;
    }
    out
}

fn text(data: &[u8], start: usize, length: usize) -> String {
    let end = (start + length).min(data.len());
    let raw = if start < end { &data[start..end] } else { &[][..] };
    let raw = raw.split(|b| *b == 0).next().unwrap_or(&[]);
    String::from_utf8_lossy(raw).trim().to_owned()
}

// ------------------------------------------------------------------------------------------------------------------------- incoming
pub fn parse_version(data: &[u8]) -> Result<u32, Malformed> {
    let b: [u8; 4] = data.get(..4).and_then(|s| s.try_into().ok()).ok_or(Malformed)?;
    Ok(u32::from_be_bytes(b))
}

pub fn parse_product(data: &[u8]) -> String {
    text(data, 0, 44)
}

/// How many mix effects and downstream keyers the switcher has.
pub fn parse_topology(data: &[u8]) -> Result<(u8, u8), Malformed> {
    if data.len() < 3 {
        return Err(Malformed);
    }
    Ok((data[0], data[2]))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub id: u16,
    pub long: String,
    pub short: String,
}

/// InPr: an input's id and its long and short names.
pub fn parse_input(data: &[u8]) -> Result<Input, Malformed> {
    if data.len() < 26 {
        return Err(Malformed);
    }
    Ok(Input { id: be16(data, 0), long: text(data, 2, 20), short: text(data, 22, 4) })
}

/// TlSr: for each source id, (on program, on preview), across every mix effect and key.
pub fn parse_tally(data: &[u8]) -> Result<BTreeMap<u16, (bool, bool)>, Malformed> {
    if data.len() < 2 {
        return Err(Malformed);
    }
    let count = usize::from(be16(data, 0));
    if data.len() < 2 + 3 * count {
        return Err(Malformed);
    }
    Ok((0..count).map(|i| (be16(data, 2 + 3 * i), (data[4 + 3 * i] & 1 != 0, data[4 + 3 * i] & 2 != 0))).collect())
}

/// PrgI or PrvI: (mix effect, source id).
pub fn parse_me_source(data: &[u8]) -> Result<(u8, u16), Malformed> {
    if data.len() < 4 {
        return Err(Malformed);
    }
    Ok((data[0], be16(data, 2)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroProps {
    pub slot: u16,
    pub used: bool,
    pub name: String,
}

/// MPrp: a macro's slot, whether it holds one, and its name.
pub fn parse_macro(data: &[u8]) -> Result<MacroProps, Malformed> {
    if data.len() < 8 {
        return Err(Malformed);
    }
    let used = data[2] != 0;
    let name_len = usize::from(be16(data, 4));
    Ok(MacroProps { slot: be16(data, 0), used, name: if used { text(data, 8, name_len) } else { String::new() } })
}

// ------------------------------------------------------------------------------------------------------------------------- outgoing
pub fn cut(me: u8) -> Vec<u8> {
    command("DCut", &[me, 0, 0, 0])
}

pub fn auto(me: u8) -> Vec<u8> {
    command("DAut", &[me, 0, 0, 0])
}

pub fn set_program(me: u8, source: u16) -> Vec<u8> {
    let s = source.to_be_bytes();
    command("CPgI", &[me, 0, s[0], s[1]])
}

pub fn set_preview(me: u8, source: u16) -> Vec<u8> {
    let s = source.to_be_bytes();
    command("CPvI", &[me, 0, s[0], s[1]])
}

pub fn fade_to_black(me: u8) -> Vec<u8> {
    command("FtbA", &[me, 0, 0, 0])
}

/// Auto-mix a downstream key. A newer switcher also wants the direction left to it (a toggle).
pub fn downstream_auto(keyer: u8, version: u32) -> Vec<u8> {
    if version >= V8_0_1 {
        command("DDsA", &[0, keyer, 0, 0])
    } else {
        command("DDsA", &[keyer, 0, 0, 0])
    }
}

pub fn downstream_on_air(keyer: u8, on_air: bool) -> Vec<u8> {
    command("CDsL", &[keyer, u8::from(on_air), 0, 0])
}

pub fn macro_run(slot: u16) -> Vec<u8> {
    let s = slot.to_be_bytes();
    command("MAct", &[s[0], s[1], 0, 0])
}

pub fn macro_stop() -> Vec<u8> {
    command("MAct", &[0xFF, 0xFF, 1, 0])
}

// ------------------------------------------------------------------------------------------------------------------------- the client
/// What the switcher has told us.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    pub product: String,
    pub version: u32,
    pub mix_effects: u8,
    pub downstream_keyers: u8,
    pub inputs: BTreeMap<u16, Input>,
    pub tally: BTreeMap<u16, (bool, bool)>,
    pub program: BTreeMap<u8, u16>,
    pub preview: BTreeMap<u8, u16>,
    pub macros: BTreeMap<u16, String>,
    pub ready: bool,
}

impl State {
    fn fresh() -> Self {
        Self { mix_effects: 1, ..Self::default() }
    }
}

/// A physical input with its name and whether it is on program or preview anywhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Camera {
    pub n: u16,
    pub name: String,
    pub program: bool,
    pub preview: bool,
}

struct InFlight {
    id: u16,
    raw: Vec<u8>,
    sent: f64,
    tries: u32,
}

struct Core {
    state: State,
    connected: bool,
    error: String,
    socket: Option<Arc<tokio::net::UdpSocket>>, // allow-socket: the type of a socket Host::net() opened
    session: u16,
    next_id: u32,
    /// The id of the last packet taken in order.
    expected: u32,
    held: BTreeMap<u16, Vec<u8>>,
    inflight: Vec<InFlight>,
    heard: f64,
}

pub type OnChange = Arc<dyn Fn() + Send + Sync>;

/// One switcher's connection.
pub struct AtemClient {
    net: Net,
    host: String,
    port: u16,
    timing: Timing,
    on_change: OnChange,
    core: Mutex<Core>,
    closed: AtomicBool,
    task: Mutex<Option<JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl AtemClient {
    pub fn new(net: Net, host: &str, port: u16, timing: Timing, on_change: OnChange) -> Arc<Self> {
        Arc::new(Self {
            net,
            host: host.to_owned(),
            port,
            timing,
            on_change,
            core: Mutex::new(Core { state: State::fresh(), connected: false, error: String::new(), socket: None, session: 0, next_id: 1, expected: 0, held: BTreeMap::new(), inflight: Vec::new(), heard: mono() }),
            closed: AtomicBool::new(false),
            task: Mutex::new(None),
        })
    }

    pub fn start(self: &Arc<Self>) {
        let mut task = lock(&self.task);
        if task.is_none() {
            let me = Arc::clone(self);
            *task = Some(tokio::spawn(async move { me.run().await }));
        }
    }

    pub async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let task = lock(&self.task).take();
        if let Some(t) = task {
            t.abort();
            let _ = t.await;
        }
        self.drop_connection();
    }

    pub fn connected(&self) -> bool {
        lock(&self.core).connected
    }

    pub fn error(&self) -> String {
        lock(&self.core).error.clone()
    }

    pub fn state(&self) -> State {
        lock(&self.core).state.clone()
    }

    /// How many commands wait to be acknowledged.
    pub fn in_flight(&self) -> usize {
        lock(&self.core).inflight.len()
    }

    /// How many times the oldest waiting command has been sent again.
    pub fn oldest_tries(&self) -> Option<u32> {
        lock(&self.core).inflight.first().map(|f| f.tries)
    }

    async fn run(self: Arc<Self>) {
        let mut backoff = Backoff::default();
        while !self.closed.load(Ordering::SeqCst) {
            let began = std::time::Instant::now();
            if let Err(sentence) = self.session_once().await {
                lock(&self.core).error = sentence;
            }
            self.drop_connection();
            tokio::time::sleep(backoff.pause(&self.timing.backoff, began.elapsed())).await;
        }
    }

    async fn session_once(&self) -> Result<(), String> {
        self.reset();
        let peer = resolve_v4(&self.host, self.port).await.map_err(|_| "Could not reach the switcher".to_owned())?;
        // Through the port the operator chose for the switcher; the system default when there is none.
        let sock = self.net.udp(TRAFFIC, &UdpOptions::default()).map_err(|e| e.message)?;
        sock.connect(peer).await.map_err(|_| "Could not reach the switcher".to_owned())?;
        let _ = sock.writable().await;
        let sock = Arc::new(sock);
        {
            let mut c = lock(&self.core);
            c.socket = Some(Arc::clone(&sock));
            c.heard = mono();
        }
        let mut buf = vec![0u8; 4096];
        let mut hello_at = f64::NEG_INFINITY;
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        loop {
            tokio::select! {
                got = sock.recv(&mut buf) => if let Ok(n) = got {
                    self.datagram(&buf[..n]);
                } else {
                    "Could not reach the switcher".clone_into(&mut lock(&self.core).error);
                    // An error that comes back at once every time must not spin.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                },
                _ = tick.tick() => {
                    let now = mono();
                    let (heard, connected) = { let c = lock(&self.core); (c.heard, c.connected) };
                    if now - heard > self.timing.atem_quiet.as_secs_f64() {
                        return Err(if connected { "The switcher stopped answering" } else { "No answer from the switcher" }.to_owned());
                    }
                    if !connected && now - hello_at >= 1.0 {
                        let _ = sock.try_send(&HELLO);
                        hello_at = now;
                    }
                    if !self.resend() {
                        return Err("Lost the connection".to_owned());
                    }
                }
            }
        }
    }

    fn reset(&self) {
        let mut c = lock(&self.core);
        c.session = 0;
        c.next_id = 1;
        c.expected = 0;
        c.held.clear();
        c.inflight.clear();
        c.state = State::fresh();
        c.connected = false;
    }

    fn drop_connection(&self) {
        let was = {
            let mut c = lock(&self.core);
            c.socket = None;
            let was = c.connected;
            c.connected = false;
            c.state = State::fresh();
            was
        };
        if was {
            (self.on_change)();
        }
    }

    // -- receive ---------------------------------------------------------------------------------------------------------------------
    /// What arrived on the socket. Public so a test can feed it a packet.
    pub fn datagram(&self, data: &[u8]) {
        let Ok(head) = parse_header(data) else { return };
        let mut changed = false;
        {
            let mut c = lock(&self.core);
            c.heard = mono();
            c.session = head.session;
            if head.flags & NEW_SESSION != 0 {
                c.connected = true;
                c.error.clear();
                c.expected = u32::from(head.id);
                c.held.clear();
                send_raw(&c, &packet(ACK_REPLY, c.session, head.id, 0, 0, &[]));
                return;
            }
            if !c.connected {
                return;
            }
            if head.flags & RETRANSMIT_REQUEST != 0 {
                resend_from(&mut c, u32::from(head.resend_from) % MAX_ID);
            }
            if head.flags & ACK_REQUEST != 0 && u32::from(head.id) < MAX_ID {
                changed |= take(&mut c, u32::from(head.id), head.payload);
            }
            if head.flags & ACK_REPLY != 0 {
                let ack = u32::from(head.ack);
                c.inflight.retain(|f| (ack + MAX_ID - u32::from(f.id)) % MAX_ID >= MAX_ID / 2);
            }
        }
        if changed {
            (self.on_change)();
        }
    }

    // -- send ------------------------------------------------------------------------------------------------------------------------
    /// Send commands (built with [`cut`] and the like) reliably. `false` when not connected or backed up.
    pub fn send(&self, commands: &[Vec<u8>]) -> bool {
        let mut c = lock(&self.core);
        if !c.connected || c.inflight.len() + commands.len() > MAX_QUEUE {
            return false;
        }
        for cmd in commands {
            let id = u16::try_from(c.next_id).unwrap_or(1);
            c.next_id = (c.next_id + 1) % MAX_ID;
            if c.next_id == 0 {
                c.next_id = 1;
            }
            let raw = packet(ACK_REQUEST, c.session, 0, 0, id, cmd);
            send_raw(&c, &raw);
            c.inflight.push(InFlight { id, raw, sent: mono(), tries: 0 });
        }
        true
    }

    /// Resend what has waited too long. `false` when a packet has been resent for good measure and never answered.
    fn resend(&self) -> bool {
        let mut c = lock(&self.core);
        let now = mono();
        let due = c.inflight.iter().find(|f| now - f.sent >= self.timing.atem_resend.as_secs_f64()).map(|f| (f.id, f.tries));
        if let Some((id, tries)) = due {
            if tries >= MAX_RESENDS {
                return false;
            }
            resend_from(&mut c, u32::from(id));
        }
        true
    }

    // -- what it knows ---------------------------------------------------------------------------------------------------------------
    /// Every physical input with its name and whether it is on program or preview anywhere.
    pub fn cameras(&self) -> Vec<Camera> {
        let c = lock(&self.core);
        c.state
            .inputs
            .iter()
            .filter(|(id, _)| (1..=MAX_CAMERA_INPUT).contains(id))
            .map(|(id, inp)| {
                let (program, preview) = c.state.tally.get(id).copied().unwrap_or((false, false));
                Camera { n: *id, name: if inp.long.is_empty() { inp.short.clone() } else { inp.long.clone() }, program, preview }
            })
            .collect()
    }
}

fn send_raw(c: &Core, data: &[u8]) {
    if let Some(s) = &c.socket {
        let _ = s.try_send(data);
    }
}

fn resend_from(c: &mut Core, id: u32) {
    let Some(index) = c.inflight.iter().position(|f| u32::from(f.id) == id) else { return };
    let now = mono();
    let raws: Vec<Vec<u8>> = c.inflight[index..].iter_mut().map(|f| {
        f.sent = now;
        f.tries += 1;
        f.raw.clone()
    }).collect();
    for r in raws {
        send_raw(c, &r);
    }
}

/// Take in a packet's commands in order, holding one that arrives early. `true` when something Relay shows changed.
fn take(c: &mut Core, id: u32, payload: Vec<u8>) -> bool {
    let distance = (id + MAX_ID - c.expected) % MAX_ID;
    if distance == 1 {
        c.expected = id;
        let mut changed = apply(&mut c.state, &payload);
        let mut next = (c.expected + 1) % MAX_ID;
        while let Some(p) = c.held.remove(&u16::try_from(next).unwrap_or(0)) {
            c.expected = next;
            changed |= apply(&mut c.state, &p);
            next = (next + 1) % MAX_ID;
        }
        send_raw(c, &packet(ACK_REPLY, c.session, u16::try_from(c.expected).unwrap_or(0), 0, 0, &[]));
        changed
    } else {
        if distance > 1 && distance <= MAX_AHEAD {
            c.held.entry(u16::try_from(id).unwrap_or(0)).or_insert(payload);
        } else {
            // Something already taken, sent again.
            send_raw(c, &packet(ACK_REPLY, c.session, u16::try_from(c.expected).unwrap_or(0), 0, 0, &[]));
        }
        false
    }
}

fn apply(s: &mut State, payload: &[u8]) -> bool {
    let mut changed = false;
    for (name, data) in split_commands(payload) {
        changed |= command_in(s, &name, &data).unwrap_or(false);
    }
    changed
}

fn command_in(s: &mut State, name: &str, data: &[u8]) -> Result<bool, Malformed> {
    match name {
        "_ver" => s.version = parse_version(data)?,
        "_pin" => s.product = parse_product(data),
        "_top" => {
            let (me, keyers) = parse_topology(data)?;
            s.mix_effects = me.max(1);
            s.downstream_keyers = keyers;
        }
        "InPr" => {
            let inp = parse_input(data)?;
            if s.inputs.contains_key(&inp.id) || s.inputs.len() < MAX_INPUTS {
                s.inputs.insert(inp.id, inp);
            }
            return Ok(true);
        }
        "TlSr" => {
            s.tally = parse_tally(data)?;
            return Ok(true);
        }
        "PrgI" => {
            let (me, src) = parse_me_source(data)?;
            s.program.insert(me, src);
            return Ok(true);
        }
        "PrvI" => {
            let (me, src) = parse_me_source(data)?;
            s.preview.insert(me, src);
            return Ok(true);
        }
        "MPrp" => {
            let m = parse_macro(data)?;
            if m.used && m.slot < MAX_MACROS {
                s.macros.insert(m.slot, m.name);
            } else {
                s.macros.remove(&m.slot);
            }
            return Ok(true);
        }
        "InCm" => {
            s.ready = true;
            return Ok(true);
        }
        _ => {}
    }
    Ok(false)
}

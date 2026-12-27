//! Fake desks on localhost: each speaks what the published protocols say, over a real socket, and records what Relay sent.
#![allow(dead_code, clippy::type_complexity, reason = "a helper that not every test uses; the types are spelled out where they are used")]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub use relay_module_audio_mixers::ah; // pub: relay-mock reads levels with it
use relay_module_audio_mixers::ah::{Midi, MidiParser, NrpnState};
pub use relay_module_audio_mixers::osc::{self, Arg}; // pub: relay-mock includes this file and may not name the crate itself
use relay_module_audio_mixers::yamaha;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Wait for `f` to hold, up to the harness's five seconds.
pub async fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..500 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

pub type Handler = Box<dyn FnMut(&[u8]) -> Vec<u8> + Send>;

struct Count(Arc<AtomicUsize>);

impl Drop for Count {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A desk that speaks over TCP: a handler per connection turns what it reads into what it writes.
pub struct Wire {
    pub port: u16,
    pub got: Arc<Mutex<Vec<u8>>>,
    pub open: Arc<AtomicUsize>,
    silent: Arc<AtomicBool>,
    pushes: Arc<Mutex<Vec<mpsc::UnboundedSender<Vec<u8>>>>>,
    tasks: Arc<Mutex<Vec<JoinHandle<()>>>>,
    make: Arc<dyn Fn() -> Handler + Send + Sync>,
}

impl Wire {
    pub async fn start(make: impl Fn() -> Handler + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let wire = Self { port, got: Arc::default(), open: Arc::default(), silent: Arc::default(), pushes: Arc::default(), tasks: Arc::default(), make: Arc::new(make) };
        wire.serve(listener);
        wire
    }

    fn serve(&self, listener: TcpListener) {
        let (got, open, pushes, tasks) = (Arc::clone(&self.got), Arc::clone(&self.open), Arc::clone(&self.pushes), Arc::clone(&self.tasks));
        let (silent, make) = (Arc::clone(&self.silent), Arc::clone(&self.make));
        let accept = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                open.fetch_add(1, Ordering::SeqCst);
                let (count, got, mut handler) = (Count(Arc::clone(&open)), Arc::clone(&got), make());
                let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
                lock(&pushes).push(tx);
                let silent = Arc::clone(&silent);
                let conn = tokio::spawn(async move {
                    let _count = count;
                    let (mut rd, mut wr) = tokio::io::split(stream);
                    let mut buf = vec![0u8; 4096];
                    loop {
                        tokio::select! {
                            n = rd.read(&mut buf) => {
                                let Ok(n) = n else { return };
                                if n == 0 {
                                    return;
                                }
                                lock(&got).extend_from_slice(&buf[..n]);
                                let out = handler(&buf[..n]);
                                if !silent.load(Ordering::SeqCst) && !out.is_empty() && wr.write_all(&out).await.is_err() {
                                    return;
                                }
                            }
                            Some(d) = rx.recv() => {
                                if wr.write_all(&d).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                });
                lock(&tasks).push(conn);
            }
        });
        lock(&self.tasks).push(accept);
    }

    /// The desk is switched off, and its port is free again when this returns.
    pub async fn switch_off(&self) {
        let tasks: Vec<_> = lock(&self.tasks).drain(..).collect();
        for t in tasks {
            t.abort();
            // An aborted task answers with an error: all that matters is that it has ended.
            let _ = t.await;
        }
        lock(&self.pushes).clear();
    }

    /// Switched on again on the same port, holding what it held.
    pub async fn switch_on(&self) {
        let listener = TcpListener::bind(("127.0.0.1", self.port)).await.expect("the desk's port");
        self.silent.store(false, Ordering::SeqCst);
        self.serve(listener);
    }

    /// Say something to every connected client, as the desk does when someone moves a fader.
    pub fn push(&self, data: &[u8]) {
        for tx in lock(&self.pushes).iter() {
            let _ = tx.send(data.to_vec());
        }
    }

    pub fn heard(&self) -> Vec<u8> {
        lock(&self.got).clone()
    }

    pub fn has(&self, needle: &[u8]) -> bool {
        !needle.is_empty() && self.heard().windows(needle.len()).any(|w| w == needle)
    }

    pub fn connections(&self) -> usize {
        self.open.load(Ordering::SeqCst)
    }

    /// The desk loses its cable: nothing closes, and nothing comes back.
    pub fn go_silent(&self) {
        self.silent.store(true, Ordering::SeqCst);
    }

    /// The desk goes away: nothing listens and every connection drops.
    pub fn close(&self) {
        for t in lock(&self.tasks).drain(..) {
            t.abort();
        }
    }
}

// -- Allen & Heath over MIDI ------------------------------------------------------------------------------------------------------
/// An Avantis: answers name requests, records what Relay sends and takes names. Its two named inputs answer on base channel 1 (the tests' desks) and on
/// the factory's 12 (a desk added by hand against the mock server).
pub async fn avantis() -> Wire {
    avantis_with(Arc::default()).await
}

/// What an Avantis was told about a strip, by (MIDI channel, strip number): muted, and the fader's 7-bit value. The desk cannot be asked for either.
pub type Strips = Arc<Mutex<HashMap<(u8, u8), (bool, Option<u8>)>>>;

pub async fn avantis_with(strips: Strips) -> Wire {
    avantis_desk(strips, avantis_names()).await
}

/// The names an Avantis holds, by (MIDI channel, strip number).
pub type Names = Arc<Mutex<HashMap<(u8, u8), Vec<u8>>>>;

pub fn avantis_names() -> Names {
    let both = [0, 11].into_iter().flat_map(|ch| [((ch, 0), b"Pastor".to_vec()), ((ch, 1), b"Keys".to_vec())]);
    Arc::new(Mutex::new(both.collect()))
}

pub async fn avantis_desk(strips: Strips, names: Names) -> Wire {
    Wire::start(move || {
        let (names, mut buf) = (Arc::clone(&names), Vec::<u8>::new());
        let (strips, mut parser, mut nrpn) = (Arc::clone(&strips), MidiParser::new(), NrpnState::new());
        Box::new(move |data: &[u8]| {
            for ev in parser.feed(data) {
                match ev {
                    // A mute is a note on: 0x7F mutes, 0x3F unmutes, and the 0 after it is the note off.
                    Midi::Note { ch, note, vel } if vel > 0 => lock(&strips).entry((ch, note)).or_default().0 = vel >= 0x40,
                    Midi::Cc { ch, ctl, val } => {
                        if let Some((strip, 0x17, level, _)) = nrpn.cc(ch, ctl, val, false) {
                            lock(&strips).entry((ch, strip)).or_default().1 = Some(level);
                        }
                    }
                    // The show in scene 7 calls its first input something else.
                    Midi::Pc { ch, program: 6 } => {
                        lock(&names).insert((ch, 0), b"Speaker".to_vec());
                    }
                    _ => {}
                }
            }
            buf.extend_from_slice(data);
            let mut out = Vec::new();
            while let (Some(s), Some(e)) = (buf.iter().position(|b| *b == 0xF0), buf.iter().position(|b| *b == 0xF7)) {
                if e < s {
                    break;
                }
                let frame: Vec<u8> = buf.drain(..=e).skip(s).collect();
                let h = ah::SYSEX.len();
                if frame.len() < h + 3 || frame[..h] != ah::SYSEX {
                    continue;
                }
                let (ch, n) = (frame[h], frame[h + 2]);
                match frame[h + 1] {
                    0x01 => {
                        if let Some(name) = lock(&names).get(&(ch, n)) {
                            out.extend_from_slice(&ah::SYSEX);
                            out.extend([ch, 0x02, n]);
                            out.extend(name);
                            out.push(0xF7);
                        }
                    }
                    0x03 => {
                        lock(&names).insert((ch, n), frame[h + 3..frame.len() - 1].to_vec());
                    }
                    _ => {}
                }
            }
            out
        })
    })
    .await
}

/// An SQ-5: answers NRPN get requests with what it holds.
pub struct Sq {
    pub wire: Wire,
    pub values: Arc<Mutex<HashMap<(u8, u8), (u8, u8)>>>,
}

pub async fn sq() -> Sq {
    let values = Arc::new(Mutex::new(HashMap::from([((0, 0), (0, 1)), (ah::param(ah::sq_level_base("in"), 0), ah::sq_level(-5.0))])));
    let v = Arc::clone(&values);
    let wire = Wire::start(move || {
        let (values, mut parser, mut nrpn, mut msb, mut lsb) = (Arc::clone(&v), MidiParser::new(), NrpnState::new(), None::<u8>, None::<u8>);
        Box::new(move |data: &[u8]| {
            let mut out = Vec::new();
            for ev in parser.feed(data) {
                let Midi::Cc { ch, ctl, val } = ev else { continue };
                match ctl {
                    0x63 => msb = Some(val),
                    0x62 => lsb = Some(val),
                    0x60 if val == 0x7F => {
                        if let (Some(m), Some(l)) = (msb, lsb) {
                            let (vc, vf) = lock(&values).get(&(m, l)).copied().unwrap_or((0, 0));
                            out.extend([0xB0, 0x63, m, 0xB0, 0x62, l, 0xB0, 0x06, vc, 0xB0, 0x26, vf]);
                        }
                    }
                    _ => {}
                }
                if let Some((a, b, c, d)) = nrpn.cc(ch, ctl, val, true) {
                    lock(&values).insert((a, b), (c, d));
                }
            }
            out
        })
    })
    .await;
    Sq { wire, values }
}

// -- Yamaha over RCP ---------------------------------------------------------------------------------------------------------------
pub struct YamahaState {
    pub params: HashMap<(String, i64, i64), String>,
    pub lines: Vec<String>,
    pub scene: i64,
}

/// A CL5: keeps parameters, answers get, answers and notifies set, recalls scenes.
pub struct Cl {
    pub wire: Wire,
    pub state: Arc<Mutex<YamahaState>>,
}

impl Cl {
    pub fn param(&self, what: &str, a: i64, b: i64) -> Option<String> {
        lock(&self.state).params.get(&(what.to_owned(), a, b)).cloned()
    }

    pub fn notify(&self, line: &str) {
        self.wire.push(format!("{line}\n").as_bytes());
    }
}

pub async fn yamaha_cl() -> Cl {
    let p = |w: &str, v: &str| ((w.to_owned(), 0, 0), v.to_owned());
    let state = Arc::new(Mutex::new(YamahaState {
        params: HashMap::from([p("MIXER:Current/InCh/Label/Name", "\"Pastor\""), p("MIXER:Current/InCh/Fader/On", "1"), p("MIXER:Current/InCh/Fader/Level", "-1000")]),
        lines: Vec::new(),
        scene: 3,
    }));
    let s = Arc::clone(&state);
    let wire = Wire::start(move || {
        let (state, mut buf) = (Arc::clone(&s), Vec::<u8>::new());
        Box::new(move |data: &[u8]| {
            buf.extend_from_slice(data);
            let mut out = String::new();
            while let Some(end) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=end).collect();
                let text = String::from_utf8_lossy(&line).trim().to_owned();
                let t = yamaha::tokens(&text);
                let mut st = lock(&state);
                st.lines.push(text.clone());
                let num = |i: usize| t.get(i).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
                match t.first().map(String::as_str) {
                    Some("get") if t.len() >= 4 => {
                        let default = if t[1].ends_with("Name") { "\"\"" } else { "0" };
                        let v = st.params.get(&(t[1].clone(), num(2), num(3))).cloned().unwrap_or_else(|| default.to_owned());
                        out.push_str(&format!("OK get {} {} {} {v}\n", t[1], t[2], t[3]));
                    }
                    Some("set") if t.len() >= 5 => {
                        let v = text.splitn(5, ' ').nth(4).unwrap_or("").to_owned();
                        st.params.insert((t[1].clone(), num(2), num(3)), v.clone());
                        out.push_str(&format!("OK set {} {} {} {v}\n", t[1], t[2], t[3]));
                    }
                    Some("sscurrent_ex") if t.len() >= 2 => out.push_str(&format!("OK sscurrent_ex {} {}\n", t[1], st.scene)),
                    Some("ssrecall_ex") if t.len() >= 3 => {
                        st.scene = num(2);
                        out.push_str(&format!("OK ssrecall_ex {} {}\nNOTIFY sscurrent_ex {} {}\n", t[1], t[2], t[1], t[2]));
                    }
                    // What Relay asks a quiet desk. Unanswered, it calls the desk lost and connects again, over and over (#1211).
                    Some("devstatus") if t.len() >= 2 => out.push_str(&format!("OK devstatus {} \"normal\"\n", t[1])),
                    Some("ssinfo_ex") if t.len() >= 3 => out.push_str(&format!("OK ssinfo_ex {} {} \"Scene {}\" \"\" 0\n", t[1], t[2], t[2])),
                    _ => {}
                }
            }
            out.into_bytes()
        })
    })
    .await;
    Cl { wire, state }
}

// -- The meters of a WING -------------------------------------------------------------------------------------------------------------
/// What one connection has asked for so far.
#[derive(Default)]
struct MeterAsk {
    escaped: bool,
    channel: u8,
    /// The message being read on the meter channel.
    said: Vec<u8>,
    port: u16,
    id: [u8; 4],
    /// The strips of the report, by (type, index), and when it was last named.
    wanted: Vec<(u8, u8)>,
    named: Option<std::time::Instant>,
}

impl MeterAsk {
    /// Bytes off the wire: `DF Dn` picks channel n, `DF DE` is a `DF` that is data. How often the report was named in them.
    fn feed(&mut self, data: &[u8]) -> usize {
        let mut named = 0;
        for &b in data {
            let mut byte = b;
            if std::mem::take(&mut self.escaped) {
                match b {
                    0xDE => byte = 0xDF,
                    0xD0..=0xDD => {
                        self.channel = b - 0xD0;
                        continue;
                    }
                    _ => {}
                }
            } else if b == 0xDF {
                self.escaped = true;
                continue;
            }
            if self.channel != 3 {
                continue;
            }
            self.said.push(byte);
            match self.said[..] {
                [0xD3, a, b] => self.port = u16::from_be_bytes([a, b]),
                [0xD4, a, b, c, d] => {
                    self.id = [a, b, c, d];
                    // Naming a report that has ended does not bring it back: the strips are asked for again.
                    self.named = Some(std::time::Instant::now());
                    named += 1;
                }
                [0xDC, .., 0xDE] => self.wanted = self.said[1..self.said.len() - 1].as_chunks::<2>().0.iter().map(|&[kind, index]| (kind, index)).collect(),
                [0xD3 | 0xD4 | 0xDC, ..] => continue,
                _ => {}
            }
            self.said.clear();
        }
        named
    }
}

/// A WING's native port: takes a request for meters over TCP and sends them over UDP, twenty times a second, until they are no longer asked for.
pub struct WingMeters {
    pub port: u16,
    /// Input left and right, output left and right in dB, by (type, index): `A0` a channel, `A2` a bus, counted from 0. The rest are silent.
    pub levels: Arc<Mutex<HashMap<(u8, u8), [f32; 4]>>>,
    /// How often a report was asked for or kept alive, and how many connections were made.
    pub named: Arc<AtomicUsize>,
    pub connections: Arc<AtomicUsize>,
    pub open: Arc<AtomicUsize>,
    /// How long a report lasts: five seconds on a desk.
    lasts: Arc<Mutex<Duration>>,
    /// Takes requests and sends nothing.
    pub mute: Arc<AtomicBool>,
    tasks: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl Drop for WingMeters {
    fn drop(&mut self) {
        lock(&self.tasks).drain(..).for_each(|t| t.abort());
    }
}

impl WingMeters {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let me = Self {
            port: listener.local_addr().expect("addr").port(),
            levels: Arc::default(),
            named: Arc::default(),
            connections: Arc::default(),
            open: Arc::default(),
            lasts: Arc::new(Mutex::new(Duration::from_secs(5))),
            mute: Arc::default(),
            tasks: Arc::default(),
        };
        let (levels, named, connections, open) = (Arc::clone(&me.levels), Arc::clone(&me.named), Arc::clone(&me.connections), Arc::clone(&me.open));
        let (lasts, mute, tasks) = (Arc::clone(&me.lasts), Arc::clone(&me.mute), Arc::clone(&me.tasks));
        let accept = tokio::spawn(async move {
            while let Ok((mut stream, peer)) = listener.accept().await {
                connections.fetch_add(1, Ordering::SeqCst);
                open.fetch_add(1, Ordering::SeqCst);
                let (count, levels, named) = (Count(Arc::clone(&open)), Arc::clone(&levels), Arc::clone(&named));
                let (lasts, mute) = (Arc::clone(&lasts), Arc::clone(&mute));
                let conn = tokio::spawn(async move {
                    let _count = count;
                    let udp = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
                    let (mut ask, mut buf, mut tick) = (MeterAsk::default(), vec![0u8; 4096], tokio::time::interval(Duration::from_millis(50)));
                    loop {
                        tokio::select! {
                            n = stream.read(&mut buf) => {
                                let Ok(n @ 1..) = n else { return };
                                named.fetch_add(ask.feed(&buf[..n]), Ordering::SeqCst);
                            }
                            _ = tick.tick() => {
                                if ask.named.is_some_and(|at| at.elapsed() >= *lock(&lasts)) {
                                    ask.wanted.clear();
                                }
                                if ask.wanted.is_empty() || mute.load(Ordering::SeqCst) {
                                    continue;
                                }
                                let packet = meter_packet(ask.id, &ask.wanted, &lock(&levels));
                                let _ = udp.send_to(&packet, (peer.ip(), ask.port)).await;
                            }
                        }
                    }
                });
                lock(&tasks).push(conn);
            }
        });
        lock(&me.tasks).push(accept);
        me
    }

    /// End a report sooner than a real desk, so a test need not wait five seconds.
    pub fn lasts(&self, time: Duration) {
        *lock(&self.lasts) = time;
    }

    pub fn set(&self, strip: (u8, u8), db: [f32; 4]) {
        lock(&self.levels).insert(strip, db);
    }
}

/// The report's id, then eight words a strip in 1/256 dB: the four levels, gate key and gain, dynamics key and gain.
pub fn meter_packet(id: [u8; 4], strips: &[(u8, u8)], levels: &HashMap<(u8, u8), [f32; 4]>) -> Vec<u8> {
    let mut packet = id.to_vec();
    for strip in strips {
        let level = levels.get(strip).copied().unwrap_or([-128.0; 4]);
        // A gate and a compressor that are wide open: 0 dB, which must not be shown as a level.
        for db in level.into_iter().chain([0.0; 4]) {
            packet.extend(((db * 256.0) as i16).to_be_bytes());
        }
    }
    packet
}

// -- Behringer over OSC -------------------------------------------------------------------------------------------------------------
/// An X32 or a WING: answers a query (an address with no arguments) with what it holds and stores a set.
pub struct Osc {
    pub port: u16,
    pub got: Arc<Mutex<Vec<(String, Vec<Arg>)>>>,
    pub values: Arc<Mutex<HashMap<String, Arg>>>,
    sock: Arc<UdpSocket>,
    /// Who asked to be told of changes, and when they last asked: a desk forgets after a while.
    subscriber: Arc<Mutex<Option<(SocketAddr, std::time::Instant)>>>,
    /// How long it remembers: about ten seconds on an X32 (`/xremote`) and a WING (`/*S`).
    remembers: Mutex<Duration>,
    task: JoinHandle<()>,
    silent: Arc<AtomicBool>,
    /// Asks about an address still to be lost on the way.
    pub loses: Arc<Mutex<HashMap<String, u32>>>,
    /// A WING's meters are not on OSC.
    pub meters: Option<WingMeters>,
}

impl Drop for Osc {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Osc {
    pub async fn start(wing: bool) -> Self {
        Self::start_on(0, wing).await
    }

    /// A desk switched on at a port Relay is already asking.
    pub async fn start_on(port: u16, wing: bool) -> Self {
        let sock = Arc::new(UdpSocket::bind(("127.0.0.1", port)).await.expect("bind"));
        let port = sock.local_addr().expect("addr").port();
        let (got, values): (Arc<Mutex<Vec<(String, Vec<Arg>)>>>, Arc<Mutex<HashMap<String, Arg>>>) = Default::default();
        let subscriber: Arc<Mutex<Option<(SocketAddr, std::time::Instant)>>> = Arc::default();
        let (s, g, v, p) = (Arc::clone(&sock), Arc::clone(&got), Arc::clone(&values), Arc::clone(&subscriber));
        let subscribe = if wing { "/*S" } else { "/xremote" };
        let silent = Arc::new(AtomicBool::new(false));
        let quiet = Arc::clone(&silent);
        let loses: Arc<Mutex<HashMap<String, u32>>> = Arc::default();
        let lost = Arc::clone(&loses);
        let task = tokio::spawn(async move {
            let mut buf = vec![0u8; 65536];
            while let Ok((n, addr)) = s.recv_from(&mut buf).await {
                for (address, args) in osc::parse(&buf[..n]) {
                    lock(&g).push((address.clone(), args.clone()));
                    if quiet.load(Ordering::SeqCst) {
                        continue;
                    }
                    if let Some(left) = lock(&lost).get_mut(&address).filter(|left| **left > 0) {
                        *left -= 1;
                        continue;
                    }
                    if address == subscribe {
                        *lock(&p) = Some((addr, std::time::Instant::now()));
                    }
                    let send = |a: &str, args: &[Arg]| {
                        let (s, bytes) = (Arc::clone(&s), osc::message(a, args));
                        tokio::spawn(async move {
                            let _ = s.send_to(&bytes, addr).await;
                        });
                    };
                    match address.as_str() {
                        "/xremote" | "/*S" => continue,
                        "/xinfo" => {
                            send("/xinfo", &[Arg::from("10.0.0.5"), Arg::from("FOH"), Arg::from("X32"), Arg::from("4.06")]);
                            continue;
                        }
                        "/meters" => {
                            let mut blob = 70i32.to_le_bytes().to_vec();
                            blob.extend(0.5f32.to_le_bytes());
                            blob.extend(vec![0u8; 69 * 4]);
                            send("/meters/0", &[Arg::Blob(blob)]);
                            continue;
                        }
                        _ => {}
                    }
                    if let Some(first) = args.first() {
                        lock(&v).insert(address.clone(), first.clone());
                        if address == "/-action/goscene" {
                            lock(&v).insert("/-show/prepos/current".to_owned(), first.clone());
                        }
                        continue;
                    }
                    let held = lock(&v).get(&address).cloned();
                    match held {
                        Some(Arg::Float(f)) if wing => send(&address, &[Arg::from(format!("{f:.1}").as_str()), Arg::Float(0.5), Arg::Float(f)]),
                        Some(held) => send(&address, &[held]),
                        None => {}
                    }
                }
            }
        });
        let meters = if wing { Some(WingMeters::start().await) } else { None };
        Self { port, got, values, sock, subscriber, remembers: Mutex::new(Duration::from_secs(10)), task, silent, loses, meters }
    }

    /// Switched off (`false`), a UDP desk hears and answers nothing, and forgets who had asked; its socket stays, so it comes
    /// back on the same port.
    pub fn power(&self, on: bool) {
        self.silent.store(!on, Ordering::SeqCst);
        if !on {
            *lock(&self.subscriber) = None;
        }
    }

    /// Forget a subscription sooner than a real desk, so a test need not wait ten seconds.
    pub fn forgets_after(&self, after: Duration) {
        *lock(&self.remembers) = after;
    }

    /// Who is still to be told of changes.
    pub fn subscribed(&self) -> Option<SocketAddr> {
        let remembers = *lock(&self.remembers);
        lock(&self.subscriber).filter(|(_, asked)| asked.elapsed() < remembers).map(|(peer, _)| peer)
    }

    /// How often Relay has sent to `address`.
    pub fn times_heard(&self, address: &str) -> usize {
        lock(&self.got).iter().filter(|(a, _)| a == address).count()
    }

    pub fn set(&self, address: &str, v: Arg) {
        lock(&self.values).insert(address.to_owned(), v);
    }

    pub fn value(&self, address: &str) -> Option<Arg> {
        lock(&self.values).get(address).cloned()
    }

    /// Whether Relay sent `address` with exactly `args`.
    pub fn heard(&self, address: &str, args: &[Arg]) -> bool {
        lock(&self.got).iter().any(|(a, x)| a == address && x == args)
    }

    /// The desk says something on its own, as when someone moves a fader: only to a subscription that has not lapsed.
    pub async fn say(&self, address: &str, args: &[Arg]) {
        if let Some(peer) = self.subscribed() {
            let _ = self.sock.send_to(&osc::message(address, args), peer).await;
        }
    }
}

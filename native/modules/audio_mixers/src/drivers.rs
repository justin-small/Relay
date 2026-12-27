//! One connection per desk (`drivers.py`): each driver keeps its desk's mirror current and sends what an operator asks for.
//!
//! A driver reconnects by itself, with a growing pause, and reports a fixed sentence when it cannot reach the desk. Every command returns `""` when it was
//! sent, or a sentence saying why not. Nothing here moves a desk on its own: commands only come from an operator's action, a confirmed name push or a route
//! an operator made.
//!
//! * Allen & Heath Avantis, dLive, GLD and Qu do not echo what Relay sends, so a mute or fader Relay sends shows in the mirror at once; names are asked for
//!   again every `name_poll`, which is how a name changed on the desk is noticed.
//! * The SQ, the Yamaha desks, the X32 and the WING answer every change, so the mirror always shows the desk's own word.
//!
//! Every socket is the `audio_mixers` traffic class's (`Host::net()`), so it leaves by the network port the operator assigned.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use relay_core::backoff::Backoff;
use relay_core::bench::{Dir, Tap};
use relay_core::net::{keep_alive, resolve_v4, Net, UdpOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, Notify};
use tokio::task::JoinHandle;

use crate::ah::{self, Ah, Midi, MidiParser, NrpnState, Sq, SqValue, Sysex};
use crate::behringer as bh;
use crate::mirror::{Heard, Mirror};
use crate::models::{clean_name, parse_strip, Model, OFF_DB};
use crate::osc::{self, Arg};
use crate::wing_meters::{self, Meters};
use crate::yamaha::{self, Line, Val};

pub const TRAFFIC: &str = "audio_mixers";
/// Requests sent before a short pause, so a desk is not flooded on connect.
pub const PACE: usize = 40;
/// The same for a UDP desk, where nothing slows the sender: a real M32 left some of 40 asks every 20 ms unanswered, and none of 10.
const UDP_PACE: usize = 10;
/// How many times what a UDP desk left unanswered is asked for again. A desk may lack some of what its model has, so this ends.
const ASK_AGAIN: u32 = 5;

pub const NOT_CONNECTED: &str = "The desk is not connected.";
pub const NO_SUCH_STRIP: &str = "The desk has no such channel.";
pub const NO_NAMES: &str = "This desk does not take names over its control protocol.";
pub const NO_SENDS: &str = "Relay cannot set this desk's sends yet.";
pub const NO_ASSIGN: &str = "Relay cannot assign strips on this desk yet.";
pub const NO_PREAMPS: &str = "Relay cannot set this desk's preamps yet.";
pub const REFUSED: &str = "The desk refused the last change.";

/// The waits the drivers use; a test makes them short. The defaults are what the Python module used.
#[derive(Clone, Debug)]
pub struct Tuning {
    pub connect_timeout: Duration,
    pub backoff: [Duration; 4],
    /// Allen & Heath: ask every name again (the desk does not send renames).
    pub name_poll: Duration,
    /// X32 /xremote and WING /*S last about ten seconds.
    pub keepalive: Duration,
    /// A desk that said nothing for this long, and left [`UNANSWERED`] asks unanswered, is not reached.
    pub lost: Duration,
    pub pace: Duration,
    /// Changes come in bursts (a scene recall): wait this long before the watchdog compares.
    pub watch_settle: Duration,
    /// After Relay recalls a scene, its changes are expected for this long.
    pub relay_grace: Duration,
    /// The AH-Net session is renewed this often, and a lost one tried again after `ahnet_retry`.
    pub ahnet_renew: Duration,
    pub ahnet_retry: Duration,
    /// Where an Avantis answers AH-Net.
    pub ahnet_port: u16,
    /// Where a WING is asked for its meters.
    pub wing_meters_port: u16,
    /// A WING ends its meters five seconds after they were last asked for, so they are asked for this often. A connection that brought none in that
    /// time is opened again after `wing_meters_retry`.
    pub wing_meters_renew: Duration,
    pub wing_meters_retry: Duration,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            backoff: [Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(10), Duration::from_secs(30)],
            name_poll: Duration::from_secs(30),
            keepalive: Duration::from_secs(8),
            lost: Duration::from_secs(25),
            pace: Duration::from_millis(20),
            watch_settle: Duration::from_secs(8),
            relay_grace: Duration::from_secs(15),
            ahnet_renew: Duration::from_secs_f64(ah::AHNET_RENEW_S),
            ahnet_retry: Duration::from_secs(10),
            ahnet_port: ah::AHNET_PORT,
            wing_meters_port: wing_meters::PORT,
            wing_meters_renew: Duration::from_secs(2),
            wing_meters_retry: Duration::from_secs(10),
        }
    }
}

/// What one desk is set to (a cleaned entry of the settings).
#[derive(Clone, Debug, PartialEq)]
pub struct Cfg {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub midi_channel: i64,
    pub ahnet: bool,
    pub scene_names: u32,
}

impl Cfg {
    pub fn from_value(v: &serde_json::Value, model: &Model) -> Self {
        let text = |k: &str| v[k].as_str().unwrap_or("").to_owned();
        let port = v["port"].as_u64().filter(|p| *p != 0).and_then(|p| u16::try_from(p).ok()).unwrap_or(model.port);
        Self {
            id: text("id"),
            name: text("name"),
            host: text("host"),
            port,
            midi_channel: v["midi_channel"].as_i64().unwrap_or(1),
            ahnet: v["ahnet"] == serde_json::json!(true),
            scene_names: v["scene_names"].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Asks a desk leaves unanswered before its silence counts. When Relay itself was held up (a computer too busy to run it, or asleep), time passed
/// but the desk was not asked anything, so time alone would call a working desk lost.
const UNANSWERED: u32 = 3;

/// How long a desk has been quiet, and how often it was asked something meanwhile.
struct Silence {
    since: Instant,
    asked: u32,
}

impl Silence {
    fn new() -> Self {
        Self { since: Instant::now(), asked: 0 }
    }

    fn asked(&mut self) {
        self.asked = self.asked.saturating_add(1);
    }

    /// The silence that counts against the desk: none until it had its chances to answer.
    fn counted(&self) -> Duration {
        if self.asked >= UNANSWERED { self.since.elapsed() } else { Duration::ZERO }
    }
}

enum SessErr {
    Route(String),
    Io,
}

/// What a family of desks adds to the one connection loop.
trait Family: Send + Sync {
    fn can_name(&self, d: &Driver) -> bool {
        d.mirror.model.name_len > 0
    }
    fn can_send(&self) -> bool {
        false
    }
    fn reads_sends(&self) -> bool {
        false
    }
    fn udp(&self) -> bool {
        false
    }
    // -- TCP desks
    /// A new connection: what to ask for, paced.
    fn tcp_start(&self, _d: &Arc<Driver>) -> Vec<Vec<u8>> {
        Vec::new()
    }
    /// Bytes from the desk: apply them, and say what to send back.
    /// `Err` drops the connection: the desk sent something that cannot be its protocol.
    fn tcp_feed(&self, _d: &Driver, _data: &[u8]) -> Result<Vec<Vec<u8>>, ()> {
        Ok(Vec::new())
    }
    /// `(period, restarts after any data)`.
    fn tick_mode(&self, _d: &Driver) -> Option<(Duration, bool)> {
        None
    }
    fn tick(&self, _d: &Driver, _quiet: Duration) -> Result<Vec<Vec<u8>>, ()> {
        Ok(Vec::new())
    }
    // -- UDP desks
    fn osc_apply(&self, _d: &Driver, _address: &str, _args: &[Arg]) {}
    fn osc_queries(&self, _d: &Driver) -> Vec<String> {
        Vec::new()
    }
    fn osc_keepalive(&self, _d: &Driver) {}
    /// The desk answered, for the first time or after a silence.
    fn osc_up(&self, _d: &Arc<Driver>) {}
    // -- commands
    fn mute(&self, _d: &Driver, _key: &str, _on: bool) -> String {
        NOT_CONNECTED.to_owned()
    }
    fn level(&self, _d: &Driver, _key: &str, _db: f64) -> String {
        NOT_CONNECTED.to_owned()
    }
    fn name(&self, _d: &Driver, _key: &str, _text: &str) -> String {
        NO_NAMES.to_owned()
    }
    fn colour(&self, _d: &Driver, _key: &str, _colour: &str) -> String {
        NOT_CONNECTED.to_owned()
    }
    fn recall(&self, _d: &Driver, _scene: i64) -> String {
        NOT_CONNECTED.to_owned()
    }
    fn send(&self, _d: &Driver, _inp: u32, _mix: u32, _db: Option<f64>) -> String {
        NO_SENDS.to_owned()
    }
    /// Whether strips can be assigned, and sent to mixes by their keys.
    fn can_assign(&self) -> bool {
        false
    }
    fn assign(&self, _d: &Driver, _key: &str, _to: (&'static str, u32), _on: bool) -> String {
        NO_ASSIGN.to_owned()
    }
    fn send_to(&self, _d: &Driver, _key: &str, _dest: &str, _db: Option<f64>) -> String {
        NO_SENDS.to_owned()
    }
    fn preamp(&self, _d: &Driver, _socket: u8, _set: Preamp) -> String {
        NO_PREAMPS.to_owned()
    }
}

/// One thing to change on a preamp.
#[derive(Clone, Copy, Debug)]
pub enum Preamp {
    Gain(f64),
    Pad(bool),
    Phantom(bool),
}

/// One desk's connection: the loop that keeps it, the mirror it writes and the commands it takes.
pub struct Driver {
    pub cfg: Cfg,
    pub mirror: Arc<Mirror>,
    pub(crate) net: Net,
    pub tuning: Tuning,
    family: Box<dyn Family>,
    error: Mutex<String>,
    tx: Mutex<Option<mpsc::UnboundedSender<Vec<u8>>>>,
    udp: Mutex<Option<(Arc<tokio::net::UdpSocket>, SocketAddr)>>, // allow-socket: the type of a socket Host::net() opened
    task: Mutex<Option<JoinHandle<()>>>,
    aux: Mutex<Option<JoinHandle<()>>>,
    stopping: AtomicBool,
    /// A UDP desk came up, or answered again after a silence: everything is to be asked for.
    reread: Notify,
    /// Since a UDP desk last said something.
    silence: Mutex<Silence>,
    /// A UDP desk has said a name since the last time everything was asked for.
    named: AtomicBool,
    /// The addresses a UDP desk was asked for and has not answered yet.
    unanswered: Mutex<HashSet<String>>,
    loading: AtomicBool,
    ahnet_state: Mutex<String>,
    /// The desk's last refusal, until the next thing is asked of it.
    notice: Mutex<String>,
    /// Set only on a bench check's own connection (#936); a live desk's driver never records.
    tap: OnceLock<Arc<Tap>>,
}

pub fn make(cfg: Cfg, mirror: Arc<Mirror>, net: Net, tuning: Tuning) -> Arc<Driver> {
    let model = mirror.model;
    let family: Box<dyn Family> = match model.family {
        "ah" => Box::new(AllenHeath::new(model, &cfg)),
        "sq" => Box::new(SqDesk::new(model, &cfg)),
        "yamaha" => Box::new(Yamaha::new(model)),
        "x32" => Box::new(X32),
        _ => Box::new(Wing),
    };
    let ahnet = if cfg.ahnet && model.id == "avantis" { "connecting" } else { "off" };
    Arc::new(Driver {
        cfg,
        mirror,
        net,
        tuning,
        family,
        error: Mutex::new(String::new()),
        tx: Mutex::new(None),
        udp: Mutex::new(None),
        task: Mutex::new(None),
        aux: Mutex::new(None),
        stopping: AtomicBool::new(false),
        reread: Notify::new(),
        silence: Mutex::new(Silence::new()),
        named: AtomicBool::new(false),
        unanswered: Mutex::new(HashSet::new()),
        loading: AtomicBool::new(false),
        ahnet_state: Mutex::new(ahnet.to_owned()),
        notice: Mutex::new(String::new()),
        tap: OnceLock::new(),
    })
}

impl Driver {
    /// Record everything this connection sends and hears. Before [`Driver::start`].
    pub fn record(&self, tap: Arc<Tap>) {
        let _ = self.tap.set(tap);
    }

    fn tapped(&self, dir: Dir, bytes: &[u8]) {
        if let Some(tap) = self.tap.get() {
            tap.record(dir, bytes);
        }
    }

    // -- life --------------------------------------------------------------------------------------------------------------------
    pub fn start(self: &Arc<Self>) {
        self.stopping.store(false, Ordering::SeqCst);
        let mut task = lock(&self.task);
        if task.as_ref().is_none_or(JoinHandle::is_finished) {
            let me = Arc::clone(self);
            *task = Some(tokio::spawn(async move { me.run().await }));
        }
    }

    pub async fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        let t = lock(&self.task).take();
        if let Some(t) = t {
            t.abort();
            let _ = t.await;
        }
        self.close();
        self.mirror.link(false);
    }

    async fn run(self: Arc<Self>) {
        let mut backoff = Backoff::default();
        while !self.stopping.load(Ordering::SeqCst) {
            let began = Instant::now();
            let said = match self.session().await {
                Err(SessErr::Route(m)) => m,
                Ok(()) | Err(SessErr::Io) => format!("Could not reach the desk at {}:{}.", self.cfg.host, self.cfg.port),
            };
            *lock(&self.error) = said;
            self.close();
            self.mirror.link(false);
            if self.stopping.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(backoff.pause(&self.tuning.backoff, began.elapsed())).await;
        }
    }

    fn close(&self) {
        *lock(&self.tx) = None;
        *lock(&self.udp) = None;
        if let Some(t) = lock(&self.aux).take() {
            t.abort();
        }
        self.clear_notice();
        let mut ahnet = lock(&self.ahnet_state);
        if *ahnet != "off" {
            "connecting".clone_into(&mut ahnet);
        }
    }

    pub fn notice(&self) -> String {
        lock(&self.notice).clone()
    }

    pub fn clear_notice(&self) {
        lock(&self.notice).clear();
    }

    pub fn error(&self) -> String {
        lock(&self.error).clone()
    }

    fn set_error(&self, text: &str) {
        text.clone_into(&mut lock(&self.error));
    }

    pub fn connected(&self) -> bool {
        self.mirror.connected()
    }

    pub fn can_name(&self) -> bool {
        self.family.can_name(self)
    }

    pub fn can_send(&self) -> bool {
        self.family.can_send()
    }

    pub fn reads_sends(&self) -> bool {
        self.family.reads_sends()
    }

    pub fn ahnet_state(&self) -> String {
        lock(&self.ahnet_state).clone()
    }

    // -- commands (each returns "" or a sentence) -----------------------------------------------------------------------------------
    pub fn mute(&self, key: &str, on: bool) -> String {
        self.family.mute(self, key, on)
    }

    pub fn level(&self, key: &str, db: f64) -> String {
        self.family.level(self, key, db)
    }

    pub fn name(&self, key: &str, text: &str) -> String {
        self.family.name(self, key, text)
    }

    pub fn colour(&self, key: &str, colour: &str) -> String {
        self.family.colour(self, key, colour)
    }

    pub fn recall(&self, scene: i64) -> String {
        self.family.recall(self, scene)
    }

    pub fn send(&self, inp: u32, mix: u32, db: Option<f64>) -> String {
        self.family.send(self, inp, mix, db)
    }

    pub fn can_assign(&self) -> bool {
        self.family.can_assign()
    }

    /// `to` is `("main", 1)`, `("dca", n)` or `("mgrp", n)`.
    pub fn assign(&self, key: &str, to: (&'static str, u32), on: bool) -> String {
        self.family.assign(self, key, to, on)
    }

    pub fn send_to(&self, key: &str, dest: &str, db: Option<f64>) -> String {
        self.family.send_to(self, key, dest, db)
    }

    pub fn preamp(&self, socket: u8, set: Preamp) -> String {
        self.family.preamp(self, socket, set)
    }

    // -- the wire ----------------------------------------------------------------------------------------------------------------
    /// Queue bytes for a TCP desk.
    pub fn write(&self, data: Vec<u8>) -> String {
        let tx = lock(&self.tx);
        match tx.as_ref() {
            Some(tx) if !data.is_empty() && tx.send(data).is_ok() => String::new(),
            _ => NOT_CONNECTED.to_owned(),
        }
    }

    /// Send one OSC message to a UDP desk. A socket whose queue is full (a burst of asks) sends it a moment later rather than losing it.
    pub fn osc(&self, address: &str, args: &[Arg]) -> String {
        let udp = lock(&self.udp);
        let Some((sock, peer)) = udp.as_ref() else { return NOT_CONNECTED.to_owned() };
        let bytes = osc::message(address, args);
        self.tapped(Dir::Sent, &bytes);
        match sock.try_send_to(&bytes, *peer) {
            Ok(_) => String::new(),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                let (sock, peer) = (Arc::clone(sock), *peer);
                tokio::spawn(async move {
                    let _ = sock.send_to(&bytes, peer).await;
                });
                String::new()
            }
            Err(_) => NOT_CONNECTED.to_owned(),
        }
    }

    /// Ask for a value (an address with no arguments), so the desk's answer updates the mirror.
    fn ask(&self, address: &str) -> String {
        self.osc(address, &[])
    }

    fn session(self: &Arc<Self>) -> impl std::future::Future<Output = Result<(), SessErr>> + Send {
        let me = Arc::clone(self);
        async move { if me.family.udp() { me.udp_session().await } else { me.tcp_session().await } }
    }

    // -- a TCP desk --------------------------------------------------------------------------------------------------------------
    async fn tcp_session(self: &Arc<Self>) -> Result<(), SessErr> {
        let stream = self.net.connect_tcp(TRAFFIC, &self.cfg.host, self.cfg.port, self.tuning.connect_timeout).await.map_err(|e| SessErr::Route(e.message))?;
        keep_alive(&stream);
        let (mut rd, mut wr) = tokio::io::split(stream);
        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        *lock(&self.tx) = Some(tx);
        self.set_error("");
        self.mirror.link(true);
        let mut pending: VecDeque<Vec<u8>> = self.family.tcp_start(self).into();
        let mode = self.family.tick_mode(self);
        let now = Instant::now();
        let (mut next_pace, mut next_tick, mut silence) = (now, mode.map(|(d, _)| now + d), Silence::new());
        let mut buf = vec![0u8; 4096];
        loop {
            let pace_at = if pending.is_empty() { None } else { Some(next_pace) };
            tokio::select! {
                n = rd.read(&mut buf) => {
                    let n = n.map_err(|_| SessErr::Io)?;
                    if n == 0 {
                        return Err(SessErr::Io);
                    }
                    silence = Silence::new();
                    self.tapped(Dir::Heard, &buf[..n]);
                    for reply in self.family.tcp_feed(self, &buf[..n]).map_err(|()| SessErr::Io)? {
                        self.tapped(Dir::Sent, &reply);
                        wr.write_all(&reply).await.map_err(|_| SessErr::Io)?;
                    }
                    if let (Some((d, true)), Some(_)) = (mode, next_tick) {
                        next_tick = Some(Instant::now() + d);
                    }
                }
                Some(data) = rx.recv() => {
                    self.tapped(Dir::Sent, &data);
                    wr.write_all(&data).await.map_err(|_| SessErr::Io)?;
                }
                () = sleep_to(pace_at), if pace_at.is_some() => {
                    let mut chunk = Vec::new();
                    for _ in 0..PACE {
                        match pending.pop_front() {
                            Some(c) => chunk.extend_from_slice(&c),
                            None => break,
                        }
                    }
                    self.tapped(Dir::Sent, &chunk);
                    wr.write_all(&chunk).await.map_err(|_| SessErr::Io)?;
                    next_pace = Instant::now() + self.tuning.pace;
                }
                () = sleep_to(next_tick), if next_tick.is_some() => {
                    let (d, _) = mode.unwrap_or((Duration::from_secs(1), false));
                    next_tick = Some(Instant::now() + d);
                    let asks = self.family.tick(self, silence.counted()).map_err(|()| SessErr::Io)?;
                    if !asks.is_empty() {
                        silence.asked();
                    }
                    pending.extend(asks);
                }
            }
        }
    }

    // -- a UDP desk --------------------------------------------------------------------------------------------------------------
    async fn udp_session(self: &Arc<Self>) -> Result<(), SessErr> {
        let host = &self.cfg.host;
        let peer = resolve_v4(host, self.cfg.port).await.map_err(|_| SessErr::Route(format!("Could not find {host}.")))?;
        let sock = self.net.udp(TRAFFIC, &UdpOptions { recv_buffer: 1 << 20, ..hears(peer) }).map_err(|e| SessErr::Route(e.message))?;
        // A fresh socket has no readiness yet, and a send that is never retried refuses until it has.
        let _ = sock.writable().await;
        let sock = Arc::new(sock);
        *lock(&self.udp) = Some((Arc::clone(&sock), peer));
        let (me, listening) = (Arc::clone(self), Arc::clone(&sock));
        let from = peer.ip();
        let reader = tokio::spawn(async move {
            let mut buf = vec![0u8; 65536];
            loop {
                match listening.recv_from(&mut buf).await {
                    Ok((n, src)) if src.ip() == from => me.packet(&buf[..n]),
                    Ok(_) => {}
                    Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                }
            }
        });
        let _guard = Abort(reader);
        // One thing every desk answers, asked with each keepalive: a WING says nothing to `/*S`, and a desk switched on later has to be asked.
        let probe = self.family.osc_queries(self).into_iter().next().unwrap_or_default();
        *lock(&self.silence) = Silence::new();
        self.family.osc_keepalive(self);
        self.ask(&probe);
        let mut beat = Instant::now() + self.tuning.keepalive;
        // What is still to be asked for, a few at a time so that the keepalives go on meanwhile.
        let mut pending: VecDeque<String> = VecDeque::new();
        let (mut next, mut tries) = (None, 0);
        loop {
            tokio::select! {
                () = self.reread.notified() => {
                    self.family.osc_up(self);
                    pending = self.everything();
                    (next, tries) = (Some(Instant::now()), 0);
                    continue;
                }
                () = sleep_to(next), if next.is_some() => {
                    if pending.is_empty() {
                        if tries < ASK_AGAIN {
                            pending.extend(lock(&self.unanswered).iter().cloned());
                        }
                        if pending.is_empty() {
                            next = None;
                            self.loading.store(false, Ordering::SeqCst);
                            continue;
                        }
                        tries += 1;
                    }
                    for q in pending.drain(..pending.len().min(UDP_PACE)) {
                        let ask = osc::message(&q, &[]);
                        self.tapped(Dir::Sent, &ask);
                        let _ = sock.send_to(&ask, peer).await;
                    }
                    // After the last of them, long enough for an answer still on its way.
                    next = Some(Instant::now() + if pending.is_empty() { self.tuning.keepalive / 8 } else { self.tuning.pace });
                    continue;
                }
                () = sleep_to(Some(beat)) => beat = Instant::now() + self.tuning.keepalive,
            }
            let quiet = lock(&self.silence).counted();
            if self.mirror.connected() && quiet > self.tuning.lost {
                self.mirror.link(false);
                self.set_error(&format!("The desk at {host} stopped answering."));
                return Err(SessErr::Io);
            }
            self.family.osc_keepalive(self);
            self.ask(&probe);
            lock(&self.silence).asked();
            if !self.mirror.connected() && self.mirror.heard_at() == 0.0 {
                self.set_error(&format!("No answer from the desk at {host}:{}.", self.cfg.port));
            }
            // The asks or their answers were lost: ask again until names arrive.
            if next.is_none() && self.mirror.connected() && !self.named.load(Ordering::SeqCst) {
                pending = self.everything();
                (next, tries) = (Some(Instant::now()), 0);
            }
        }
    }

    /// All there is to ask a UDP desk for, none of it answered yet.
    fn everything(&self) -> VecDeque<String> {
        let asks = self.family.osc_queries(self);
        *lock(&self.unanswered) = asks.iter().cloned().collect();
        asks.into()
    }

    /// Whether a UDP desk is still being asked for what it holds.
    pub(crate) fn loading(&self) -> bool {
        self.loading.load(Ordering::SeqCst)
    }

    fn packet(&self, data: &[u8]) {
        self.tapped(Dir::Heard, data);
        let msgs = osc::parse(data);
        if msgs.is_empty() {
            return;
        }
        // Back after missing a keepalive or two: it may have restarted, so what it holds is asked for again.
        let before = std::mem::replace(&mut *lock(&self.silence), Silence::new());
        let silent = before.since.elapsed() > self.tuning.keepalive.mul_f64(2.5);
        self.mirror.heard();
        let was_down = !self.mirror.connected();
        if was_down {
            self.mirror.link(true);
            self.set_error("");
        }
        if was_down || silent {
            self.named.store(false, Ordering::SeqCst);
            self.loading.store(true, Ordering::SeqCst);
            self.reread.notify_one();
        }
        if msgs.iter().any(|(address, _)| address.ends_with("/name") && !address.contains("showfile")) {
            self.named.store(true, Ordering::SeqCst);
        }
        {
            let mut unanswered = lock(&self.unanswered);
            for (address, _) in &msgs {
                unanswered.remove(address);
            }
        }
        for (address, args) in &msgs {
            self.family.osc_apply(self, address, args);
        }
    }

    /// A packet as if the desk had sent it (a test's way to speak for the desk without a socket).
    pub fn hear(&self, data: &[u8]) {
        self.packet(data);
    }
}

/// What a UDP socket needs to hear `peer`: a desk on this computer answers from 127.0.0.1, which a socket bound to the network's address never hears.
fn hears(peer: SocketAddr) -> UdpOptions {
    UdpOptions { host: peer.ip().is_loopback().then(|| peer.ip()), ..UdpOptions::default() }
}

struct Abort(JoinHandle<()>);

impl Drop for Abort {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn sleep_to(at: Option<Instant>) {
    match at {
        Some(t) => tokio::time::sleep_until(t.into()).await,
        None => std::future::pending().await,
    }
}

fn strip_of(d: &Driver, key: &str) -> Option<(&'static str, u32)> {
    parse_strip(key).filter(|(k, n)| *n <= d.mirror.model.count(k))
}

fn colour_ok(d: &Driver) -> bool {
    d.mirror.model.colours
}

// ===================================================================================================================================
// Allen & Heath Avantis, dLive, GLD and Qu
// ===================================================================================================================================
#[derive(Default)]
struct AhState {
    parser: MidiParser,
    nrpn: NrpnState,
    bank: HashMap<u8, u8>,
    polls: u32,
    /// The last strip that answered a name ask on this connection: asked again as a sign of life.
    answered: Option<String>,
    polled: Option<Instant>,
    /// When Relay recalled a scene whose names have not been asked for yet.
    recalled: Option<Instant>,
}

/// Every this many name polls asks every strip again, for one a newly recalled show added.
const FULL_SWEEP: u32 = 10;

struct AllenHeath {
    codec: Ah,
    state: Mutex<AhState>,
    ahnet: bool,
}

impl AllenHeath {
    fn new(model: &'static Model, cfg: &Cfg) -> Self {
        Self { codec: Ah::new(model, cfg.midi_channel), state: Mutex::new(AhState::default()), ahnet: cfg.ahnet && model.id == "avantis" }
    }

    fn addr(&self, key: &str) -> Option<ah::Address> {
        let (kind, n) = parse_strip(key)?;
        self.codec.address(kind, n)
    }

    /// Ask for names and colours. Unless `all`, strips the desk has never answered for are left out: an Avantis has some 300 addresses and a show
    /// uses part of them.
    fn ask_names(&self, d: &Driver, all: bool) -> Vec<Vec<u8>> {
        let keys: Vec<String> = {
            let state = d.mirror.read();
            state.strips.iter().filter(|s| all || !state.absent(d.mirror.model, s)).map(|s| s.key.clone()).collect()
        };
        let mut asks = Vec::new();
        for key in keys {
            if let Some(a) = self.addr(&key).filter(|_| d.mirror.model.name_len > 0) {
                asks.push(self.codec.ask_name(a));
                asks.push(self.codec.ask_colour(a));
            }
        }
        asks
    }

    fn apply(&self, d: &Driver, st: &mut AhState, ev: &Midi) {
        let (m, c) = (&d.mirror, &self.codec);
        match ev {
            Midi::Note { ch, note, vel } => {
                if let Some(key) = c.strip_at(*ch, *note).filter(|_| *vel != 0) {
                    m.set_muted(key, *vel >= 0x40);
                }
            }
            Midi::Cc { ch, ctl, val } => {
                if *ctl == 0x00 {
                    st.bank.insert(*ch, *val);
                    return;
                }
                let Some((num, param, value, _)) = st.nrpn.cc(*ch, *ctl, *val, false) else { return };
                let Some(key) = c.strip_at(*ch, num) else { return };
                if param == 0x17 {
                    m.set_db(key, ah::ah_db(i64::from(value)));
                } else if key.starts_with("in") && m.model.id == "gld" && (0x20..0x20 + m.model.count("mix")).contains(&u32::from(param)) {
                    m.set_send(key, u32::from(param) - 0x20 + 1, None, Some(ah::ah_db(i64::from(value))));
                }
            }
            Midi::Pc { ch, program } => {
                if *ch == c.base {
                    let n = i64::from(st.bank.get(ch).copied().unwrap_or(0)) * 128 + i64::from(*program) + 1;
                    if (1..=i64::from(m.model.scenes)).contains(&n) {
                        m.set_scene(Some(n), None);
                    }
                }
            }
            Midi::Sysex(frame) => match c.sysex(frame) {
                Some(Sysex::Name(key, v)) => {
                    m.set_name(&key, &v);
                    st.answered = Some(key);
                }
                Some(Sysex::Colour(key, v)) => m.set_colour(&key, &v),
                None => {}
            },
        }
    }
}

impl Family for AllenHeath {
    fn can_send(&self) -> bool {
        matches!(self.codec.model.id, "avantis" | "dlive" | "gld")
    }

    fn tcp_start(&self, d: &Arc<Driver>) -> Vec<Vec<u8>> {
        *lock(&self.state) = AhState { polled: Some(Instant::now()), ..AhState::default() };
        if self.ahnet {
            let mut aux = lock(&d.aux);
            if aux.as_ref().is_none_or(JoinHandle::is_finished) {
                let me = Arc::clone(d);
                *aux = Some(tokio::spawn(async move { ahnet_loop(me).await }));
            }
        }
        self.ask_names(d, true)
    }

    fn tcp_feed(&self, d: &Driver, data: &[u8]) -> Result<Vec<Vec<u8>>, ()> {
        let mut st = lock(&self.state);
        for ev in st.parser.feed(data) {
            self.apply(d, &mut st, &ev);
        }
        Ok(Vec::new())
    }

    fn tick_mode(&self, d: &Driver) -> Option<(Duration, bool)> {
        Some((d.tuning.keepalive.min(d.tuning.name_poll), false))
    }

    fn tick(&self, d: &Driver, quiet: Duration) -> Result<Vec<Vec<u8>>, ()> {
        let (all, alive) = {
            let mut st = lock(&self.state);
            if st.answered.is_some() && quiet > d.tuning.lost {
                return Err(());
            }
            // A recalled scene is given a moment to load before its names are read.
            if st.recalled.is_some_and(|t| t.elapsed() >= d.tuning.keepalive / 4) {
                st.recalled = None;
                st.polled = Some(Instant::now());
                (Some(true), None)
            } else if st.polled.is_none_or(|t| t.elapsed() >= d.tuning.name_poll) {
                st.polled = Some(Instant::now());
                st.polls = st.polls.wrapping_add(1);
                (Some(st.polls.is_multiple_of(FULL_SWEEP)), None)
            } else {
                (None, st.answered.clone())
            }
        };
        Ok(match all {
            Some(all) => self.ask_names(d, all),
            None => alive.and_then(|key| self.addr(&key)).map(|a| self.codec.ask_name(a)).into_iter().collect(),
        })
    }

    fn mute(&self, d: &Driver, key: &str, on: bool) -> String {
        let Some(a) = self.addr(key) else { return NO_SUCH_STRIP.to_owned() };
        let said = d.write(self.codec.mute(a, on));
        if said.is_empty() {
            d.mirror.set_muted(key, on);
        }
        said
    }

    fn level(&self, d: &Driver, key: &str, db: f64) -> String {
        let Some(a) = self.addr(key) else { return NO_SUCH_STRIP.to_owned() };
        let said = d.write(self.codec.fader(a, db));
        if said.is_empty() {
            d.mirror.set_db(key, db);
        }
        said
    }

    fn name(&self, d: &Driver, key: &str, text: &str) -> String {
        let Some(a) = self.addr(key) else { return NO_SUCH_STRIP.to_owned() };
        let mut out = self.codec.name(a, &clean_name(text, d.mirror.model.name_len));
        out.extend(self.codec.ask_name(a));
        d.write(out)
    }

    fn colour(&self, d: &Driver, key: &str, colour: &str) -> String {
        let Some(a) = self.addr(key) else { return NO_SUCH_STRIP.to_owned() };
        let mut out = self.codec.colour(a, colour);
        out.extend(self.codec.ask_colour(a));
        d.write(out)
    }

    fn can_assign(&self) -> bool {
        self.codec.model.id == "avantis"
    }

    fn assign(&self, d: &Driver, key: &str, to: (&'static str, u32), on: bool) -> String {
        if !self.can_assign() {
            return NO_ASSIGN.to_owned();
        }
        let Some(a) = self.addr(key) else { return NO_SUCH_STRIP.to_owned() };
        let n = u8::try_from(to.1).unwrap_or(u8::MAX);
        d.write(match to.0 {
            "main" => self.codec.main_assign(a, on),
            "dca" => self.codec.dca_assign(a, n, on),
            _ => self.codec.mute_group_assign(a, n, on),
        })
    }

    fn preamp(&self, d: &Driver, socket: u8, set: Preamp) -> String {
        if !self.can_assign() {
            return NO_PREAMPS.to_owned();
        }
        d.write(match set {
            Preamp::Gain(db) => self.codec.preamp_gain(socket, db),
            Preamp::Pad(on) => self.codec.preamp_pad(socket, on),
            Preamp::Phantom(on) => self.codec.preamp_phantom(socket, on),
        })
    }

    fn send_to(&self, d: &Driver, key: &str, dest: &str, db: Option<f64>) -> String {
        if !self.can_assign() {
            return NO_SENDS.to_owned();
        }
        let (Some(from), Some(to)) = (self.addr(key), self.addr(dest)) else { return NO_SUCH_STRIP.to_owned() };
        d.write(self.codec.send_between(from, to, db))
    }

    fn recall(&self, d: &Driver, scene: i64) -> String {
        let said = d.write(self.codec.scene(scene));
        if said.is_empty() {
            lock(&self.state).recalled = Some(Instant::now());
            d.mirror.set_scene(Some(scene), None);
        }
        said
    }

    fn send(&self, d: &Driver, inp: u32, mix: u32, db: Option<f64>) -> String {
        let Some(msg) = self.codec.send(inp, mix, db) else { return NO_SENDS.to_owned() };
        let said = d.write(msg);
        if said.is_empty() {
            d.mirror.set_send(&format!("in{inp}"), mix, Some(db.is_some()), Some(db.unwrap_or(OFF_DB)));
        }
        said
    }
}

const MAX_HELLO_READS: usize = 256;

/// AH-Net: every input fader and the scene names (Avantis, when the operator turned it on).
async fn ahnet_loop(d: Arc<Driver>) {
    let mut first = true;
    while lock(&d.tx).is_some() {
        if let Ok(()) = ahnet_session(&d, first).await { first = false } else {
            "unreachable".clone_into(&mut lock(&d.ahnet_state));
            tokio::time::sleep(d.tuning.ahnet_retry).await;
        }
    }
}

async fn ahnet_session(d: &Arc<Driver>, read_scenes: bool) -> Result<(), ()> {
    let stream = d.net.connect_tcp(TRAFFIC, &d.cfg.host, d.tuning.ahnet_port, d.tuning.connect_timeout).await.map_err(|_| ())?;
    let (mut rd, mut wr) = tokio::io::split(stream);
    let mut buf: Vec<u8> = Vec::new();
    wr.write_all(&ah::ahnet_hello()).await.map_err(|_| ())?;
    // One deadline for the whole answer, so a desk that keeps talking about other things cannot hold this open.
    let hello = async {
        let mut chunk = vec![0u8; 4096];
        for _ in 0..MAX_HELLO_READS {
            let n = rd.read(&mut chunk).await.map_err(|_| ())?;
            if n == 0 {
                return Err(());
            }
            buf.extend_from_slice(&chunk[..n]);
            while let Some(f) = ah::ahnet_next(&mut buf) {
                if ah::ahnet_hello_ok(&f) {
                    return Ok(());
                }
            }
        }
        Err(())
    };
    tokio::time::timeout(Duration::from_secs(2), hello).await.map_err(|_| ())??;
    "ready".clone_into(&mut lock(&d.ahnet_state));
    for n in 1..=d.mirror.model.count("in") {
        wr.write_all(&ah::ahnet_fader_subscribe(n)).await.map_err(|_| ())?;
        if (n as usize).is_multiple_of(PACE) {
            tokio::time::sleep(d.tuning.pace).await;
        }
    }
    if read_scenes {
        for i in 0..d.cfg.scene_names {
            wr.write_all(&ah::ahnet_scene_ask(i)).await.map_err(|_| ())?;
            if let Some(name) = ahnet_wait(d, &mut rd, &mut buf, Duration::from_millis(400)).await? {
                d.mirror.name_scene(i64::from(i) + 1, &name);
            }
        }
    }
    let end = Instant::now() + d.tuning.ahnet_renew;
    while Instant::now() < end {
        ahnet_wait(d, &mut rd, &mut buf, end.saturating_duration_since(Instant::now())).await?;
    }
    Ok(())
}

/// Read frames for up to `timeout`, applying fader values; the first scene name seen ends the wait.
async fn ahnet_wait<R: tokio::io::AsyncRead + Unpin>(d: &Driver, rd: &mut R, buf: &mut Vec<u8>, timeout: Duration) -> Result<Option<String>, ()> {
    let end = Instant::now() + timeout.max(Duration::from_millis(50));
    let mut chunk = vec![0u8; 4096];
    while Instant::now() < end {
        let left = end.saturating_duration_since(Instant::now()).max(Duration::from_millis(50));
        let Ok(read) = tokio::time::timeout(left, rd.read(&mut chunk)).await else { return Ok(None) };
        let n = read.map_err(|_| ())?;
        if n == 0 {
            return Err(());
        }
        buf.extend_from_slice(&chunk[..n]);
        while let Some(f) = ah::ahnet_next(buf) {
            if let Some((inp, db)) = ah::ahnet_fader(&f) {
                d.mirror.set_db(&format!("in{inp}"), db);
                continue;
            }
            if let Some(name) = ah::ahnet_scene_name(&f) {
                return Ok(Some(name));
            }
        }
    }
    Ok(None)
}

// ===================================================================================================================================
// Allen & Heath SQ
// ===================================================================================================================================
struct SqDesk {
    codec: Sq,
    state: Mutex<AhState>,
}

impl SqDesk {
    fn new(model: &'static Model, cfg: &Cfg) -> Self {
        Self { codec: Sq::new(model, cfg.midi_channel), state: Mutex::new(AhState::default()) }
    }
}

impl Family for SqDesk {
    fn can_name(&self, _d: &Driver) -> bool {
        false
    }

    fn can_send(&self) -> bool {
        true
    }

    fn reads_sends(&self) -> bool {
        true
    }

    fn tcp_start(&self, _d: &Arc<Driver>) -> Vec<Vec<u8>> {
        *lock(&self.state) = AhState::default();
        self.codec.ask_all().chunks(9).map(<[u8]>::to_vec).collect()
    }

    fn tick_mode(&self, d: &Driver) -> Option<(Duration, bool)> {
        Some((d.tuning.keepalive, true))
    }

    /// The SQ says nothing on its own, so a quiet one is asked for one value again.
    fn tick(&self, d: &Driver, quiet: Duration) -> Result<Vec<Vec<u8>>, ()> {
        if quiet > d.tuning.lost {
            return Err(());
        }
        Ok(self.codec.ask_all().chunks(9).next().map(<[u8]>::to_vec).into_iter().collect())
    }

    fn tcp_feed(&self, d: &Driver, data: &[u8]) -> Result<Vec<Vec<u8>>, ()> {
        let mut st = lock(&self.state);
        for ev in st.parser.feed(data) {
            match ev {
                Midi::Cc { ch, ctl, val } => {
                    if ch != self.codec.ch {
                        continue;
                    }
                    if ctl == 0x00 {
                        st.bank.insert(0, val);
                        continue;
                    }
                    let Some((msb, lsb, vc, vf)) = st.nrpn.cc(ch, ctl, val, true) else { continue };
                    match self.codec.value(msb, lsb, vc, vf) {
                        Some(SqValue::Mute(key, on)) => d.mirror.set_muted(&key, on),
                        Some(SqValue::Level(key, db)) => d.mirror.set_db(&key, db),
                        Some(SqValue::Send(key, mix, on, db)) => d.mirror.set_send(&key, mix, on, db),
                        None => {}
                    }
                }
                Midi::Pc { ch, program } if ch == self.codec.ch => {
                    let n = i64::from(st.bank.get(&0).copied().unwrap_or(0)) * 128 + i64::from(program) + 1;
                    if (1..=i64::from(d.mirror.model.scenes)).contains(&n) {
                        d.mirror.set_scene(Some(n), None);
                    }
                }
                _ => {}
            }
        }
        Ok(Vec::new())
    }

    fn mute(&self, d: &Driver, key: &str, on: bool) -> String {
        strip_of(d, key).map_or_else(|| NO_SUCH_STRIP.to_owned(), |(k, n)| d.write(self.codec.mute(k, n, on)))
    }

    fn level(&self, d: &Driver, key: &str, db: f64) -> String {
        strip_of(d, key).map_or_else(|| NO_SUCH_STRIP.to_owned(), |(k, n)| d.write(self.codec.fader(k, n, db)))
    }

    fn colour(&self, _d: &Driver, _key: &str, _colour: &str) -> String {
        "The SQ takes no colours over MIDI.".to_owned()
    }

    fn recall(&self, d: &Driver, scene: i64) -> String {
        let said = d.write(self.codec.scene(scene));
        if said.is_empty() {
            d.mirror.set_scene(Some(scene), None);
        }
        said
    }

    fn send(&self, d: &Driver, inp: u32, mix: u32, db: Option<f64>) -> String {
        let m = d.mirror.model;
        if !(1..=m.count("in")).contains(&inp) || !(1..=m.count("mix")).contains(&mix) {
            return NO_SUCH_STRIP.to_owned();
        }
        d.write(self.codec.send(inp, mix, db))
    }
}

// ===================================================================================================================================
// Yamaha CL, QL, TF and DM over RCP
// ===================================================================================================================================
/// The longest unfinished RCP line kept; real ones are under a hundred bytes.
const MAX_LINE: usize = 64 * 1024;

struct Yamaha {
    lib: &'static str,
    lines: Mutex<Vec<u8>>,
}

impl Yamaha {
    fn new(model: &Model) -> Self {
        Self { lib: yamaha::library(model), lines: Mutex::new(Vec::new()) }
    }

    fn apply(&self, d: &Driver, line: &str) -> Vec<Vec<u8>> {
        let m = &d.mirror;
        // Only a refused change or recall is the operator's: a question one model does not know is not.
        if line.starts_with("ERROR set ") || line.starts_with("ERROR ssrecall_ex") {
            REFUSED.clone_into(&mut lock(&d.notice));
            m.noticed();
            m.heard();
            return Vec::new();
        }
        let Some(got) = yamaha::parse(line) else {
            if line.starts_with("OK") || line.starts_with("NOTIFY") {
                m.heard();
            }
            return Vec::new();
        };
        match got {
            Line::Level(key, v) => m.set_db(&key, v),
            Line::On(key, on) => m.set_muted(&key, !on),
            Line::Name(key, v) => m.set_name(&key, &v),
            Line::Colour(key, v) => m.set_colour(&key, &v),
            Line::SendLevel(i, mix, v) => m.set_send(&format!("in{i}"), mix, None, Some(v)),
            Line::SendOn(i, mix, v) => m.set_send(&format!("in{i}"), mix, Some(v), None),
            Line::Scene(n) => {
                m.set_scene(Some(n), None);
                return vec![format!("ssinfo_ex {} {n}\n", self.lib).into_bytes()];
            }
            Line::SceneName(n, title) => m.name_scene(n, &title),
            Line::Product(name) => m.set_product(&name),
        }
        Vec::new()
    }

    fn set(&self, d: &Driver, key: &str, what: &str, value: &Val) -> String {
        strip_of(d, key).map_or_else(|| NO_SUCH_STRIP.to_owned(), |(k, n)| d.write(yamaha::set_cmd(k, n, what, value).into_bytes()))
    }
}

impl Family for Yamaha {
    fn can_send(&self) -> bool {
        true
    }

    fn reads_sends(&self) -> bool {
        true
    }

    fn tcp_start(&self, d: &Arc<Driver>) -> Vec<Vec<u8>> {
        lock(&self.lines).clear();
        let mut asks = vec!["devinfo productname\n".to_owned(), format!("sscurrent_ex {}\n", self.lib)];
        let keys: Vec<String> = d.mirror.read().strips.iter().map(|s| s.key.clone()).collect();
        for key in keys {
            if let Some((kind, n)) = parse_strip(&key) {
                for w in ["Label/Name", "Label/Color", "Fader/On", "Fader/Level"] {
                    asks.push(yamaha::get_cmd(kind, n, w));
                }
            }
        }
        let m = d.mirror.model;
        for i in 0..m.count("in") {
            for mix in 0..m.count("mix") {
                asks.push(format!("get {} {i} {mix}\n", yamaha::SEND_ON));
                asks.push(format!("get {} {i} {mix}\n", yamaha::SEND_LEVEL));
            }
        }
        asks.into_iter().map(String::into_bytes).collect()
    }

    fn tcp_feed(&self, d: &Driver, data: &[u8]) -> Result<Vec<Vec<u8>>, ()> {
        let mut buf = lock(&self.lines);
        buf.extend_from_slice(data);
        let mut replies = Vec::new();
        while let Some(end) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=end).collect();
            replies.extend(self.apply(d, &String::from_utf8_lossy(&line)));
        }
        if buf.len() > MAX_LINE {
            buf.clear();
            return Err(());
        }
        Ok(replies)
    }

    fn tick_mode(&self, d: &Driver) -> Option<(Duration, bool)> {
        Some((d.tuning.keepalive, true))
    }

    fn tick(&self, d: &Driver, quiet: Duration) -> Result<Vec<Vec<u8>>, ()> {
        if quiet > d.tuning.lost {
            return Err(());
        }
        Ok(vec![b"devstatus runmode\n".to_vec()])
    }

    fn mute(&self, d: &Driver, key: &str, on: bool) -> String {
        self.set(d, key, "Fader/On", &Val::Int(i64::from(!on)))
    }

    fn level(&self, d: &Driver, key: &str, db: f64) -> String {
        self.set(d, key, "Fader/Level", &Val::Int(yamaha::level(db)))
    }

    fn name(&self, d: &Driver, key: &str, text: &str) -> String {
        self.set(d, key, "Label/Name", &Val::Text(&clean_name(text, d.mirror.model.name_len)))
    }

    fn colour(&self, d: &Driver, key: &str, colour: &str) -> String {
        self.set(d, key, "Label/Color", &Val::Text(yamaha::colour_word(colour)))
    }

    fn recall(&self, d: &Driver, scene: i64) -> String {
        d.write(format!("ssrecall_ex {} {scene}\n", self.lib).into_bytes())
    }

    fn send(&self, d: &Driver, inp: u32, mix: u32, db: Option<f64>) -> String {
        let m = d.mirror.model;
        if !(1..=m.count("in")).contains(&inp) || !(1..=m.count("mix")).contains(&mix) {
            return NO_SUCH_STRIP.to_owned();
        }
        let (x, y) = (inp - 1, mix - 1);
        let mut out = format!("set {} {x} {y} {}\n", yamaha::SEND_ON, u8::from(db.is_some()));
        if let Some(db) = db {
            out.push_str(&format!("set {} {x} {y} {}\n", yamaha::SEND_LEVEL, yamaha::level(db)));
        }
        d.write(out.into_bytes())
    }
}

// ===================================================================================================================================
// Behringer X32 and Midas M32 over OSC
// ===================================================================================================================================
struct X32;

impl X32 {
    fn set(&self, d: &Driver, key: &str, what: &str, value: Arg) -> String {
        let Some((kind, n)) = strip_of(d, key) else { return NO_SUCH_STRIP.to_owned() };
        let paths = bh::x32_paths(kind, n);
        let Some(p) = bh::path(&paths, what) else { return NO_SUCH_STRIP.to_owned() };
        let said = d.osc(p, &[value]);
        if said.is_empty() { d.ask(p) } else { said }
    }
}

impl Family for X32 {
    fn can_send(&self) -> bool {
        true
    }

    fn reads_sends(&self) -> bool {
        true
    }

    fn udp(&self) -> bool {
        true
    }

    fn osc_keepalive(&self, d: &Driver) {
        d.ask("/xremote");
        d.ask("/xinfo");
        d.osc("/meters", &[Arg::from(bh::X32_METERS), Arg::Int(1)]);
    }

    fn osc_queries(&self, d: &Driver) -> Vec<String> {
        let m = d.mirror.model;
        let mut qs = vec!["/-show/prepos/current".to_owned()];
        for s in &d.mirror.read().strips {
            if let Some((kind, n)) = parse_strip(&s.key) {
                qs.extend(bh::x32_paths(kind, n).into_iter().map(|(_, p)| p));
            }
        }
        for i in 1..=m.count("in") {
            for mix in 1..=m.count("mix") {
                qs.push(format!("/ch/{i:02}/mix/{mix:02}/on"));
                qs.push(format!("/ch/{i:02}/mix/{mix:02}/level"));
            }
        }
        qs.extend((0..m.scenes).map(|s| format!("/-show/showfile/scene/{s:03}/name")));
        qs
    }

    fn osc_apply(&self, d: &Driver, address: &str, args: &[Arg]) {
        let m = &d.mirror;
        let a0 = args.first();
        if address == bh::X32_METERS {
            if let Some(vals) = a0.and_then(Arg::blob).and_then(bh::x32_meters) {
                let keys: Vec<String> = m.read().strips.iter().map(|s| s.key.clone()).collect();
                m.set_meters(keys.iter().filter_map(|key| {
                    let (kind, n) = parse_strip(key)?;
                    let level = vals.get(bh::x32_meter_index(kind, n)?)?;
                    Some((key.as_str(), Some(level.unwrap_or(-90.0))))
                }));
                m.meters_read();
            }
            return;
        }
        if address == "/xinfo" && args.len() >= 3 {
            if let Some(t) = args[2].text() {
                m.set_product(t);
            }
            return;
        }
        if address == "/-show/prepos/current" {
            if let Some(v) = a0.and_then(Arg::int) {
                if v >= 0 {
                    m.set_scene(Some(v + 1), None);
                }
                return;
            }
        }
        if let (Some(n), Some(t)) = (bh::x32_scene_name(address), a0.and_then(Arg::text)) {
            m.name_scene(i64::from(n) + 1, t);
            return;
        }
        let Some(a0) = a0 else { return };
        if let Some((key, what)) = bh::x32_strip(address) {
            match (what, a0) {
                ("fader", Arg::Float(f)) => m.set_db(&key, bh::x32_db(f64::from(*f))),
                ("on", Arg::Int(i)) => m.set_muted(&key, *i == 0),
                ("name", Arg::Str(t)) => m.set_name(&key, t),
                ("colour", Arg::Int(i)) => m.set_colour(&key, bh::x32_colour(i64::from(*i))),
                _ => {}
            }
            return;
        }
        if let Some((i, mix, what)) = bh::x32_send(address) {
            match (what, a0) {
                ("level", Arg::Float(f)) => m.set_send(&format!("in{i}"), mix, None, Some(bh::x32_db(f64::from(*f)))),
                ("on", Arg::Int(v)) => m.set_send(&format!("in{i}"), mix, Some(*v == 1), None),
                _ => {}
            }
        }
    }

    fn mute(&self, d: &Driver, key: &str, on: bool) -> String {
        self.set(d, key, "on", Arg::Int(i32::from(!on)))
    }

    fn level(&self, d: &Driver, key: &str, db: f64) -> String {
        self.set(d, key, "fader", Arg::Float(bh::x32_level(db)))
    }

    fn name(&self, d: &Driver, key: &str, text: &str) -> String {
        self.set(d, key, "name", Arg::Str(clean_name(text, d.mirror.model.name_len)))
    }

    fn colour(&self, d: &Driver, key: &str, colour: &str) -> String {
        self.set(d, key, "colour", Arg::Int(bh::x32_colour_value(colour)))
    }

    fn recall(&self, d: &Driver, scene: i64) -> String {
        let said = d.osc("/-action/goscene", &[Arg::Int(i32::try_from(scene - 1).unwrap_or(0))]);
        if said.is_empty() { d.ask("/-show/prepos/current") } else { said }
    }

    fn send(&self, d: &Driver, inp: u32, mix: u32, db: Option<f64>) -> String {
        let m = d.mirror.model;
        if !(1..=m.count("in")).contains(&inp) || !(1..=m.count("mix")).contains(&mix) {
            return NO_SUCH_STRIP.to_owned();
        }
        let base = format!("/ch/{inp:02}/mix/{mix:02}");
        let mut said = d.osc(&format!("{base}/on"), &[Arg::Int(i32::from(db.is_some()))]);
        if let (true, Some(db)) = (said.is_empty(), db) {
            said = d.osc(&format!("{base}/level"), &[Arg::Float(bh::x32_level(db))]);
        }
        d.ask(&format!("{base}/on"));
        d.ask(&format!("{base}/level"));
        said
    }
}

// ===================================================================================================================================
// Behringer WING over OSC, its meters over its native protocol
// ===================================================================================================================================
struct Wing;

impl Wing {
    fn set(&self, d: &Driver, key: &str, what: &str, value: Arg) -> String {
        let Some((kind, n)) = strip_of(d, key) else { return NO_SUCH_STRIP.to_owned() };
        let paths = bh::wing_paths(kind, n);
        let Some(p) = bh::path(&paths, what) else { return NO_SUCH_STRIP.to_owned() };
        let said = d.osc(p, &[value]);
        if said.is_empty() { d.ask(p) } else { said }
    }
}

fn wing_level(db: f64) -> Arg {
    Arg::Float(db.max(-144.0) as f32)
}

impl Family for Wing {
    fn can_send(&self) -> bool {
        true
    }

    fn reads_sends(&self) -> bool {
        true
    }

    fn udp(&self) -> bool {
        true
    }

    fn osc_keepalive(&self, d: &Driver) {
        d.ask("/*S");
    }

    fn osc_up(&self, d: &Arc<Driver>) {
        let mut aux = lock(&d.aux);
        if aux.as_ref().is_none_or(JoinHandle::is_finished) {
            let me = Arc::clone(d);
            *aux = Some(tokio::spawn(async move { wing_meters_loop(me).await }));
        }
    }

    fn osc_queries(&self, d: &Driver) -> Vec<String> {
        let m = d.mirror.model;
        let mut qs = vec!["/$ctl/lib/$actidx".to_owned(), "/$ctl/lib".to_owned()];
        for s in &d.mirror.read().strips {
            if let Some((kind, n)) = parse_strip(&s.key) {
                qs.extend(bh::wing_paths(kind, n).into_iter().map(|(_, p)| p));
            }
        }
        for i in 1..=m.count("in") {
            for mix in 1..=m.count("mix") {
                qs.push(format!("/ch/{i}/send/{mix}/on"));
                qs.push(format!("/ch/{i}/send/{mix}/lvl"));
            }
        }
        qs
    }

    fn osc_apply(&self, d: &Driver, address: &str, args: &[Arg]) {
        let m = &d.mirror;
        if address == "/$ctl/lib/$actidx" {
            if let Some(v) = bh::wing_number(args).filter(|v| *v >= 1.0) {
                m.set_scene(Some(v as i64), None);
            }
            return;
        }
        if address.starts_with("/$ctl/lib") {
            if let Some(names) = bh::wing_scenes(args) {
                m.set_scenes(&names);
            }
            return;
        }
        if let Some((key, what)) = bh::wing_strip(address) {
            if what == "name" {
                if let Some(t) = bh::wing_text(args) {
                    m.set_name(&key, &t);
                }
                return;
            }
            if what == "colour" {
                if let Some(v) = bh::wing_colour_number(args) {
                    m.set_colour(&key, bh::wing_colour(Some(v)));
                }
                return;
            }
            let Some(v) = bh::wing_number(args) else { return };
            if what == "fader" {
                m.set_db(&key, v);
            } else {
                m.set_muted(&key, v >= 0.5);
            }
            return;
        }
        if let Some((i, mix, what)) = bh::wing_send(address) {
            if let Some(v) = bh::wing_number(args) {
                if what == "lvl" {
                    m.set_send(&format!("in{i}"), mix, None, Some(v));
                } else {
                    m.set_send(&format!("in{i}"), mix, Some(v >= 0.5), None);
                }
            }
        }
    }

    fn mute(&self, d: &Driver, key: &str, on: bool) -> String {
        self.set(d, key, "mute", Arg::Int(i32::from(on)))
    }

    fn level(&self, d: &Driver, key: &str, db: f64) -> String {
        self.set(d, key, "fader", wing_level(db))
    }

    fn name(&self, d: &Driver, key: &str, text: &str) -> String {
        self.set(d, key, "name", Arg::Str(clean_name(text, d.mirror.model.name_len)))
    }

    fn colour(&self, d: &Driver, key: &str, colour: &str) -> String {
        self.set(d, key, "colour", Arg::Float(bh::wing_colour_value(colour)))
    }

    fn recall(&self, d: &Driver, scene: i64) -> String {
        let mut said = d.osc("/$ctl/lib/$actionidx", &[Arg::Int(i32::try_from(scene).unwrap_or(0))]);
        if said.is_empty() {
            said = d.osc("/$ctl/lib/$action", &[Arg::from("GO")]);
        }
        if said.is_empty() { d.ask("/$ctl/lib/$actidx") } else { said }
    }

    fn send(&self, d: &Driver, inp: u32, mix: u32, db: Option<f64>) -> String {
        let m = d.mirror.model;
        if !(1..=m.count("in")).contains(&inp) || !(1..=m.count("mix")).contains(&mix) {
            return NO_SUCH_STRIP.to_owned();
        }
        let base = format!("/ch/{inp}/send/{mix}");
        let mut said = d.osc(&format!("{base}/on"), &[Arg::Int(i32::from(db.is_some()))]);
        if let (true, Some(db)) = (said.is_empty(), db) {
            said = d.osc(&format!("{base}/lvl"), &[wing_level(db)]);
        }
        d.ask(&format!("{base}/on"));
        d.ask(&format!("{base}/lvl"));
        said
    }
}

/// A WING's meters, for as long as the desk's own connection is up. The desk works without them, so a failure here only leaves them empty.
async fn wing_meters_loop(d: Arc<Driver>) {
    let meters = Meters::new(d.mirror.model);
    while d.mirror.connected() {
        let _ = wing_meters_session(&d, &meters).await;
        d.mirror.set_meters(meters.keys().map(|key| (key, None)));
        d.mirror.meters_read();
        tokio::time::sleep(d.tuning.wing_meters_retry).await;
    }
}

/// Asks for the meters and reads them until they stop or the desk closes the connection.
async fn wing_meters_session(d: &Driver, meters: &Meters) -> Result<(), ()> {
    let peer = resolve_v4(&d.cfg.host, d.tuning.wing_meters_port).await.map_err(|_| ())?;
    let sock = d.net.udp(TRAFFIC, &hears(peer)).map_err(|_| ())?;
    let port = sock.local_addr().map_err(|_| ())?.port();
    let stream = d.net.connect_tcp(TRAFFIC, &d.cfg.host, peer.port(), d.tuning.connect_timeout).await.map_err(|_| ())?;
    keep_alive(&stream);
    let (mut rd, mut wr) = tokio::io::split(stream);
    wr.write_all(&meters.subscribe(port)).await.map_err(|_| ())?;
    // A report is under 1 KB. What the desk says over TCP (every change, to everyone connected) is only read out of the way.
    let (mut packet, mut said) = (vec![0u8; 2048], vec![0u8; 4096]);
    let mut beat = Instant::now() + d.tuning.wing_meters_renew;
    let mut heard = false;
    loop {
        tokio::select! {
            got = sock.recv_from(&mut packet) => {
                // Windows reports an earlier packet's fate here; a socket that hears nothing more ends at the beat below.
                let Ok((n, from)) = got else {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                };
                let Some(levels) = packet.get(..n).filter(|_| from.ip() == peer.ip()).and_then(|p| meters.read(p)) else { continue };
                heard = true;
                d.mirror.set_meters(levels.map(|(key, db)| (key, Some(db))));
                d.mirror.meters_read();
            }
            n = rd.read(&mut said) => {
                if n.map_err(|_| ())? == 0 {
                    return Err(());
                }
            }
            () = sleep_to(Some(beat)) => {
                if !std::mem::take(&mut heard) {
                    return Err(());
                }
                wr.write_all(&wing_meters::renew()).await.map_err(|_| ())?;
                beat = Instant::now() + d.tuning.wing_meters_renew;
            }
        }
    }
}

#[allow(dead_code, reason = "a helper that not every test uses")]
fn unused(_: &Heard) {
    let _ = colour_ok;
}

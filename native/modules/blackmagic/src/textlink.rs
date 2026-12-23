//! The shared part of Blackmagic's two text protocols over TCP (HyperDeck on 9993, Videohub on 9990).
//!
//! A link keeps one connection to the device, connects again with a growing wait when it drops or goes quiet, asks the device something now and then so a
//! dead link is noticed, and hands every chunk it reads to the protocol's [`Wire`]. The connection goes through `Host::net()` on the module's traffic
//! class, so it follows the network port the operator chose. What a device says is kept in memory only; the admin page shows it, never an exception's text.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use relay_core::backoff::Backoff;
use relay_core::net::Net;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::task::JoinHandle;

use crate::atem::OnChange;
use crate::timing::{mono, Timing};
use crate::TRAFFIC;

/// A device that never ends a message is cut off, not stored.
const MAX_BUFFER: usize = 1 << 20;

/// What the link itself knows, for the protocol to set (`connected` once the device has greeted).
#[derive(Debug, Default, Clone)]
pub struct Flags {
    pub connected: bool,
    pub error: String,
}

/// One protocol's state machine: bytes in, text to send out.
pub trait Wire: Send + 'static {
    const NAME: &'static str;
    /// Seconds between pings while connected.
    const PING_S: f64;
    /// Forget what the last connection said.
    fn reset(&mut self);
    /// Take whole messages off the front of `buf`, pushing anything to answer onto `out`. Returns how many bytes were used, and whether anything changed.
    fn consume(&mut self, buf: &[u8], flags: &mut Flags, out: &mut Vec<String>) -> (usize, bool);
    /// Something harmless, so a dead link is noticed.
    fn ping(&mut self, out: &mut Vec<String>);
    /// About once a tick while the socket is open.
    fn tick(&mut self, _now: f64, _flags: &Flags, _out: &mut Vec<String>) {}
    /// Text that was sent (by the link or a route), for a protocol that matches answers to asks.
    fn sent(&mut self, text: &str);
    /// What was sent and how each thing was answered.
    fn asked(&self) -> &Asked;
}

/// The most sends and refusals remembered.
const MAX_ASKED: usize = 64;

/// Both protocols answer every command once, in order, so the n-th answer belongs to the n-th send.
#[derive(Debug, Default)]
pub struct Asked {
    sent: u64,
    /// The sends not yet answered, oldest first: `true` for a ping.
    waiting: VecDeque<bool>,
    /// The tickets that were refused, with why.
    refused: VecDeque<(u64, &'static str)>,
}

impl Asked {
    pub fn push(&mut self, ping: bool) {
        if self.waiting.len() == MAX_ASKED {
            self.waiting.pop_front();
        }
        self.waiting.push_back(ping);
        self.sent = self.sent.saturating_add(1);
    }

    /// The oldest send is answered, with the reason when it was refused. `true` when it was a ping.
    pub fn answer(&mut self, refused: Option<&'static str>) -> bool {
        let ticket = self.sent.saturating_sub(self.waiting.len() as u64).saturating_add(1);
        let Some(ping) = self.waiting.pop_front() else { return false };
        if let Some(why) = refused {
            if self.refused.len() == MAX_ASKED {
                self.refused.pop_front();
            }
            self.refused.push_back((ticket, why));
        }
        ping
    }

    /// The latest send's ticket.
    pub fn last(&self) -> u64 {
        self.sent
    }

    /// `None` while the send of `ticket` is not answered.
    pub fn result(&self, ticket: u64) -> Option<Result<(), &'static str>> {
        if self.sent.saturating_sub(self.waiting.len() as u64) < ticket {
            return None;
        }
        Some(self.refused.iter().find(|(t, _)| *t == ticket).map_or(Ok(()), |(_, why)| Err(*why)))
    }
}

/// How long a command's answer is waited for.
const ANSWER_WAIT: Duration = Duration::from_secs(3);

/// Why a command did not go through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    NotConnected,
    NoAnswer,
    /// The device's refusal, as a fixed sentence.
    Refused(&'static str),
}

struct Core<W: Wire> {
    wire: W,
    flags: Flags,
    tx: Option<UnboundedSender<String>>,
}

pub struct TextLink<W: Wire> {
    net: Net,
    host: String,
    port: u16,
    timing: Timing,
    on_change: OnChange,
    core: Mutex<Core<W>>,
    closed: AtomicBool,
    task: Mutex<Option<JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<W: Wire> TextLink<W> {
    pub fn new(wire: W, net: Net, host: &str, port: u16, timing: Timing, on_change: OnChange) -> Arc<Self> {
        Arc::new(Self {
            net,
            host: host.to_owned(),
            port,
            timing,
            on_change,
            core: Mutex::new(Core { wire, flags: Flags::default(), tx: None }),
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
        lock(&self.core).flags.connected
    }

    pub fn error(&self) -> String {
        lock(&self.core).flags.error.clone()
    }

    /// Read what the device has said. Do not hold it across an `await`.
    pub fn read<R>(&self, f: impl FnOnce(&W) -> R) -> R {
        f(&lock(&self.core).wire)
    }

    /// Send text now. `false` when there is no open connection to send on.
    pub fn send_text(&self, text: &str) -> bool {
        self.queue(text).is_some()
    }

    /// Send one command and wait for the device to take or refuse it.
    pub async fn send_asking(&self, text: &str) -> Result<(), Failed> {
        let ticket = self.queue(text).ok_or(Failed::NotConnected)?;
        let answer = async {
            loop {
                if let Some(said) = lock(&self.core).wire.asked().result(ticket) {
                    return said.map_err(Failed::Refused);
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(ANSWER_WAIT, answer).await.unwrap_or(Err(Failed::NoAnswer))
    }

    /// Queue text on the open connection. Its ticket.
    fn queue(&self, text: &str) -> Option<u64> {
        let mut c = lock(&self.core);
        let tx = c.tx.clone()?;
        if !c.flags.connected {
            return None;
        }
        c.wire.sent(text);
        let ticket = c.wire.asked().last();
        tx.send(text.to_owned()).ok().map(|()| ticket)
    }

    fn drop_connection(&self) {
        let was = {
            let mut c = lock(&self.core);
            let was = c.flags.connected;
            c.flags.connected = false;
            c.tx = None;
            was
        };
        if was {
            (self.on_change)();
        }
    }

    async fn run(self: Arc<Self>) {
        let mut backoff = Backoff::default();
        while !self.closed.load(Ordering::SeqCst) {
            let began = std::time::Instant::now();
            if let Err(sentence) = self.session().await {
                lock(&self.core).flags.error = sentence;
            }
            self.drop_connection();
            tokio::time::sleep(backoff.pause(&self.timing.backoff, began.elapsed())).await;
        }
    }

    /// One connection, until it ends. `Ok` when it ended by the device's doing or a quiet link; `Err` with the sentence when it never opened.
    async fn session(&self) -> Result<(), String> {
        {
            let mut c = lock(&self.core);
            c.wire.reset();
            c.flags.connected = false;
        }
        let stream = self.net.connect_tcp(TRAFFIC, &self.host, self.port, self.timing.connect).await.map_err(|e| {
            // A fixed sentence naming nothing the device said.
            let _ = e;
            format!("Could not reach the {}", W::NAME)
        })?;
        let (mut rd, mut wr) = tokio::io::split(stream);
        let (tx, mut rx) = unbounded_channel::<String>();
        lock(&self.core).tx = Some(tx);
        let mut heard = mono();
        let mut last_ping = heard;
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = vec![0u8; 8192];
        let mut tick = tokio::time::interval(self.timing.text_tick);
        let (ping_every, quiet) = (W::PING_S, self.timing.text_quiet.as_secs_f64());
        loop {
            tokio::select! {
                got = rd.read(&mut chunk) => {
                    let n = got.unwrap_or(0);
                    if n == 0 {
                        lock(&self.core).flags.error = format!("The {} closed the connection", W::NAME);
                        return Ok(());
                    }
                    heard = mono();
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.len() > MAX_BUFFER {
                        lock(&self.core).flags.error = format!("The {} sent something Relay could not read", W::NAME);
                        return Ok(());
                    }
                    let (used, out, changed) = {
                        let mut c = lock(&self.core);
                        let Core { wire, flags, .. } = &mut *c;
                        let mut out = Vec::new();
                        let (used, changed) = wire.consume(&buf, flags, &mut out);
                        for t in &out {
                            wire.sent(t);
                        }
                        (used, out, changed)
                    };
                    buf.drain(..used);
                    for t in out {
                        if wr.write_all(t.as_bytes()).await.is_err() {
                            return Ok(());
                        }
                    }
                    if changed {
                        (self.on_change)();
                    }
                }
                Some(text) = rx.recv() => {
                    if wr.write_all(text.as_bytes()).await.is_err() {
                        return Ok(());
                    }
                }
                _ = tick.tick() => {
                    let now = mono();
                    let mut out = Vec::new();
                    {
                        let mut c = lock(&self.core);
                        let Core { wire, flags, .. } = &mut *c;
                        if now - heard > quiet {
                            flags.error = if flags.connected { format!("The {} stopped answering", W::NAME) } else { format!("No answer from the {}", W::NAME) };
                            return Ok(());
                        }
                        if flags.connected && now - last_ping >= ping_every {
                            last_ping = now;
                            wire.ping(&mut out);
                        }
                        wire.tick(now, flags, &mut out);
                        for t in &out {
                            wire.sent(t);
                        }
                    }
                    for t in out {
                        if wr.write_all(t.as_bytes()).await.is_err() {
                            return Ok(());
                        }
                    }
                }
            }
        }
    }
}

/// The lines in `buf` up to its last newline, split into (line without `\r`), and how many bytes they used.
pub fn lines(buf: &[u8]) -> (Vec<String>, usize) {
    let mut out = Vec::new();
    let mut used = 0;
    while let Some(i) = buf[used..].iter().position(|b| *b == b'\n') {
        out.push(String::from_utf8_lossy(&buf[used..used + i]).trim_end_matches('\r').to_owned());
        used += i + 1;
    }
    (out, used)
}

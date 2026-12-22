//! One REAPER computer over OSC (`client.py`): send commands to REAPER's OSC control surface and follow what it reports.
//!
//! REAPER is set up with an OSC control surface (Preferences > Control/OSC/web) in "Configure device IP + local port" mode with the stock pattern file:
//! it listens on its local port (default 8000) and sends its state to the device IP and port, which is Relay's listen port here (default 9001). Checked
//! live against REAPER on macOS (2026-11-17), as the Python module's notes say:
//!
//! - `/record` and `/stop` with no argument are triggers. REAPER answers `/record`, `/play`, `/stop` (1.0 or 0.0) and, while rolling, `/time` about every
//!   90 ms.
//! - `/action <int>` runs any REAPER action by its command id. 40157 inserts a marker at the play (or edit) cursor and REAPER answers
//!   `/lastmarker/number/str` and `/lastmarker/time`; `/lastmarker/name <text>` then names that marker.
//! - `/action 41743` ("Control surface: refresh all surfaces") makes REAPER send its whole state again. REAPER paces what it sends (about 80 packets of
//!   1 KB a second), so a refresh queues ahead of live changes: with 64 tracks an answer came 8 to 14 s late. Relay refreshes on open and then only after
//!   REAPER was quiet for [`Timing::quiet`].
//! - Per-track feedback covers a bank of tracks (8 in the stock file); `/device/track/count` sets it to the computer's `tracks` setting. REAPER reports
//!   every slot in the bank, also slots with no track, as "Track N" at -inf dB with width 0.
//!
//! UDP has no connection: REAPER counts as reached while it answered within [`Timing::lost`].

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use relay_core::future::BoxFuture;
use relay_core::net::{resolve_v4, Net, UdpOptions};
use tokio::task::JoinHandle;

use crate::osc::{self, Arg, Message};

/// The traffic class (and so the network port) REAPER's socket uses.
pub const TRAFFIC: &str = "reaper";
/// Markers: Insert marker at current position.
pub const A_MARKER: i32 = 40157;
/// Control surface: refresh all surfaces.
pub const A_REFRESH: i32 = 41743;
/// A refresh is a burst of about 3,000 messages.
const RECV_BUFFER: usize = 4 << 20;

/// The seconds the module waits for things; a test makes them short. The defaults are what the Python module used.
#[derive(Clone, Debug)]
pub struct Timing {
    /// How often the service looks at every computer.
    pub tick: Duration,
    /// REAPER said nothing for this long: ask for the whole state.
    pub quiet: f64,
    /// No answer for this long: not reached (a refresh with 64 tracks took 14 s to answer).
    pub lost: f64,
    /// Between inserting a marker and naming it, so they arrive in order.
    pub marker_gap: Duration,
    /// How long REAPER has to report recording after Relay asked (it answers late after a refresh).
    pub start_grace: f64,
    /// REAPER should say it stopped by now (it took 9.9 s live, finishing the files).
    pub stop_confirm: f64,
    /// An unexpected stop stays an error this long unless recording starts again.
    pub unexpected: f64,
    /// How often the heartbeat looks at how quiet REAPER is.
    pub heartbeat: Duration,
    /// Try a taken listen port again this often.
    pub retry: Duration,
    /// How long the admin page's test waits for REAPER to answer.
    pub test_wait: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            tick: Duration::from_secs(1),
            quiet: 20.0,
            lost: 45.0,
            marker_gap: Duration::from_millis(50),
            start_grace: 15.0,
            stop_confirm: 30.0,
            unexpected: 600.0,
            heartbeat: Duration::from_secs(5),
            retry: Duration::from_secs(5),
            test_wait: Duration::from_secs(2),
        }
    }
}

/// Epoch seconds now.
pub fn wall() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub n: u32,
    pub name: String,
    pub armed: bool,
    pub muted: bool,
    pub vu: f64,
    pub volume_db: f64,
    pub width: String,
    /// When the meter was last above the silence level (0: never).
    pub loud_at: f64,
}

impl Track {
    pub fn new(n: u32) -> Self {
        Self { n, ..Self::default() }
    }

    /// REAPER reports empty slots too: "Track N", -inf dB and width 0. An armed slot is always a track.
    pub fn real(&self) -> bool {
        if self.armed {
            return true;
        }
        !(self.name == format!("Track {}", self.n) && self.volume_db <= -150.0 && (self.width == "0W" || self.width.is_empty()))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub recording: bool,
    /// REAPER has said whether it records; until then `recording` is only the default. Forgotten when REAPER was lost.
    pub record_heard: bool,
    pub playing: bool,
    pub stopped: bool,
    pub time: f64,
    /// Epoch seconds when recording started, as Relay saw it.
    pub record_since: Option<f64>,
    pub marker_name: String,
    pub marker_number: String,
    pub heard_at: f64,
    pub tracks: BTreeMap<u32, Track>,
}

impl Default for State {
    fn default() -> Self {
        Self { recording: false, record_heard: false, playing: false, stopped: true, time: 0.0, record_since: None, marker_name: String::new(), marker_number: String::new(), heard_at: 0.0, tracks: BTreeMap::new() }
    }
}

impl State {
    pub fn track(&mut self, n: u32) -> &mut Track {
        self.tracks.entry(n).or_insert_with(|| Track::new(n))
    }
}

pub fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host.parse::<IpAddr>().is_ok_and(|a| a.is_loopback())
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `/track/<n>/<what>` for the fields Relay follows.
fn track_address(address: &str) -> Option<(u32, &str)> {
    let (n, what) = address.strip_prefix("/track/")?.split_once('/')?;
    if !(1..=3).contains(&n.len()) || !n.bytes().all(|b| b.is_ascii_digit()) || !matches!(what, "name" | "recarm" | "mute" | "vu" | "volume/db" | "pan2/str") {
        return None;
    }
    Some((n.parse().ok()?, what))
}

/// Called with what REAPER sent, from a task of the link's; the machine acts on it.
pub type Handler = Arc<dyn Fn(Vec<Message>) -> BoxFuture<'static, ()> + Send + Sync>;

#[derive(Default)]
struct Io {
    socket: Option<Arc<tokio::net::UdpSocket>>, // allow-socket: the type of a socket Host::net() opened
    peer: Option<SocketAddr>,
    task: Option<JoinHandle<()>>,
}

/// The UDP socket to one REAPER and the state it reports.
pub struct Link {
    net: Net,
    pub host: String,
    pub port: u16,
    pub listen: u16,
    pub bank: u32,
    silent_vu: f64,
    timing: Timing,
    state: Mutex<State>,
    io: Mutex<Io>,
}

impl Link {
    pub fn new(net: Net, host: &str, port: u16, listen: u16, silent_vu: f64, tracks: u32, timing: Timing) -> Self {
        Self { net, host: host.to_owned(), port, listen, bank: tracks.clamp(1, 64), silent_vu, timing, state: Mutex::new(State::default()), io: Mutex::new(Io::default()) }
    }

    /// What REAPER has reported. Do not hold it across an `await`.
    pub fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    // -- socket ----------------------------------------------------------------------------------------------------------------------
    /// Resolve REAPER's address and bind Relay's listen port. The error is a fixed sentence.
    pub async fn open(&self, handler: Handler) -> Result<(), String> {
        let peer = resolve_v4(&self.host, self.port).await.map_err(|_| format!("Could not find {}.", self.host))?;
        // REAPER on this computer sends to 127.0.0.1, which a socket bound to the network's address never hears.
        let bind = is_loopback(&self.host).then(|| IpAddr::from([127, 0, 0, 1]));
        let sock = self.net.udp(TRAFFIC, &UdpOptions { port: self.listen, host: bind, recv_buffer: RECV_BUFFER, ..UdpOptions::default() }).map_err(|e| e.message)?;
        // A fresh socket has no readiness yet, and `try_send_to` (sent at once and never retried, so a send never waits) refuses until it has.
        let _ = sock.writable().await;
        let sock = Arc::new(sock);
        let (listening, from, host_loopback) = (Arc::clone(&sock), peer.ip(), is_loopback(&self.host));
        let task = tokio::spawn(async move {
            let mut buf = vec![0u8; 65536];
            loop {
                match listening.recv_from(&mut buf).await {
                    Ok((n, src)) => {
                        if src.ip() != from && !(src.ip().is_loopback() && host_loopback) {
                            continue;
                        }
                        let msgs = osc::parse(&buf[..n]);
                        if !msgs.is_empty() {
                            handler(msgs).await;
                        }
                    }
                    // A refused send is reported on the next receive on some systems; REAPER may be closed.
                    Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                }
            }
        });
        {
            let mut io = lock(&self.io);
            if let Some(old) = io.task.take() {
                old.abort();
            }
            *io = Io { socket: Some(sock), peer: Some(peer), task: Some(task) };
        }
        self.send("/device/track/count", &[Arg::Int(i32::try_from(self.bank).unwrap_or(16))]);
        self.refresh();
        Ok(())
    }

    pub fn close(&self) {
        let mut io = lock(&self.io);
        if let Some(t) = io.task.take() {
            t.abort();
        }
        io.socket = None;
    }

    pub fn is_open(&self) -> bool {
        lock(&self.io).socket.is_some()
    }

    /// Send one message. `false` when the socket is not open or the system refused it.
    pub fn send(&self, address: &str, args: &[Arg]) -> bool {
        let io = lock(&self.io);
        let (Some(sock), Some(peer)) = (&io.socket, io.peer) else { return false };
        sock.try_send_to(&osc::message(address, args), peer).is_ok()
    }

    pub fn refresh(&self) -> bool {
        self.send("/action", &[Arg::Int(A_REFRESH)])
    }

    pub fn reached(&self, now: f64) -> bool {
        let heard = lock(&self.state).heard_at;
        heard != 0.0 && now - heard < self.timing.lost
    }

    // -- commands (sent once, never retried) ---------------------------------------------------------------------------------------------
    pub fn record(&self) -> bool {
        self.send("/record", &[])
    }

    pub fn stop(&self) -> bool {
        self.send("/stop", &[])
    }

    pub fn action(&self, command: i32) -> bool {
        self.send("/action", &[Arg::Int(command)])
    }

    pub async fn marker(&self, name: &str) -> bool {
        if !self.send("/action", &[Arg::Int(A_MARKER)]) {
            return false;
        }
        if name.is_empty() {
            return true;
        }
        tokio::time::sleep(self.timing.marker_gap).await;
        self.send("/lastmarker/name", &[Arg::from(name)])
    }

    pub fn arm(&self, n: u32, on: bool) -> bool {
        self.send(&format!("/track/{n}/recarm"), &[Arg::Float(if on { 1.0 } else { 0.0 })])
    }

    pub fn mute(&self, n: u32, on: bool) -> bool {
        self.send(&format!("/track/{n}/mute"), &[Arg::Float(if on { 1.0 } else { 0.0 })])
    }

    // -- what REAPER says ----------------------------------------------------------------------------------------------------------------
    /// Take in what REAPER said. The kinds of change Relay acts on, in order: `marker`, `record` (it started or stopped), `record_first` (the first word
    /// that it does not record), `tracks`.
    pub fn apply(&self, msgs: &[Message], now: f64) -> Vec<&'static str> {
        let mut st = lock(&self.state);
        if st.heard_at != 0.0 && now - st.heard_at >= self.timing.lost {
            st.record_heard = false;
        }
        st.heard_at = now;
        let mut changed: BTreeSet<&'static str> = BTreeSet::new();
        for (address, args) in msgs {
            let a0 = args.first();
            let (num, text) = (a0.and_then(Arg::num), a0.and_then(Arg::text));
            match (address.as_str(), num, text) {
                ("/record", Some(v), _) => {
                    let on = v >= 0.5;
                    if on != st.recording {
                        st.recording = on;
                        st.record_since = on.then_some(now);
                        changed.insert("record");
                    } else if !st.record_heard && !on {
                        changed.insert("record_first");
                    }
                    st.record_heard = true;
                }
                ("/play", Some(v), _) => st.playing = v >= 0.5,
                ("/stop", Some(v), _) => st.stopped = v >= 0.5,
                ("/time", Some(v), _) => st.time = v,
                ("/lastmarker/name", _, Some(t)) => {
                    st.marker_name = cut(t, 100);
                    changed.insert("marker");
                }
                ("/lastmarker/number/str", _, Some(t)) => st.marker_number = cut(t, 10),
                _ => {
                    let Some((n, what)) = track_address(address) else { continue };
                    if !(1..=self.bank).contains(&n) {
                        continue;
                    }
                    let silent_vu = self.silent_vu;
                    let t = st.track(n);
                    match (what, num, text) {
                        ("name", _, Some(v)) => {
                            if cut(v, 60) != t.name {
                                t.name = cut(v, 60);
                                changed.insert("tracks");
                            }
                        }
                        ("recarm", Some(v), _) => {
                            if (v >= 0.5) != t.armed {
                                t.armed = v >= 0.5;
                                changed.insert("tracks");
                            }
                        }
                        ("mute", Some(v), _) => t.muted = v >= 0.5,
                        ("vu", Some(v), _) => {
                            // (Python's min(1.0, nan) is 1.0.)
                            t.vu = if v.is_nan() { 1.0 } else { v.clamp(0.0, 1.0) };
                            if t.vu >= silent_vu {
                                t.loud_at = now;
                            }
                        }
                        ("volume/db", Some(v), _) => t.volume_db = v,
                        ("pan2/str", _, Some(v)) => t.width = cut(v, 8),
                        _ => {}
                    }
                }
            }
        }
        changed.into_iter().collect()
    }
}

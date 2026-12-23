//! Shure wireless receivers over TCP 2202 (QLX-D, ULX-D, SLX-D): UNPROVEN ON HARDWARE (`shure.py`, #153).
//!
//! Written from Shure's published command-string bulletins and the MIT-licensed notes in stoatworks-labs/Dante-BabelBox, and tested only against a fake receiver.
//! No Shure receiver has been available to check it against. Messages are ASCII between `<` and `>`:
//!
//! ```text
//! client  < GET 1 BATT_CHARGE >           ask for one value
//! client  < SET 1 METER_RATE 00500 >      push RF and audio meters every 500 ms
//! device  < REP 1 BATT_CHARGE 085 >       the answer; also sent unprompted when a value changes
//! device  < SAMPLE 1 ALL AX 090 030 >     meters: antenna (AX, XB, XX), RF 0-115 (dBm = n - 128), audio 0-50
//! ```
//!
//! SLX-D names three things differently (`TX_MODEL`, `TX_BATT_BARS` 0-5, `TX_BATT_MINS`) and its meters are
//! `SAMPLE n ALL <audio peak> <audio> <rf>`, each n - 120. Taken from Bitfocus's Companion module for Shure; Shure's own
//! SLX-D document could not be read, so check these on a receiver.
//!
//! Unproven points, to check on a real receiver: whether these keys are spelled as here on every model, whether a receiver answers `GET` for a channel it does
//! not have, and the meter scale of audio (0-50, taken as a straight 0-100 after x2).

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use relay_core::backoff::Backoff;
use relay_core::bench::{Dir, Tap};
use relay_core::Net;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::task::JoinHandle;

pub const TRAFFIC: &str = "wireless_mics";
pub const DEFAULT_PORT: i64 = 2202;
const CONNECT: Duration = Duration::from_secs(5);
const READ: Duration = Duration::from_secs(1);
/// Nothing heard for this long: the link is dead.
const QUIET: Duration = Duration::from_secs(30);
/// Asked something harmless this often so a dead link is noticed.
const POLL: Duration = Duration::from_secs(10);
const BACKOFF: [u64; 5] = [1, 2, 4, 8, 15];
const MAX_BUFFER: usize = 1 << 16;
const METER_RATE: &str = "00500";
/// A receiver answers only the names its model has.
const KEYS: [&str; 8] = ["TX_TYPE", "TX_MODEL", "BATT_CHARGE", "TX_BATT_BARS", "BATT_RUN_TIME", "TX_BATT_MINS", "AUDIO_MUTE", "CHAN_NAME"];
/// The range shown as 0-100.
const RF_FLOOR_DBM: i64 = -100;
const RF_CEIL_DBM: i64 = -30;

/// Python's `str.isspace` for the characters ASCII text can hold: the six C whitespace and the four separators `\x1c`..`\x1f`.
fn space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r' | 0x1c..=0x1f)
}

/// Whole messages off the front of `buf` as lists of words, and what is left (an unfinished message).
pub fn parse(buf: &[u8]) -> (Vec<Vec<String>>, Vec<u8>) {
    let mut out = Vec::new();
    let mut buf = buf;
    loop {
        let Some(start) = buf.iter().position(|b| *b == b'<') else { return (out, Vec::new()) };
        let Some(len) = buf[start..].iter().position(|b| *b == b'>') else { return (out, buf[start..].to_vec()) };
        let end = start + len;
        // `decode("ascii", "replace")`: every byte past 127 becomes U+FFFD, which is neither a space nor a digit.
        let words: Vec<String> = buf[start + 1..end].split(|b| space(*b)).filter(|w| !w.is_empty()).map(|w| w.iter().map(|b| if b.is_ascii() { char::from(*b) } else { '\u{fffd}' }).collect()).collect();
        if !words.is_empty() {
            out.push(words);
        }
        buf = &buf[end + 1..];
    }
}

/// What a channel last said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chan {
    pub present: bool,
    pub tx: String,
    pub name: String,
    pub battery: Option<i64>,
    pub minutes: Option<i64>,
    pub muted: bool,
    pub rf_dbm: Option<i64>,
    pub audio: Option<i64>,
    pub antenna: String,
    /// The last battery level heard, kept when the transmitter goes.
    pub last_battery: Option<i64>,
    /// A transmitter was here and is not any more.
    pub gone: bool,
}

impl Chan {
    fn charge(&mut self, percent: Option<i64>) {
        self.battery = percent;
        self.last_battery = percent.or(self.last_battery);
    }
}

/// Python's `str.isdigit` on a word of ASCII text, then `int()`; a number too long for 64 bits is as large as one (every use compares it to a limit).
fn number(word: &str) -> Option<u64> {
    (!word.is_empty() && word.bytes().all(|b| b.is_ascii_digit())).then(|| word.parse().unwrap_or(u64::MAX))
}

fn small(word: &str, limit: u64) -> Option<i64> {
    number(word).filter(|n| *n <= limit).and_then(|n| i64::try_from(n).ok())
}

/// Fold one message into the per-channel state (channel 1 is `chans[0]`). A meter sample arrives many times a second, so
/// nothing is copied to tell whether it changed anything.
pub fn apply(chans: &mut [Chan], words: &[String]) {
    if words.len() < 3 || !matches!(words[0].as_str(), "REP" | "SAMPLE") {
        return;
    }
    let Some(n) = number(&words[1]) else { return };
    let Some(c) = usize::try_from(n).ok().filter(|n| (1..=chans.len()).contains(n)).map(|n| &mut chans[n - 1]) else { return };
    if words[0] == "SAMPLE" {
        // SAMPLE n ALL <antenna> <rf> <audio>
        if words.len() >= 6 && words[2] == "ALL" {
            if number(&words[3]).is_some() {
                // SLX-D: audio peak, audio, RF. -50 to 0 dBFS of audio is the meter's 0-50.
                if let (Some(audio), Some(rf)) = (number(&words[4]), number(&words[5])) {
                    c.antenna = String::new();
                    c.rf_dbm = Some(i64::try_from(rf.min(120)).unwrap_or(120) - 120);
                    c.audio = Some((i64::try_from(audio.min(120)).unwrap_or(120) - 70).clamp(0, 50));
                }
            } else if let (Some(rf), Some(audio)) = (number(&words[4]), number(&words[5])) {
                c.antenna = if matches!(words[3].as_str(), "AX" | "XB" | "XX") { words[3].clone() } else { String::new() };
                c.rf_dbm = Some(i64::try_from(rf.min(115)).unwrap_or(115) - 128);
                c.audio = Some(i64::try_from(audio.min(50)).unwrap_or(50));
            }
        }
        return;
    }
    let value = words[3..].join(" ");
    match words[2].as_str() {
        "TX_TYPE" | "TX_MODEL" => {
            let absent = matches!(value.as_str(), "" | "UNKN" | "UNKNOWN");
            if absent {
                c.gone |= c.present;
            } else if c.gone {
                c.gone = false;
                c.last_battery = None;
            }
            c.tx = if absent { String::new() } else { value };
            c.present = !absent;
            if !c.present {
                c.battery = None;
                c.minutes = None;
                c.rf_dbm = None;
                c.audio = None;
            }
        }
        // 255: unknown
        "BATT_CHARGE" => c.charge(small(&value, 100)),
        // 255: unknown
        "TX_BATT_BARS" => c.charge(small(&value, 5).map(|bars| bars * 20)),
        // 65535: unknown
        "BATT_RUN_TIME" => c.minutes = small(&value, 65534),
        // 65533: communication warning, 65534: calculating, 65535: unknown
        "TX_BATT_MINS" => c.minutes = small(&value, 65532),
        "AUDIO_MUTE" => c.muted = value == "ON",
        "CHAN_NAME" => c.name = value.trim_matches(['{', '}', ' ']).chars().take(31).collect(),
        _ => {}
    }
}

pub fn rf_percent(dbm: Option<i64>) -> Option<i64> {
    let span = RF_CEIL_DBM - RF_FLOOR_DBM;
    dbm.map(|d| (((d as f64) - RF_FLOOR_DBM as f64) * 100.0 / span as f64).round().clamp(0.0, 100.0) as i64)
}

pub fn audio_percent(level: Option<i64>) -> Option<i64> {
    level.map(|l| l.saturating_mul(2).clamp(0, 100))
}

struct State {
    chans: Vec<Chan>,
    connected: bool,
    error: String,
}

/// One Shure receiver: a connection that keeps itself alive and the state of each of its channels.
pub struct Receiver {
    pub id: String,
    state: Mutex<State>,
    task: Mutex<Option<JoinHandle<()>>>,
    /// Set only on a bench check's own connection (#936).
    tap: OnceLock<Arc<Tap>>,
}

impl Receiver {
    pub fn new(id: &str, channels: usize) -> Arc<Self> {
        Arc::new(Self { id: id.to_owned(), state: Mutex::new(State { chans: vec![Chan::default(); channels], connected: false, error: String::new() }), task: Mutex::new(None), tap: OnceLock::new() })
    }

    /// Record everything this connection sends and hears. Before [`Receiver::start`].
    pub fn record(&self, tap: Arc<Tap>) {
        let _ = self.tap.set(tap);
    }

    fn tapped(&self, dir: Dir, bytes: &[u8]) {
        if let Some(tap) = self.tap.get() {
            tap.record(dir, bytes);
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn connected(&self) -> bool {
        self.lock().connected
    }

    pub fn error(&self) -> String {
        self.lock().error.clone()
    }

    /// Channel `n` (from 1) as the receiver last said, or `None` for a channel this receiver was not opened with.
    pub fn chan(&self, n: usize) -> Option<Chan> {
        n.checked_sub(1).and_then(|i| self.lock().chans.get(i).cloned())
    }

    /// Connect, and keep connecting, to `host:port` through the `wireless_mics` traffic class's network port.
    pub fn start(self: &Arc<Self>, net: Net, host: String, port: u16) {
        let me = Arc::clone(self);
        let mut task = self.task.lock().unwrap_or_else(PoisonError::into_inner);
        if task.is_none() {
            *task = Some(tokio::spawn(async move { me.run(net, host, port).await }));
        }
    }

    pub async fn close(&self) {
        let task = self.task.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(t) = task {
            t.abort();
            let _ = t.await;
        }
        self.drop_link();
    }

    /// The link is gone: offline, every reading forgotten.
    fn drop_link(&self) {
        let mut st = self.lock();
        st.connected = false;
        st.chans.iter_mut().for_each(|c| *c = Chan::default());
    }

    async fn run(self: Arc<Self>, net: Net, host: String, port: u16) {
        let mut backoff = Backoff::default();
        let waits = BACKOFF.map(Duration::from_secs);
        loop {
            let began = Instant::now();
            if let Err(why) = self.session(&net, &host, port).await {
                self.lock().error = why;
            }
            self.drop_link();
            tokio::time::sleep(backoff.pause(&waits, began.elapsed())).await;
        }
    }

    fn ask(&self) -> Vec<String> {
        let mut out = Vec::new();
        for n in 1..=self.lock().chans.len() {
            // Per channel: "channel 0" for SET is not shown in Shure's docs.
            out.push(format!("SET {n} METER_RATE {METER_RATE}"));
            out.extend(KEYS.iter().map(|k| format!("GET {n} {k}")));
        }
        out
    }

    /// One connection, until it ends; `Err` is the sentence for the page.
    async fn session(&self, net: &Net, host: &str, port: u16) -> Result<(), String> {
        let tcp = net.connect_tcp(TRAFFIC, host, port, CONNECT).await.map_err(|e| if e.message == "The connection could not be made." { "Could not reach the receiver".to_owned() } else { e.message })?;
        let (mut reader, mut writer) = tokio::io::split(tcp);
        {
            let mut st = self.lock();
            st.connected = true;
            st.error.clear();
        }
        for line in self.ask() {
            let line = format!("< {line} >");
            self.tapped(Dir::Sent, line.as_bytes());
            say(&mut writer, line.as_bytes()).await?;
        }
        let mut heard = Instant::now();
        let mut last_poll = heard;
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let data = match tokio::time::timeout(READ, reader.read(&mut chunk)).await {
                Ok(Ok(0)) => return Err("The receiver closed the connection".to_owned()),
                Ok(Ok(n)) => Some(n),
                Ok(Err(_)) => return Err("Lost the connection".to_owned()),
                Err(_) => None,
            };
            let now = Instant::now();
            if let Some(n) = data {
                heard = now;
                self.tapped(Dir::Heard, &chunk[..n]);
                buf.extend_from_slice(&chunk[..n]);
                let (msgs, rest) = parse(&buf);
                buf = rest;
                if buf.len() > MAX_BUFFER {
                    return Err("The receiver sent something Relay could not read".to_owned());
                }
                let mut st = self.lock();
                for m in &msgs {
                    apply(&mut st.chans, m);
                }
            }
            if now.duration_since(heard) > QUIET {
                return Err("The receiver stopped answering".to_owned());
            }
            if now.duration_since(last_poll) >= POLL {
                last_poll = now;
                self.tapped(Dir::Sent, b"< GET 1 TX_TYPE >");
                say(&mut writer, b"< GET 1 TX_TYPE >").await?;
            }
        }
    }
}

/// One command to the receiver; a receiver that stops taking them must not hold the link open.
async fn say<W: tokio::io::AsyncWrite + Unpin>(writer: &mut W, data: &[u8]) -> Result<(), String> {
    match tokio::time::timeout(CONNECT, writer.write_all(data)).await {
        Ok(Ok(())) => Ok(()),
        _ => Err("Lost the connection".to_owned()),
    }
}

//! One SDR, read on a thread of its own. USB reads block, so this never runs on the async runtime: the service sends it
//! commands (sweep, auto gain, clip) and reads the levels it publishes.
//!
//! The thread opens the radio, reads each group of mics in turn (`relay_rf::mics`), and puts the latest level of every
//! mic where the service can see it. A radio that goes away (unplugged, or a Pi that stops answering) ends the read
//! loop; the thread says so and tries again every two seconds, which is also how a hot-plug is noticed.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use relay_rf::rtltcp::Tunable;
use relay_rf::{dsp, mics, sweep, IqSource};
use tokio::sync::oneshot;

/// FFT bins and averaged frames in one reading: 4096 x 16 samples is about 27 ms of IQ.
const BINS: usize = 4096;
const FRAMES: usize = 16;
/// Each reading takes at least this long, so one mic does not spin a core and the USB bus.
const CYCLE: Duration = Duration::from_millis(100);
const RETRY: Duration = Duration::from_secs(2);
/// Raw IQ kept per group for a clip: the last 16 readings, about 0.4 s of samples spread over at least 1.6 s. That is
/// longer than the watch takes to see a mic go quiet and ask for it to be held.
const RING_BYTES: usize = 1 << 21;
/// How long a clip goes on recording after the dropout that asked for it.
const CLIP_AFTER_BYTES: usize = 2_400_000 * 2; // one second
/// A sweep reads this many bins and frames per hop.
const SWEEP_BINS: usize = 2048;
const SWEEP_FRAMES: usize = 8;
/// The strongest bin of an auto-gain reading must stay this far under full scale.
const HEADROOM_DB: f32 = 12.0;
const GAIN_READINGS: u32 = 5;

pub trait Radio: Tunable + Send {}
impl<T: Tunable + Send> Radio for T {}

/// A boxed radio that is itself an `IqSource`, so `sweep::run` takes it.
pub struct Dev(pub Box<dyn Radio>);

impl IqSource for Dev {
    fn flush(&mut self) -> Result<(), String> {
        self.0.flush()
    }
    fn tune(&mut self, hz: u32) -> Result<(), String> {
        self.0.tune(hz)
    }
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        self.0.read(buf)
    }
    fn sample_rate(&self) -> u32 {
        self.0.sample_rate()
    }
}

/// How the service reaches one SDR.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub remote: Option<(String, u16)>,
    pub serial: String,
    /// Manual gain in tenths of a dB; `None` is the tuner's automatic gain.
    pub gain: Option<i32>,
    pub ppm: i32,
}

/// Opens the radio a `Device` names. The server's opener uses USB or a routed TCP stream; a test's gives a fake.
pub type Opener = Arc<dyn Fn(&Device) -> Result<Box<dyn Radio>, String> + Send + Sync>;

/// A mic to read.
#[derive(Clone, Debug, PartialEq)]
pub struct Mic {
    pub id: String,
    pub hz: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Searching,
    Reading,
    Failed,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub state: State,
    /// A fixed sentence for the page.
    pub detail: String,
}

#[derive(Clone, Copy, Debug)]
pub struct Level {
    pub dbfs: f32,
    pub floor: f32,
    pub at: Instant,
}

#[derive(Default)]
pub struct Shared {
    status: Mutex<Option<Status>>,
    levels: Mutex<BTreeMap<String, Level>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn say(&self, state: State, detail: &str) {
        *lock(&self.status) = Some(Status { state, detail: detail.to_owned() });
    }

    pub fn status(&self) -> Status {
        lock(&self.status).clone().unwrap_or(Status { state: State::Searching, detail: "Starting.".to_owned() })
    }

    pub fn level(&self, mic: &str) -> Option<Level> {
        lock(&self.levels).get(mic).copied()
    }
}

/// Raw IQ from the clip: what was read as the mic went quiet, then a second from when the clip was asked for.
pub struct Clip {
    pub center: u32,
    pub rate: u32,
    pub iq: Vec<u8>,
    /// How many bytes of `iq` came before the request.
    pub before: usize,
}

pub enum Cmd {
    Sweep { start: u32, stop: u32, reply: oneshot::Sender<Result<sweep::Sweep, String>> },
    /// Find the highest gain that does not overload the tuner, set it, and say it (tenths of a dB).
    /// It looks at every tune in `around`, so a strong mic anywhere on the roster holds the gain down.
    AutoGain { around: Vec<u32>, reply: oneshot::Sender<Result<i32, String>> },
    /// This mic just went quiet: keep what was read around that moment, for the clip if it turns out to be a dropout.
    Hold { mic: String },
    Clip { mic: String, reply: oneshot::Sender<Result<Clip, String>> },
}

/// A ring of the most recent bytes, written without allocating.
struct Ring {
    buf: Vec<u8>,
    next: usize,
    full: bool,
}

impl Ring {
    fn new(size: usize) -> Self {
        Self { buf: vec![0; size], next: 0, full: false }
    }

    fn push(&mut self, mut data: &[u8]) {
        let size = self.buf.len();
        if data.len() >= size {
            data = data.get(data.len() - size..).unwrap_or(data);
        }
        for &b in data {
            if let Some(slot) = self.buf.get_mut(self.next) {
                *slot = b;
            }
            self.next += 1;
            if self.next == size {
                self.next = 0;
                self.full = true;
            }
        }
    }

    /// Oldest first. Starts on an even byte so the I and Q pairs stay in step.
    fn snapshot(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.buf.len());
        if self.full {
            out.extend_from_slice(self.buf.get(self.next..).unwrap_or(&[]));
        }
        out.extend_from_slice(self.buf.get(..self.next).unwrap_or(&[]));
        if out.len() % 2 == 1 {
            out.remove(0);
        }
        out
    }
}

pub struct Reader {
    pub device: Device,
    pub shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    tx: Sender<Cmd>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl Reader {
    pub fn spawn(device: Device, roster: Vec<Mic>, open: Opener) -> Reader {
        let shared = Arc::new(Shared::default());
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let join = {
            let (device, shared, stop) = (device.clone(), Arc::clone(&shared), Arc::clone(&stop));
            std::thread::Builder::new().name(format!("rf-{}", device.id)).spawn(move || run(&device, &roster, &open, &shared, &rx, &stop)).ok()
        };
        Reader { device, shared, stop, tx, join: Mutex::new(join) }
    }

    /// `false` when the reader has ended.
    pub fn send(&self, cmd: Cmd) -> bool {
        self.tx.send(cmd).is_ok()
    }

    /// Ask it to end and wait for it. Blocks for up to a second or so: call from a blocking context.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = lock(&self.join).take() {
            let _ = join.join();
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed); // the thread ends on its own; nothing waits for it here
    }
}

/// A fixed sentence for what went wrong; the radio's own error text goes to the log, not to a browser.
fn explain(device: &Device, error: &str) -> &'static str {
    tracing::warn!("rf_monitor {}: {error}", device.id);
    if device.remote.is_some() {
        "The remote SDR is not answering. Check its address and that rtl_tcp or relay-rf serve is running."
    } else if error.contains("No") || error.contains("not found") || error.contains("no device") {
        "No SDR found. Plug in an RTL-SDR dongle."
    } else {
        "The SDR could not be opened. Another program may be using it."
    }
}

/// A fixed sentence for an SDR that was reading and stopped. The next try to open it says more.
fn explain_lost(device: &Device, error: &str) -> &'static str {
    if device.remote.is_some() {
        return explain(device, error);
    }
    tracing::warn!("rf_monitor {}: {error}", device.id);
    "The SDR stopped answering. Check it is plugged in."
}

/// Wait `how_long`, answering any command with a sentence, and stop early when asked to.
fn idle(rx: &Receiver<Cmd>, stop: &AtomicBool, how_long: Duration, why: &str) {
    let until = Instant::now() + how_long;
    while !stop.load(Ordering::Relaxed) && Instant::now() < until {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(cmd) => refuse(cmd, why),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn refuse(cmd: Cmd, why: &str) {
    match cmd {
        Cmd::Sweep { reply, .. } => drop(reply.send(Err(why.to_owned()))),
        Cmd::AutoGain { reply, .. } => drop(reply.send(Err(why.to_owned()))),
        Cmd::Clip { reply, .. } => drop(reply.send(Err(why.to_owned()))),
        Cmd::Hold { .. } => {}
    }
}

fn run(device: &Device, roster: &[Mic], open: &Opener, shared: &Shared, rx: &Receiver<Cmd>, stop: &AtomicBool) {
    while !stop.load(Ordering::Relaxed) {
        shared.say(State::Searching, "Looking for the SDR.");
        let mut radio = match open(device) {
            Ok(r) => Dev(r),
            Err(e) => {
                let why = explain(device, &e);
                shared.say(State::Failed, why);
                idle(rx, stop, RETRY, why);
                continue;
            }
        };
        if let Err(e) = tune_up(&mut radio, device) {
            let why = explain(device, &e);
            shared.say(State::Failed, why);
            idle(rx, stop, RETRY, why);
            continue;
        }
        shared.say(State::Reading, "Reading.");
        if let Err(e) = read_loop(&mut radio, roster, shared, rx, stop) {
            let why = explain_lost(device, &e);
            shared.say(State::Failed, why);
            idle(rx, stop, RETRY, why);
        }
    }
}

fn tune_up(radio: &mut Dev, device: &Device) -> Result<(), String> {
    radio.0.set_rate(relay_rf::sdr::RATE)?;
    radio.0.set_ppm(device.ppm)?;
    radio.0.set_gain(device.gain.is_some(), device.gain.unwrap_or(0))
}

/// Read until `buf` is full.
fn fill(radio: &mut Dev, buf: &mut [u8]) -> Result<(), String> {
    let mut got = 0;
    while got < buf.len() {
        let n = radio.read(buf.get_mut(got..).unwrap_or_default())?;
        if n == 0 {
            return Err("short read".to_owned());
        }
        got += n;
    }
    Ok(())
}

/// Tune and read one spectrum, throwing away what was captured before the retune.
fn spectrum(radio: &mut Dev, center: u32, raw: &mut [u8]) -> Result<Vec<f32>, String> {
    radio.tune(center)?;
    radio.flush()?;
    fill(radio, raw)?;
    Ok(dsp::power_spectrum(raw, BINS))
}

fn read_loop(radio: &mut Dev, roster: &[Mic], shared: &Shared, rx: &Receiver<Cmd>, stop: &AtomicBool) -> Result<(), String> {
    let hz: Vec<f64> = roster.iter().map(|m| m.hz).collect();
    let groups = mics::group(&hz);
    let mut rings: Vec<Ring> = groups.iter().map(|_| Ring::new(RING_BYTES)).collect();
    let mut held = Held::new();
    let mut raw = vec![0u8; BINS * FRAMES * 2];
    lock(&shared.levels).clear();
    while !stop.load(Ordering::Relaxed) {
        let started = Instant::now();
        loop {
            let wait = if groups.is_empty() { Duration::from_millis(250) } else { Duration::ZERO };
            match rx.recv_timeout(wait) {
                Ok(cmd) => handle(cmd, radio, roster, &groups, &rings, &mut held)?,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
        for (group, ring) in groups.iter().zip(&mut rings) {
            let spec = spectrum(radio, group.center, &mut raw)?;
            ring.push(&raw);
            let rate = radio.sample_rate();
            let mut levels = lock(&shared.levels);
            for &i in &group.members {
                if let Some(mic) = roster.get(i) {
                    let r = mics::measure(&spec, rate, group.center, mic.hz);
                    levels.insert(mic.id.clone(), Level { dbfs: r.dbfs, floor: r.floor, at: Instant::now() });
                }
            }
        }
        if let Some(rest) = CYCLE.checked_sub(started.elapsed()) {
            if !groups.is_empty() {
                std::thread::sleep(rest);
            }
        }
    }
    Ok(())
}

/// What was held for each mic that went quiet: at most one ring's worth for each mic on the roster.
type Held = BTreeMap<String, Vec<u8>>;

/// The mic's group and the ring that keeps its samples.
fn ring_of<'a>(mic: &str, roster: &[Mic], groups: &'a [mics::Group], rings: &'a [Ring]) -> Option<(&'a mics::Group, &'a Ring)> {
    let index = roster.iter().position(|m| m.id == mic)?;
    groups.iter().zip(rings).find(|(g, _)| g.members.contains(&index))
}

fn handle(cmd: Cmd, radio: &mut Dev, roster: &[Mic], groups: &[mics::Group], rings: &[Ring], held: &mut Held) -> Result<(), String> {
    match cmd {
        Cmd::Hold { mic } => {
            if let Some((_, ring)) = ring_of(&mic, roster, groups, rings) {
                held.insert(mic, ring.snapshot());
            }
            Ok(())
        }
        Cmd::Sweep { start, stop, reply } => {
            let done = sweep::run(radio, start, stop, SWEEP_BINS, SWEEP_FRAMES);
            let failed = done.as_ref().err().cloned();
            let _ = reply.send(done);
            failed.map_or(Ok(()), Err)
        }
        Cmd::AutoGain { around, reply } => {
            let done = auto_gain(radio, &around);
            let failed = done.as_ref().err().cloned();
            let _ = reply.send(done);
            failed.map_or(Ok(()), Err)
        }
        Cmd::Clip { mic, reply } => {
            let before = held.remove(&mic);
            let done = match ring_of(&mic, roster, groups, rings) {
                Some((group, ring)) => clip(radio, group.center, before.unwrap_or_else(|| ring.snapshot())),
                None => Err("That mic is not being read.".to_owned()),
            };
            let failed = done.as_ref().err().cloned();
            let _ = reply.send(done);
            failed.map_or(Ok(()), Err)
        }
    }
}

fn clip(radio: &mut Dev, center: u32, mut iq: Vec<u8>) -> Result<Clip, String> {
    let before = iq.len();
    radio.tune(center)?;
    radio.flush()?;
    let mut after = vec![0u8; CLIP_AFTER_BYTES];
    fill(radio, &mut after)?;
    iq.extend_from_slice(&after);
    Ok(Clip { center,rate: radio.sample_rate(), iq, before })
}

/// The highest gain whose strongest bin at every tune (leaving out the tuner's own spike at the centre) stays
/// `HEADROOM_DB` under full scale. If even the lowest gain is over that, the lowest is used.
fn auto_gain(radio: &mut Dev, around: &[u32]) -> Result<i32, String> {
    let mut gains = radio.0.gains();
    gains.sort_unstable();
    let rate = radio.sample_rate();
    let mut raw = vec![0u8; BINS * FRAMES * 2];
    // Down from the top, never back up: each tune only has to bring down what the ones before it allowed, so a long
    // roster takes little longer than one mic.
    let mut best = gains.pop().ok_or("The tuner lists no gains.")?;
    radio.0.set_gain(true, best)?;
    let (lo, hi) = (dsp::bin_for(-mics::MIN_OFFSET_HZ, rate, BINS), dsp::bin_for(mics::MIN_OFFSET_HZ, rate, BINS));
    for &center in around {
        // One reading can miss a carrier that is there, so a gain passes a tune only on `GAIN_READINGS` in a row.
        let mut passed = 0;
        while passed < GAIN_READINGS {
            let spec = spectrum(radio, center, &mut raw)?;
            let strongest = spec.iter().enumerate().filter(|(i, _)| !(*i <= hi || *i >= lo)).map(|(_, v)| *v).fold(f32::MIN, f32::max);
            if strongest <= -HEADROOM_DB {
                passed += 1;
                continue;
            }
            let Some(lower) = gains.pop() else { break };
            best = lower;
            passed = 0;
            radio.0.set_gain(true, best)?;
        }
    }
    radio.0.set_gain(true, best)?;
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ring_keeps_the_newest_bytes_in_order_without_growing() {
        let mut r = Ring::new(8);
        r.push(&[1, 2, 3, 4]);
        assert_eq!(r.snapshot(), vec![1, 2, 3, 4]);
        r.push(&[5, 6, 7, 8, 9, 10]);
        assert_eq!(r.snapshot(), vec![3, 4, 5, 6, 7, 8, 9, 10]);
        assert_eq!(r.buf.len(), 8);
        r.push(&(0..20).collect::<Vec<u8>>());
        assert_eq!(r.snapshot(), vec![12, 13, 14, 15, 16, 17, 18, 19]);
    }

    #[test]
    fn a_snapshot_starts_on_an_even_byte() {
        let mut r = Ring::new(7);
        r.push(&[1, 2, 3, 4, 5, 6, 7, 8]);
        let s = r.snapshot();
        assert_eq!(s.len() % 2, 0);
        assert_eq!(s, vec![3, 4, 5, 6, 7, 8]);
    }
}

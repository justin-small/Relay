//! The remote intercom's mixer: its own audio engine, with no sound device (#605, `mixbus.py`). Each audio track in a channel's room is an input lane,
//! fed with [`MixBus::push`]; each channel's mix is an output, drained with [`MixBus::pull`] on the Cloudflare track's 20 ms clock. Main-bus audio reaches a
//! channel through a [`Link`] from the main engine's lane into this one. The engine has 32 lanes in all: a track or feed past that is left out.
//!
//! A remote phone that talks has an output of its own too (mix-minus, #1141): every lane of the channels it hears except its own microphone's.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use relay_bus::config::{input_id, Cell, ChannelSel, Config, LaneSpec, OutputSpec};
use relay_bus::engine::Engine;
use relay_bus::fake::FakeBackend;
use relay_bus::{Link, LinkStatus, Status};

pub const RATE: u32 = 48_000;
/// 20 ms, what Opus works in.
pub const FRAME: usize = RATE as usize / 50;
pub const LANES: usize = 32;
/// Each mix is held about 60 ms deep: at 40 ms a real LiveKit room underran constantly.
pub const LATENCY_MS: u32 = 120;
/// Talking remote phones with a return of their own. An engine lane feeds at most 16 outputs: its channel's, these, and room for ones still ramping down.
pub const MAX_PHONES: usize = 12;
const FULL: f32 = 32768.0;

pub fn out_id(channel: i64) -> String {
    format!("ch{channel}")
}

/// The output (and Cloudflare track) of the phone on connection `conn`. The connection, not the device: a phone that reconnects must not lose its new
/// return when the old connection is cleared up.
pub fn phone_id(conn: u64) -> String {
    format!("ph{conn}")
}

/// What one feeder reuses from pull to pull: its output id and buffers.
pub struct Mix {
    out: String,
    scratch: Vec<f32>,
    samples: Vec<i16>,
}

impl Mix {
    pub fn new(channel: i64) -> Self {
        Self::of(out_id(channel))
    }

    pub fn phone(conn: u64) -> Self {
        Self::of(phone_id(conn))
    }

    fn of(out: String) -> Self {
        Self { out, scratch: vec![0.0; FRAME], samples: vec![0; FRAME] }
    }
}

/// A room track (`track`) or a main-bus feed (`feed`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Track,
    Feed,
}

impl Kind {
    fn source(self) -> &'static str {
        match self {
            Kind::Track => "track",
            Kind::Feed => "feed",
        }
    }
}

/// Who publishes a room track: its key is `channel/identity/track`.
fn publisher(key: &str) -> Option<&str> {
    key.split('/').nth(1)
}

struct Lane {
    lane: usize,
    channel: i64,
    gain_db: f32,
    link: Option<Link>,
}

/// One talking phone's return: the device (whose microphone is left out) and the channels it hears.
struct PhoneMix {
    device: i64,
    channels: BTreeSet<i64>,
}

#[derive(Default)]
struct Inner {
    channels: BTreeSet<i64>,
    lanes: BTreeMap<(Kind, String), Lane>,
    /// By connection.
    phones: BTreeMap<u64, PhoneMix>,
    /// device -> the identity its microphone is published under, while it is.
    own: BTreeMap<i64, String>,
}

impl Inner {
    fn free_lane(&self) -> Option<usize> {
        let used: BTreeSet<usize> = self.lanes.values().map(|l| l.lane).collect();
        (1..=LANES).find(|n| !used.contains(n))
    }
}

pub struct MixBus {
    engine: Arc<Engine>,
    inner: Mutex<Inner>,
}

impl Default for MixBus {
    fn default() -> Self {
        Self { engine: Arc::new(Engine::new(FakeBackend::new())), inner: Mutex::default() }
    }
}

impl MixBus {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `false` when the engine refused the setting.
    fn apply(&self, inner: &Inner) -> bool {
        let mut config = Config { enabled: true, ..Config::default() };
        for ((kind, key), l) in &inner.lanes {
            config.lanes.push(LaneSpec { lane: l.lane, name: key.clone(), source: kind.source().to_owned(), device: Some(key.clone()), channel: ChannelSel::Index(0) });
            config.matrix.push(Cell { lane: l.lane, out: out_id(l.channel), ch: 1, gain_db: l.gain_db });
        }
        let output = |id: String, name: String| OutputSpec { id, name, output: "mix".to_owned(), device: None, channels: 1, latency_ms: LATENCY_MS };
        for c in &inner.channels {
            config.outputs.push(output(out_id(*c), format!("Channel {c}")));
        }
        for (conn, phone) in &inner.phones {
            let out = phone_id(*conn);
            let own = inner.own.get(&phone.device).map(String::as_str);
            for ((kind, key), l) in &inner.lanes {
                let mine = *kind == Kind::Track && own.is_some() && publisher(key) == own;
                if !mine && phone.channels.contains(&l.channel) {
                    config.matrix.push(Cell { lane: l.lane, out: out.clone(), ch: 1, gain_db: l.gain_db });
                }
            }
            config.outputs.push(output(out, format!("Phone {}", phone.device)));
        }
        let applied = self.engine.apply(&config);
        if let Err(e) = &applied {
            tracing::warn!("intercom_remote: the mixer refused its setting: {e}");
        }
        applied.is_ok()
    }

    /// Make (or change) the return of the phone on `conn`: `channels` without `device`'s own microphone. `false` when [`MAX_PHONES`] already have one,
    /// or the engine refused it.
    pub fn open_phone(&self, conn: u64, device: i64, channels: &[i64]) -> bool {
        let mut inner = self.lock();
        if !inner.phones.contains_key(&conn) && inner.phones.len() >= MAX_PHONES {
            return false;
        }
        inner.phones.insert(conn, PhoneMix { device, channels: channels.iter().copied().collect() });
        self.apply(&inner)
    }

    pub fn close_phone(&self, conn: u64) {
        let mut inner = self.lock();
        if inner.phones.remove(&conn).is_some() {
            self.apply(&inner);
        }
    }

    /// `device`'s microphone is about to be published as `identity`: its return leaves that out.
    pub fn set_own(&self, device: i64, identity: &str) {
        let mut inner = self.lock();
        if inner.own.get(&device).is_none_or(|have| have != identity) {
            inner.own.insert(device, identity.to_owned());
            if inner.phones.values().any(|p| p.device == device) {
                self.apply(&inner);
            }
        }
    }

    /// `device`'s microphone has left every room. Its tracks go now, not when the room says so, or the tail of them would reach its own return.
    pub fn forget_own(&self, device: i64) {
        let mut inner = self.lock();
        let Some(identity) = inner.own.remove(&device) else { return };
        inner.lanes.retain(|(kind, key), _| *kind != Kind::Track || publisher(key) != Some(identity.as_str()));
        self.apply(&inner);
    }

    /// Every lane is taken: the next track or feed is left out.
    pub fn full(&self) -> bool {
        self.lock().free_lane().is_none()
    }

    pub fn open_channel(&self, channel: i64) {
        let mut inner = self.lock();
        if inner.channels.insert(channel) {
            self.apply(&inner);
        }
    }

    pub fn close_channel(&self, channel: i64) {
        let mut inner = self.lock();
        if !inner.channels.remove(&channel) {
            return;
        }
        inner.lanes.retain(|_, l| l.channel != channel); // dropping a feed stops its link
        self.apply(&inner);
    }

    /// The channel's next 20 ms, 48 kHz mono: silence when nothing is playing.
    pub fn pull(&self, channel: i64) -> Vec<i16> {
        let mut mix = Mix::new(channel);
        self.pull_into(&mut mix);
        mix.samples
    }

    /// [`MixBus::pull`] into the buffers `mix` keeps, for a feeder that asks fifty times a second.
    pub fn pull_into<'a>(&self, mix: &'a mut Mix) -> &'a [i16] {
        mix.scratch.fill(0.0);
        if self.engine.pull_into(&mix.out, &mut mix.scratch).is_err() {
            mix.samples.fill(0); // the channel was closed while its track was still asking
        } else {
            for (sample, s) in mix.samples.iter_mut().zip(&mix.scratch) {
                *sample = (s * FULL).clamp(-FULL, FULL - 1.0) as i16;
            }
        }
        &mix.samples
    }

    /// Make `key` (one room track) an input of the channel's mix. `false` when the channel is not open or the engine has no lane left.
    pub fn add_track(&self, channel: i64, key: &str) -> bool {
        let mut inner = self.lock();
        if !inner.channels.contains(&channel) {
            return false;
        }
        let name = (Kind::Track, key.to_owned());
        if inner.lanes.contains_key(&name) {
            return true;
        }
        let Some(lane) = inner.free_lane() else {
            tracing::warn!("intercom_remote: all {LANES} mixer lanes are in use; a track is left out of channel {channel}");
            return false;
        };
        inner.lanes.insert(name, Lane { lane, channel, gain_db: 0.0, link: None });
        self.apply(&inner);
        true
    }

    /// One frame of a track, 48 kHz mono. A track that is gone is ignored.
    pub fn push(&self, key: &str, samples: &[i16]) {
        let input = input_id(Kind::Track.source(), &Some(key.to_owned()));
        let mut pcm = [0.0f32; FRAME];
        for part in samples.chunks(FRAME) {
            for (p, s) in pcm.iter_mut().zip(part) {
                *p = f32::from(*s) / FULL;
            }
            // Refused when the track was dropped between the frame arriving and now.
            self.engine.push(&input, pcm.get(..part.len()).unwrap_or_default(), 1, RATE).ok();
        }
    }

    pub fn drop_track(&self, key: &str) {
        let mut inner = self.lock();
        if inner.lanes.remove(&(Kind::Track, key.to_owned())).is_some() {
            self.apply(&inner);
        }
    }

    /// Carry lane `lane` of the engine `source` (the main bus's) into the channel's mix at `gain_db`. The audio goes engine to engine.
    pub fn add_feed(&self, channel: i64, source: &Arc<Engine>, lane: usize, gain_db: f32) -> bool {
        let mut inner = self.lock();
        if !inner.channels.contains(&channel) {
            return false;
        }
        let key = format!("{channel}/{lane}");
        let name = (Kind::Feed, key.clone());
        if let Some(have) = inner.lanes.get_mut(&name) {
            have.gain_db = gain_db; // a new gain, same link
            self.apply(&inner);
            return true;
        }
        let Some(mine) = inner.free_lane() else {
            tracing::warn!("intercom_remote: all {LANES} mixer lanes are in use; main lane {lane} is left out of channel {channel}");
            return false;
        };
        inner.lanes.insert(name.clone(), Lane { lane: mine, channel, gain_db, link: None });
        self.apply(&inner); // the input must exist before the link starts carrying audio to it
        match Link::start(Arc::clone(source), lane, Arc::clone(&self.engine), &input_id(Kind::Feed.source(), &Some(key))) {
            Ok(link) => {
                if let Some(have) = inner.lanes.get_mut(&name) {
                    have.link = Some(link);
                }
                true
            }
            Err(e) => {
                tracing::warn!("intercom_remote: main lane {lane} could not be linked: {e}");
                inner.lanes.remove(&name);
                self.apply(&inner);
                false
            }
        }
    }

    pub fn drop_feed(&self, channel: i64, lane: usize) {
        let mut inner = self.lock();
        if inner.lanes.remove(&(Kind::Feed, format!("{channel}/{lane}"))).is_some() {
            self.apply(&inner);
        }
    }

    /// The frames a feed carried, refused and dropped; `None` when there is no such feed.
    pub fn feed_status(&self, channel: i64, lane: usize) -> Option<LinkStatus> {
        self.lock().lanes.get(&(Kind::Feed, format!("{channel}/{lane}"))).and_then(|l| l.link.as_ref().map(Link::status))
    }

    pub fn status(&self) -> Status {
        self.engine.status()
    }

    pub fn close(&self) {
        let mut inner = self.lock();
        inner.lanes.clear();
        inner.channels.clear();
        inner.phones.clear();
        inner.own.clear();
        self.engine.shutdown();
    }
}

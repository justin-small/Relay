//! The bridge between the local rooms and Cloudflare Realtime (`bridge.py`, #277): whether the link is up, when to try again, which tracks a phone may
//! pull, and what happens to remote phones when the internet goes. The audio itself is [`Media`]'s job. Only outbound connections: losing the internet,
//! or switching the module off, never touches local audio.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use relay_core::future::BoxFuture;
use relay_core::remote::CloudFailure;
use serde_json::{json, Value};

use crate::cloud;
use crate::media::Media;
use crate::mixbus::phone_id;

/// Seconds to wait after each failure in a row, then every 30 s.
const BACKOFF_S: [u64; 6] = [1, 2, 4, 8, 16, 30];
pub const WATCH_EVERY: Duration = Duration::from_secs(10);
/// Consecutive failed checks before the link counts as lost.
const LOST_AFTER_FAILS: u32 = 2;

/// Seconds to wait after the `attempt`th failure in a row (0 is the first).
pub fn backoff(attempt: u32) -> u64 {
    BACKOFF_S[usize::try_from(attempt).unwrap_or(usize::MAX).min(BACKOFF_S.len() - 1)]
}

/// The Cloudflare track a channel's mix is pushed under. A phone pulls only these, named by Relay, never by itself.
pub fn track_name(channel: i64) -> String {
    format!("ch{channel}")
}

pub fn mic_name(device: i64) -> String {
    format!("mic{device}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    Connecting,
    Connected,
    Reconnecting,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Off => "off",
            State::Connecting => "connecting",
            State::Connected => "connected",
            State::Reconnecting => "reconnecting",
        }
    }
}

/// What the bridge asks of the rest of the module.
pub trait Outside: Send + Sync + 'static {
    /// Open (and give back) the bridge's own session, to see that Relay's cloud and Cloudflare answer.
    fn probe(&self) -> BoxFuture<'_, Result<String, CloudFailure>>;
    fn drop_probe<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()>;
    fn reachable(&self) -> BoxFuture<'_, bool>;
    /// The link went: every remote phone is told and disconnected.
    fn lost(&self);
    /// A channel's mix started: add its main-bus feeds.
    fn listening(&self, channel: i64);
    fn state_changed(&self, state: State);
}

pub struct Bridge {
    media: Arc<dyn Media>,
    outside: Arc<dyn Outside>,
    state: Mutex<(State, String)>,
    /// channel -> remote phones listening to it. Each channel has a lock of its own, which also keeps its mix from being
    /// started twice: starting one takes seconds, and phones on other channels do not wait for it.
    listening: Mutex<BTreeMap<i64, Channel>>,
    /// The channels with a phone on them.
    heard: Mutex<BTreeSet<i64>>,
    /// Times the link came back, for the live page.
    restarts: AtomicU32,
    session: Mutex<String>,
}

/// How many phones hear one channel.
type Channel = Arc<tokio::sync::Mutex<u32>>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Bridge {
    pub fn new(media: Arc<dyn Media>, outside: Arc<dyn Outside>) -> Arc<Self> {
        Arc::new(Self {
            media,
            outside,
            state: Mutex::new((State::Off, String::new())),
            listening: Mutex::default(),
            heard: Mutex::default(),
            restarts: AtomicU32::new(0),
            session: Mutex::default(),
        })
    }

    pub fn media(&self) -> &Arc<dyn Media> {
        &self.media
    }

    pub fn state(&self) -> (State, String) {
        lock(&self.state).clone()
    }

    pub fn connected(&self) -> bool {
        lock(&self.state).0 == State::Connected
    }

    /// The channels a remote phone listens to now.
    pub fn heard(&self) -> Vec<i64> {
        lock(&self.heard).iter().copied().collect()
    }

    fn channel(&self, channel: i64) -> Channel {
        let mut all = lock(&self.listening);
        all.retain(|c, held| *c == channel || Arc::strong_count(held) > 1 || held.try_lock().is_ok_and(|n| *n > 0));
        Arc::clone(all.entry(channel).or_default())
    }

    pub fn view(&self, phones: usize) -> Value {
        let (state, detail) = self.state();
        json!({"state": state.as_str(), "detail": detail, "restarts": self.restarts.load(Ordering::SeqCst), "remote_phones": phones})
    }

    fn set(&self, state: State, detail: &str) {
        let changed = {
            let mut now = lock(&self.state);
            let changed = now.0 != state;
            *now = (state, detail.to_owned());
            changed
        };
        if changed {
            self.outside.state_changed(state);
        }
    }

    async fn connect(&self) -> Result<(), CloudFailure> {
        let session = self.outside.probe().await?;
        *lock(&self.session) = session;
        self.media.open().await;
        // Phones that were listening before the link dropped.
        for channel in self.heard() {
            let held = self.channel(channel);
            let phones = held.lock().await;
            if *phones > 0 {
                self.media.listen(channel, &track_name(channel)).await?;
                self.outside.listening(channel);
            }
        }
        Ok(())
    }

    async fn teardown(&self) {
        let session = std::mem::take(&mut *lock(&self.session));
        self.media.close().await;
        if !session.is_empty() {
            self.outside.drop_probe(&session).await;
        }
    }

    /// Keep the link up until the task is aborted; then call [`Bridge::end`].
    pub async fn run(self: Arc<Self>) {
        let mut attempt = 0u32;
        self.set(State::Connecting, "Connecting to Cloudflare");
        loop {
            if let Err(e) = self.connect().await { self.set(State::Reconnecting, &e.text) } else {
                if attempt > 0 {
                    self.restarts.fetch_add(1, Ordering::SeqCst);
                }
                attempt = 0;
                self.set(State::Connected, "Connected to Cloudflare");
                self.watch().await;
                self.set(State::Reconnecting, "Lost the link to Cloudflare. Trying again.");
                self.outside.lost();
            }
            self.teardown().await;
            tokio::time::sleep(Duration::from_secs(backoff(attempt))).await;
            attempt = attempt.saturating_add(1);
            self.set(State::Connecting, "Connecting to Cloudflare");
        }
    }

    /// Returns when the link is lost: Cloudflare unreachable, or the audio side died.
    async fn watch(&self) {
        let mut fails = 0;
        loop {
            tokio::time::sleep(WATCH_EVERY).await;
            let ok = self.outside.reachable().await && self.media.alive();
            fails = if ok { 0 } else { fails + 1 };
            if fails >= LOST_AFTER_FAILS {
                return;
            }
        }
    }

    /// After the run task is aborted: give everything back.
    pub async fn end(&self) {
        self.teardown().await;
        lock(&self.listening).clear();
        lock(&self.heard).clear();
        self.set(State::Off, "");
    }

    /// The Cloudflare tracks a phone listening to `channels` is told to pull. Starts each channel's mix.
    pub async fn pull_tracks(&self, channels: &[i64]) -> Result<Vec<Value>, CloudFailure> {
        if !self.connected() {
            return Err(cloud::unexpected());
        }
        let mut out = Vec::new();
        for (done, channel) in channels.iter().enumerate() {
            let held = self.channel(*channel);
            let mut phones = held.lock().await;
            if *phones == 0 {
                if let Err(e) = self.media.listen(*channel, &track_name(*channel)).await {
                    drop(phones);
                    // The phone holds none of them: what this call counted is given back.
                    self.release(&channels[..done]).await;
                    return Err(e);
                }
                self.outside.listening(*channel);
                lock(&self.heard).insert(*channel);
            }
            *phones += 1;
            out.push(self.remote_track(&track_name(*channel)));
        }
        Ok(out)
    }

    /// The track a talking phone pulls in place of the channels': `channels` without its own microphone. `None` when too many phones already have
    /// one. The channels must be held already ([`Bridge::pull_tracks`]).
    pub async fn pull_own(&self, conn: u64, device: i64, channels: &[i64]) -> Result<Option<Value>, CloudFailure> {
        let name = phone_id(conn);
        Ok(self.media.listen_phone(conn, device, channels, &name).await?.then(|| self.remote_track(&name)))
    }

    fn remote_track(&self, name: &str) -> Value {
        let session = Some(self.media.session()).filter(|s| !s.is_empty()).unwrap_or_else(|| lock(&self.session).clone());
        json!({"location": "remote", "trackName": name, "sessionId": session})
    }

    /// A phone stopped listening to `channels`; a mix nobody hears any more stops.
    pub async fn release(&self, channels: &[i64]) {
        for channel in channels {
            let held = self.channel(*channel);
            let mut phones = held.lock().await;
            *phones = phones.saturating_sub(1);
            if *phones == 0 {
                lock(&self.heard).remove(channel);
                self.media.unlisten(*channel).await;
            }
        }
    }
}

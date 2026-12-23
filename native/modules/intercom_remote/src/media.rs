//! The audio side of the bridge (#277, `media.py`): the LiveKit SDK on both sides of it, in its one `libwebrtc`.
//!
//! Listening: for each channel a remote phone hears, a hidden participant joins the channel's room (subscribe only, under an identity the talk arbiter
//! ignores), hands every audio track in it to the mixer, and the mix goes to Cloudflare as the track `ch<id>`, which phones pull. Talking: a remote
//! phone's microphone is pulled from the phone's Cloudflare session and published into the room under that phone's own identity, so the arbiter arms,
//! unmutes and mutes it exactly as for a local phone. A remote talker would hear themselves in the channel mixes, so it pulls a track of its own instead,
//! `ph<conn>`: the channels it hears without its microphone (#1141).
//!
//! Two Cloudflare connections: the mixes go out on one, where the bridge makes every offer, and the microphones come in on the other, where Cloudflare
//! makes every offer. On one connection the bridge's offers renumber its Opus payload type while Cloudflare forwards a phone's microphone as the phone
//! sent it, and every microphone packet was dropped. TURN is used relay-only when it is offered: on some networks a direct pair answers ICE and never
//! completes DTLS.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::StreamExt;
use livekit::options::TrackPublishOptions;
use livekit::prelude::{LocalAudioTrack, LocalTrack, RemoteTrack, Room, RoomEvent, RoomOptions, TrackSource};
use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_source::{AudioSourceOptions, RtcAudioSource};
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::webrtc::audio_track::RtcAudioTrack;
use livekit::webrtc::media_stream_track::MediaStreamTrack;
use livekit::webrtc::peer_connection::{AnswerOptions, OfferOptions, PeerConnection, PeerConnectionState};
use livekit::webrtc::peer_connection_factory::native::PeerConnectionFactoryExt;
use livekit::webrtc::peer_connection_factory::{IceServer, IceTransportsType, PeerConnectionFactory, RtcConfiguration};
use livekit::webrtc::rtp_transceiver::{RtpTransceiverDirection, RtpTransceiverInit};
use livekit::webrtc::session_description::{SdpType, SessionDescription};
use livekit::webrtc::stats::RtcStats;
use relay_core::future::BoxFuture;
use tokio::sync::mpsc::UnboundedReceiver;
use relay_core::remote::{CloudFailure, IntercomCap, INTERCOM};
use relay_core::Host;
use serde_json::{json, Value};
use tokio::task::JoinHandle;

use crate::cloud::{self, Realtime};
use crate::mixbus::{Mix, MixBus, FRAME, RATE};

/// Waiting for the bridge's own connection to Cloudflare: 10 s.
const CONNECT_TRIES: u32 = 50;
/// Waiting for a new track to start sending: 3 s.
const FLOW_TRIES: u32 = 15;
/// Waiting for the arbiter to arm a remote talker (it hears from LiveKit's webhook): 5 s.
const ARM_TRIES: u32 = 25;
const PUBLISH_TRIES: u32 = 15;
const TICK: Duration = Duration::from_millis(200);
/// Waiting to join a room on this computer.
const JOIN_WAIT: Duration = Duration::from_secs(10);
/// What the source holds before it makes the feeder wait.
const SOURCE_QUEUE_MS: u32 = 100;

const NO_CONNECTION: &str = "The audio bridge could not connect to Cloudflare.";

/// What the bridge needs from the audio side. [`LiveMedia`] is it; the tests use a fake.
pub trait Media: Send + Sync + 'static {
    fn open(&self) -> BoxFuture<'_, ()>;
    fn close(&self) -> BoxFuture<'_, ()>;
    fn alive(&self) -> bool;
    /// The Cloudflare session the channel mixes live in: phones pull them from here. "" before the first mix.
    fn session(&self) -> String;
    fn listen<'a>(&'a self, channel: i64, name: &'a str) -> BoxFuture<'a, Result<(), CloudFailure>>;
    fn unlisten(&self, channel: i64) -> BoxFuture<'_, ()>;
    fn talk<'a>(&'a self, channel: i64, user: i64, device: i64, cf_session: &'a str, name: &'a str) -> BoxFuture<'a, Result<(), CloudFailure>>;
    fn untalk(&self, channel: i64, device: i64) -> BoxFuture<'_, ()>;
    /// Push the talking phone's own return as `name`. `false` when no more phones can have one.
    fn listen_phone<'a>(&'a self, conn: u64, device: i64, channels: &'a [i64], name: &'a str) -> BoxFuture<'a, Result<bool, CloudFailure>>;
    fn unlisten_phone(&self, conn: u64) -> BoxFuture<'_, ()>;
    /// The mixer, once there is one.
    fn mix(&self) -> Option<Arc<MixBus>>;
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn broke(what: &str) -> CloudFailure {
    tracing::warn!("intercom_remote: {what}");
    cloud::unexpected()
}

fn source() -> NativeAudioSource {
    let plain = AudioSourceOptions { echo_cancellation: false, noise_suppression: false, auto_gain_control: false };
    NativeAudioSource::new(plain, RATE, 1, SOURCE_QUEUE_MS)
}

fn frame(samples: &[i16]) -> AudioFrame<'_> {
    AudioFrame { data: samples.into(), sample_rate: RATE, num_channels: 1, samples_per_channel: u32::try_from(samples.len()).unwrap_or(0) }
}

/// The ICE setting for what Relay's cloud offered: relay-only whenever a TURN server (one with a user name) is among them.
pub fn ice_config(servers: &Value) -> RtcConfiguration {
    let list: Vec<IceServer> = servers
        .as_array()
        .map_or_default(Vec::as_slice)
        .iter()
        .map(|s| IceServer {
            urls: s["urls"].as_array().map_or_default(|u| u.iter().filter_map(|u| u.as_str().map(str::to_owned)).collect()),
            username: s["username"].as_str().unwrap_or("").to_owned(),
            password: s["credential"].as_str().unwrap_or("").to_owned(),
        })
        .collect();
    let mut config = RtcConfiguration::default();
    if list.iter().any(|s| !s.username.is_empty()) {
        config.ice_transport_type = IceTransportsType::Relay;
    }
    config.ice_servers = list;
    config
}

/// One Cloudflare session and the bridge's connection to it, made when first needed: Cloudflare drops a session that nothing connects to within a few
/// seconds, so one opened at start and used minutes later is refused.
#[derive(Default)]
struct Link {
    /// One offer and answer on this connection at a time: the lock is that.
    conn: tokio::sync::Mutex<Option<(PeerConnection, String)>>,
    session: Mutex<String>,
    failed: Arc<AtomicBool>,
}

impl Link {
    async fn ensure(&self, factory: &PeerConnectionFactory, realtime: &Realtime, conn: &mut Option<(PeerConnection, String)>) -> Result<(PeerConnection, String), CloudFailure> {
        if let Some((pc, session)) = conn {
            return Ok((pc.clone(), session.clone()));
        }
        let session = realtime.open_session().await?;
        let config = ice_config(&realtime.ice_servers().await);
        let relay = config.ice_transport_type == IceTransportsType::Relay;
        tracing::info!("intercom_remote: the bridge connects to Cloudflare{}", if relay { " through TURN" } else { "" });
        let pc = factory.create_peer_connection(config).map_err(|e| broke(&format!("no connection could be made: {}", e.message)))?;
        self.failed.store(false, Ordering::SeqCst);
        let failed = Arc::clone(&self.failed);
        pc.on_connection_state_change(Some(Box::new(move |state| {
            if matches!(state, PeerConnectionState::Failed | PeerConnectionState::Closed) {
                failed.store(true, Ordering::SeqCst);
            }
        })));
        lock(&self.session).clone_from(&session);
        *conn = Some((pc.clone(), session.clone()));
        Ok((pc, session))
    }

    /// Give the connection back, unless `idle` says (with the connection held, so nothing is being added to it) that it is in use.
    async fn reset(&self, realtime: &Realtime, idle: impl FnOnce() -> bool + Send) {
        let taken = {
            let mut conn = self.conn.lock().await;
            if !idle() {
                return;
            }
            lock(&self.session).clear();
            self.failed.store(false, Ordering::SeqCst);
            conn.take()
        };
        if let Some((pc, session)) = taken {
            pc.on_connection_state_change(None);
            pc.close();
            realtime.close_session(&session).await.ok();
        }
    }

    async fn close_track(&self, realtime: &Realtime, mid: &str) {
        // Not while an offer is being made on the same connection.
        let _conn = self.conn.lock().await;
        let session = lock(&self.session).clone();
        if !mid.is_empty() && !session.is_empty() {
            realtime.tracks_close(&session, &[mid]).await.ok();
        }
    }
}

/// One channel's mix: the room it is heard from, and the track pushed to Cloudflare.
struct Listen {
    room: Arc<Room>,
    gone: Arc<AtomicBool>,
    events: JoinHandle<()>,
    feeder: JoinHandle<()>,
    mid: String,
}

/// A talking phone's own return, as pushed to Cloudflare.
struct Own {
    feeder: JoinHandle<()>,
    mid: String,
}

/// One remote phone's microphone, pulled from Cloudflare and fanned out to every room it may talk in.
struct Mic {
    mid: String,
    track: RtcAudioTrack,
    sources: Arc<Mutex<HashMap<i64, NativeAudioSource>>>,
    rooms: HashMap<i64, Publisher>,
    pump: Option<JoinHandle<()>>,
}

/// A room a microphone is published into, and the task that watches it.
struct Publisher {
    room: Room,
    watch: JoinHandle<()>,
}

impl Publisher {
    /// Leaving on purpose: the watcher goes first, so that this is not taken for a loss.
    async fn close(self) {
        self.watch.abort();
        self.room.close().await.ok();
    }
}

/// Set `gone` when a room a microphone is published into disconnects, so that [`Media::alive`] says so and the bridge is built again.
pub fn watch_publisher(mut events: UnboundedReceiver<RoomEvent>, gone: Arc<AtomicBool>) -> JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            if matches!(event, RoomEvent::Disconnected { .. }) {
                gone.store(true, Ordering::SeqCst);
                break;
            }
        }
    })
}

/// One remote phone's microphone, or none yet.
type Slot = Arc<tokio::sync::Mutex<Option<Mic>>>;

pub struct LiveMedia {
    host: Host,
    realtime: Arc<Realtime>,
    factory: PeerConnectionFactory,
    out: Link,
    into: Link,
    listens: Mutex<HashMap<i64, Listen>>,
    /// Talking phones' returns, by connection. The mixer bounds how many.
    phones: Mutex<HashMap<u64, Own>>,
    /// Mixes being started, not yet in `listens` or `phones`.
    starting: AtomicUsize,
    /// A lock for each phone: starting one's microphone takes seconds, and the others do not wait for it.
    mics: Mutex<HashMap<i64, Slot>>,
    /// Microphones held or being pulled.
    held: AtomicUsize,
    /// Kept beside `mics` so [`Media::alive`] need not wait for a talk that is starting.
    /// A microphone's audio ended, or a room it is published into disconnected.
    mics_dead: Arc<AtomicBool>,
    mix: Mutex<Option<Arc<MixBus>>>,
    closed: AtomicBool,
}

impl LiveMedia {
    pub fn new(host: Host, realtime: Arc<Realtime>) -> Arc<Self> {
        Arc::new(Self {
            host,
            realtime,
            factory: PeerConnectionFactory::default(),
            out: Link::default(),
            into: Link::default(),
            listens: Mutex::default(),
            phones: Mutex::default(),
            starting: AtomicUsize::new(0),
            mics: Mutex::default(),
            held: AtomicUsize::new(0),
            mics_dead: Arc::default(),
            mix: Mutex::default(),
            closed: AtomicBool::new(false),
        })
    }

    fn mixer(&self) -> Arc<MixBus> {
        Arc::clone(lock(&self.mix).get_or_insert_with(|| Arc::new(MixBus::default())))
    }

    /// Join the channel's room and hand every audio track in it to the mixer.
    async fn hear(&self, channel: i64) -> Result<Listen, CloudFailure> {
        let intercom = self.host.using::<IntercomCap>(INTERCOM).ok_or_else(|| broke("the intercom is off"))?;
        let joined = intercom.0.listener(channel).await.map_err(|e| broke(&e))?;
        let mix = self.mixer();
        mix.open_channel(channel);
        let connected = tokio::time::timeout(JOIN_WAIT, Room::connect(&joined.url, &joined.token, RoomOptions::default())).await;
        let Ok(Ok((room, mut events))) = connected else {
            mix.close_channel(channel);
            return Err(broke("the bridge could not join a room"));
        };
        let gone = Arc::new(AtomicBool::new(false));
        let (flag, heard) = (Arc::clone(&gone), Arc::clone(&mix));
        let events = tokio::spawn(async move {
            let mut readers: HashMap<String, JoinHandle<()>> = HashMap::new();
            // Dropping this task stops its readers.
            struct Stop(Vec<tokio::task::AbortHandle>);
            impl Drop for Stop {
                fn drop(&mut self) {
                    self.0.iter().for_each(tokio::task::AbortHandle::abort);
                }
            }
            let mut stop = Stop(Vec::new());
            while let Some(event) = events.recv().await {
                match event {
                    RoomEvent::TrackSubscribed { track: RemoteTrack::Audio(track), participant, .. } => {
                        let key = format!("{channel}/{}/{}", participant.identity().as_str(), track.sid().as_str());
                        if !heard.add_track(channel, &key) {
                            continue;
                        }
                        let (mix, name, audio) = (Arc::clone(&heard), key.clone(), track.rtc_track());
                        let reader = tokio::spawn(async move {
                            let mut stream = NativeAudioStream::new(audio, RATE.cast_signed(), 1);
                            while let Some(frame) = stream.next().await {
                                mix.push(&name, &frame.data);
                            }
                        });
                        stop.0.retain(|r| !r.is_finished());
                        stop.0.push(reader.abort_handle());
                        readers.insert(key, reader);
                    }
                    RoomEvent::TrackUnsubscribed { track: RemoteTrack::Audio(track), participant, .. } => {
                        let key = format!("{channel}/{}/{}", participant.identity().as_str(), track.sid().as_str());
                        if let Some(reader) = readers.remove(&key) {
                            reader.abort();
                        }
                        heard.drop_track(&key);
                    }
                    RoomEvent::Disconnected { .. } => break,
                    _ => {}
                }
            }
            flag.store(true, Ordering::SeqCst);
        });
        let feeder = tokio::spawn(async {});
        Ok(Listen { room: Arc::new(room), gone, events, feeder, mid: String::new() })
    }

    /// Offer a mix on the bridge's outgoing session, and keep it fed. Returns its mid.
    async fn push_mix(&self, mut buffers: Mix, name: &str) -> Result<(String, JoinHandle<()>), CloudFailure> {
        let mut conn = self.out.conn.lock().await;
        let (pc, session) = self.out.ensure(&self.factory, &self.realtime, &mut conn).await?;
        let feed = source();
        let track = self.factory.create_audio_track(name, feed.clone());
        let init = RtpTransceiverInit { direction: RtpTransceiverDirection::SendOnly, stream_ids: Vec::new(), send_encodings: Vec::new() };
        let transceiver = pc.add_transceiver(MediaStreamTrack::Audio(track), init).map_err(|e| broke(&format!("a track could not be added: {}", e.message)))?;
        // Real time, from the start: the pull below waits until audio is flowing.
        let mix = self.mixer();
        let feeder = tokio::spawn(async move {
            let mut every = tokio::time::interval(Duration::from_millis(20));
            loop {
                every.tick().await;
                let samples = mix.pull_into(&mut buffers);
                debug_assert_eq!(samples.len(), FRAME);
                if feed.capture_frame(&frame(samples)).await.is_err() {
                    return;
                }
            }
        });
        let stop = feeder.abort_handle();
        let offered = async {
            let offer = pc.create_offer(OfferOptions::default()).await.map_err(|e| broke(&format!("no offer: {}", e.message)))?;
            let sdp = offer.to_string();
            pc.set_local_description(offer).await.map_err(|e| broke(&format!("the offer was refused: {}", e.message)))?;
            let mid = transceiver.mid().ok_or_else(|| broke("the track has no mid"))?;
            let body = json!({"sessionDescription": {"type": "offer", "sdp": sdp}, "tracks": [{"location": "local", "trackName": name, "mid": mid}]});
            let out = self.realtime.tracks_new(&session, body).await?;
            let answer = out["sessionDescription"]["sdp"].as_str().ok_or_else(|| broke("Cloudflare sent no answer"))?;
            let answer = SessionDescription::parse(answer, SdpType::Answer).map_err(|_| broke("Cloudflare's answer could not be read"))?;
            pc.set_remote_description(answer).await.map_err(|e| broke(&format!("the answer was refused: {}", e.message)))?;
            // A phone can pull the mix only once Cloudflare has media flowing.
            let mut tries = 0;
            while pc.connection_state() != PeerConnectionState::Connected {
                tries += 1;
                if tries >= CONNECT_TRIES || matches!(pc.connection_state(), PeerConnectionState::Failed | PeerConnectionState::Closed) {
                    tracing::warn!("{NO_CONNECTION}");
                    return Err(broke("the connection to Cloudflare did not come up"));
                }
                tokio::time::sleep(TICK).await;
            }
            for _ in 0..FLOW_TRIES {
                let Ok(stats) = transceiver.sender().get_stats().await else { break };
                if stats.iter().any(|s| matches!(s, RtcStats::OutboundRtp(o) if o.sent.packets_sent > 0)) {
                    break;
                }
                tokio::time::sleep(TICK).await;
            }
            Ok(mid)
        }
        .await;
        match offered {
            Ok(mid) => Ok((mid, feeder)),
            Err(e) => {
                stop.abort();
                Err(e)
            }
        }
    }

    async fn stop_listen(&self, channel: i64) {
        let Some(entry) = lock(&self.listens).remove(&channel) else { return };
        entry.feeder.abort();
        entry.events.abort();
        if let Some(mix) = lock(&self.mix).clone() {
            mix.close_channel(channel);
        }
        entry.room.close().await.ok();
        self.out.close_track(&self.realtime, &entry.mid).await;
        self.reset_out().await;
    }

    async fn stop_phone(&self, conn: u64) {
        let Some(own) = lock(&self.phones).remove(&conn) else { return };
        own.feeder.abort();
        if let Some(mix) = lock(&self.mix).clone() {
            mix.close_phone(conn);
        }
        self.out.close_track(&self.realtime, &own.mid).await;
        self.reset_out().await;
    }

    /// With no mix left to send, the outgoing connection goes back.
    async fn reset_out(&self) {
        let idle = || lock(&self.listens).is_empty() && lock(&self.phones).is_empty() && self.starting.load(Ordering::SeqCst) == 0;
        self.out.reset(&self.realtime, idle).await;
    }

    /// Pull another session's track into the bridge's incoming session. Returns its mid and the track.
    async fn pull(&self, cf_session: &str, name: &str) -> Result<(String, RtcAudioTrack), CloudFailure> {
        let mut conn = self.into.conn.lock().await;
        // A factory of its own each time: a connection made from one that has already received audio gets the packets but
        // never hands out a frame, so a phone that connected its audio again was not heard.
        let (pc, session) = self.into.ensure(&PeerConnectionFactory::default(), &self.realtime, &mut conn).await?;
        let out = self.realtime.tracks_new(&session, json!({"tracks": [{"location": "remote", "trackName": name, "sessionId": cf_session}]})).await?;
        let mid = out["tracks"]
            .as_array()
            .and_then(|t| t.iter().find(|t| t["trackName"] == name))
            .and_then(|t| t["mid"].as_str())
            .filter(|m| !m.is_empty())
            .ok_or_else(|| broke("Cloudflare did not give the microphone's track"))?
            .to_owned();
        if let Some(sdp) = out["sessionDescription"]["sdp"].as_str() {
            let offer = SessionDescription::parse(sdp, SdpType::Offer).map_err(|_| broke("Cloudflare's offer could not be read"))?;
            pc.set_remote_description(offer).await.map_err(|e| broke(&format!("the offer was refused: {}", e.message)))?;
            let answer = pc.create_answer(AnswerOptions::default()).await.map_err(|e| broke(&format!("no answer: {}", e.message)))?;
            let sdp = answer.to_string();
            pc.set_local_description(answer).await.map_err(|e| broke(&format!("the answer was refused: {}", e.message)))?;
            self.realtime.renegotiate(&session, json!({"sessionDescription": {"type": "answer", "sdp": sdp}})).await?;
        }
        let track = pc.transceivers().into_iter().find(|t| t.mid().as_deref() == Some(mid.as_str())).and_then(|t| t.receiver().track());
        match track {
            Some(MediaStreamTrack::Audio(track)) => Ok((mid, track)),
            _ => Err(broke("the microphone's track did not arrive")),
        }
    }

    /// The participant that publishes into one room: joined, armed by the arbiter, publishing.
    async fn publisher(&self, channel: i64, user: i64, device: i64, name: &str) -> Result<(Publisher, NativeAudioSource), CloudFailure> {
        let intercom = self.host.using::<IntercomCap>(INTERCOM).ok_or_else(|| broke("the intercom is off"))?;
        let joined = intercom.0.talker(channel, user, device).await.map_err(|e| broke(&e))?;
        let connected = tokio::time::timeout(JOIN_WAIT, Room::connect(&joined.url, &joined.token, RoomOptions::default())).await;
        let Ok(Ok((room, events))) = connected else { return Err(broke("a talker could not join a room")) };
        // Before anything is published, so that the phone's own return never carries it.
        self.mixer().set_own(device, room.local_participant().identity().as_str());
        let feed = source();
        let local = LocalAudioTrack::create_audio_track(name, RtcAudioSource::Native(feed.clone()));
        // Publishing is off at join until the arbiter arms this participant. Asked before that, LiveKit leaves the request hanging for about 10 s.
        for _ in 0..ARM_TRIES {
            if room.local_participant().permission().is_none_or(|p| p.can_publish) {
                break;
            }
            tokio::time::sleep(TICK).await;
        }
        for attempt in 1..=PUBLISH_TRIES {
            let options = TrackPublishOptions { source: TrackSource::Microphone, ..TrackPublishOptions::default() };
            match room.local_participant().publish_track(LocalTrack::Audio(local.clone()), options).await {
                Ok(_) => return Ok((Publisher { watch: watch_publisher(events, Arc::clone(&self.mics_dead)), room }, feed)),
                Err(_) if attempt < PUBLISH_TRIES => tokio::time::sleep(TICK).await,
                Err(_) => break,
            }
        }
        room.close().await.ok();
        Err(broke("a talker was not allowed to publish"))
    }

    /// The phone's lock, made when it first talks. Locks nobody holds, with no microphone, are dropped on the way.
    fn slot(&self, device: i64) -> Slot {
        let mut all = lock(&self.mics);
        all.retain(|d, slot| *d == device || Arc::strong_count(slot) > 1 || slot.try_lock().is_ok_and(|m| m.is_some()));
        Arc::clone(all.entry(device).or_default())
    }

    async fn stop_mic(&self, device: i64, slot: &mut Option<Mic>) {
        let Some(mic) = slot.take() else { return };
        if let Some(pump) = mic.pump {
            pump.abort();
        }
        lock(&mic.sources).clear();
        for publisher in mic.rooms.into_values() {
            publisher.close().await;
        }
        if let Some(mix) = lock(&self.mix).clone() {
            mix.forget_own(device);
        }
        self.into.close_track(&self.realtime, &mic.mid).await;
        self.give_back_mic().await;
    }

    /// One microphone fewer; with none left, the incoming connection goes back.
    async fn give_back_mic(&self) {
        if self.held.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.mics_dead.store(false, Ordering::SeqCst);
            self.into.reset(&self.realtime, || self.held.load(Ordering::SeqCst) == 0).await;
        }
    }
}

/// Move one phone's microphone into every room it is talking in.
async fn pump(track: RtcAudioTrack, sources: Arc<Mutex<HashMap<i64, NativeAudioSource>>>, dead: Arc<AtomicBool>) {
    let mut stream = NativeAudioStream::new(track, RATE.cast_signed(), 1);
    while let Some(got) = stream.next().await {
        let all: Vec<NativeAudioSource> = lock(&sources).values().cloned().collect();
        for feed in all {
            if feed.capture_frame(&got).await.is_err() {
                tracing::warn!("intercom_remote: a microphone's audio was not taken by a room");
            }
        }
    }
    dead.store(true, Ordering::SeqCst);
}

impl Media for LiveMedia {
    fn open(&self) -> BoxFuture<'_, ()> {
        // The connection to Cloudflare is made when the first mix or microphone needs it.
        Box::pin(async move { self.closed.store(false, Ordering::SeqCst) })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.closed.store(true, Ordering::SeqCst);
            let channels: Vec<i64> = lock(&self.listens).keys().copied().collect();
            for channel in channels {
                self.stop_listen(channel).await;
            }
            let conns: Vec<u64> = lock(&self.phones).keys().copied().collect();
            for conn in conns {
                self.stop_phone(conn).await;
            }
            let slots: Vec<(i64, Slot)> = lock(&self.mics).iter().map(|(device, slot)| (*device, Arc::clone(slot))).collect();
            for (device, slot) in slots {
                self.stop_mic(device, &mut *slot.lock().await).await;
            }
            self.out.reset(&self.realtime, || true).await;
            self.into.reset(&self.realtime, || true).await;
            if let Some(mix) = lock(&self.mix).take() {
                mix.close();
            }
        })
    }

    fn alive(&self) -> bool {
        !self.closed.load(Ordering::SeqCst)
            && !self.out.failed.load(Ordering::SeqCst)
            && !self.into.failed.load(Ordering::SeqCst)
            && !self.mics_dead.load(Ordering::SeqCst)
            && lock(&self.listens).values().all(|l| !l.gone.load(Ordering::SeqCst))
    }

    fn session(&self) -> String {
        lock(&self.out.session).clone()
    }

    fn listen<'a>(&'a self, channel: i64, name: &'a str) -> BoxFuture<'a, Result<(), CloudFailure>> {
        Box::pin(async move {
            if lock(&self.listens).contains_key(&channel) {
                return Ok(());
            }
            let mut entry = self.hear(channel).await?;
            self.starting.fetch_add(1, Ordering::SeqCst);
            let pushed = self.push_mix(Mix::new(channel), name).await.map(|(mid, feeder)| {
                entry.mid = mid;
                entry.feeder = feeder;
            });
            lock(&self.listens).insert(channel, entry);
            self.starting.fetch_sub(1, Ordering::SeqCst);
            if pushed.is_err() {
                self.stop_listen(channel).await;
            }
            pushed
        })
    }

    fn unlisten(&self, channel: i64) -> BoxFuture<'_, ()> {
        Box::pin(self.stop_listen(channel))
    }

    fn talk<'a>(&'a self, channel: i64, user: i64, device: i64, cf_session: &'a str, name: &'a str) -> BoxFuture<'a, Result<(), CloudFailure>> {
        Box::pin(async move {
            let slot = self.slot(device);
            let mut slot = slot.lock().await;
            if slot.is_none() {
                self.held.fetch_add(1, Ordering::SeqCst);
                match self.pull(cf_session, name).await {
                    Ok((mid, track)) => *slot = Some(Mic { mid, track, sources: Arc::default(), rooms: HashMap::new(), pump: None }),
                    Err(e) => {
                        self.give_back_mic().await;
                        return Err(e);
                    }
                }
            }
            if slot.as_ref().is_some_and(|m| m.rooms.contains_key(&channel)) {
                return Ok(());
            }
            let (room, feed) = match self.publisher(channel, user, device, name).await {
                Ok(published) => published,
                Err(e) => {
                    // A microphone that is in no room is not kept: Cloudflare would go on sending it.
                    if slot.as_ref().is_some_and(|m| m.rooms.is_empty()) {
                        self.stop_mic(device, &mut slot).await;
                    }
                    return Err(e);
                }
            };
            let Some(mic) = slot.as_mut() else { return Ok(()) };
            lock(&mic.sources).insert(channel, feed);
            mic.rooms.insert(channel, room);
            if mic.pump.is_none() {
                mic.pump = Some(tokio::spawn(pump(mic.track.clone(), Arc::clone(&mic.sources), Arc::clone(&self.mics_dead))));
            }
            Ok(())
        })
    }

    fn untalk(&self, channel: i64, device: i64) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let slot = self.slot(device);
            let mut slot = slot.lock().await;
            let Some(mic) = slot.as_mut() else { return };
            lock(&mic.sources).remove(&channel);
            if let Some(publisher) = mic.rooms.remove(&channel) {
                publisher.close().await;
            }
            if mic.rooms.is_empty() {
                self.stop_mic(device, &mut slot).await;
            }
        })
    }

    fn listen_phone<'a>(&'a self, conn: u64, device: i64, channels: &'a [i64], name: &'a str) -> BoxFuture<'a, Result<bool, CloudFailure>> {
        Box::pin(async move {
            let mix = self.mixer();
            if !mix.open_phone(conn, device, channels) {
                return Ok(false);
            }
            self.starting.fetch_add(1, Ordering::SeqCst);
            let pushed = self.push_mix(Mix::phone(conn), name).await.map(|(mid, feeder)| {
                lock(&self.phones).insert(conn, Own { feeder, mid });
            });
            self.starting.fetch_sub(1, Ordering::SeqCst);
            if pushed.is_err() {
                mix.close_phone(conn);
                self.reset_out().await;
            }
            pushed.map(|()| true)
        })
    }

    fn unlisten_phone(&self, conn: u64) -> BoxFuture<'_, ()> {
        Box::pin(self.stop_phone(conn))
    }

    fn mix(&self) -> Option<Arc<MixBus>> {
        lock(&self.mix).clone()
    }
}

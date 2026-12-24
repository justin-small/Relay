//! A remote phone's connection (#277, `remote.py`): the intercom's own socket, plus what only a remote phone needs. It signs in through the install's
//! remote address with a credential of its own and from then on is a phone like any other for channels, choices and talk leases, with three
//! differences: it must be remote allowed, it never gets a LiveKit token, and its audio goes to and from Cloudflare Realtime.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use relay_core::future::BoxFuture;
use relay_core::remote::{CloudFailure, IntercomCap, Phone, PhoneHooks, INTERCOM};
use serde_json::{json, Value};
use tokio::task::JoinHandle;

use crate::bridge::{mic_name, track_name, Bridge};
use crate::mixbus::phone_id;
use crate::{store, Shared};

/// The bridge is down: the phone shows "Lost the link to the church" and retries.
pub const CODE_LINK_LOST: u16 = 4503;
pub const CODE_SIGNED_OUT: u16 = 4403;
pub const LINK_LOST_TEXT: &str = "Lost the link to the church";
pub const MAX_SDP: usize = 12_000;
/// Each try is a call to the cloud, which limits an install to about 30 a minute.
const TALK_TRIES: u32 = 3;
const TALK_WAIT: Duration = Duration::from_secs(2);
pub const TALK_FAILED_TEXT: &str = "Your microphone did not reach the church. Connecting again…";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A session description from a phone, or `None` when it is not one.
pub fn sdp(v: &Value) -> Option<Value> {
    let kind = v["type"].as_str().filter(|t| *t == "offer" || *t == "answer")?;
    let text = v["sdp"].as_str().filter(|s| !s.is_empty() && s.chars().count() <= MAX_SDP)?;
    Some(json!({"type": kind, "sdp": text}))
}

/// What one remote phone holds in Cloudflare.
#[derive(Default)]
struct Held {
    /// The phone's own Cloudflare session.
    cf: String,
    /// The channels it hears, each with the `mid` Cloudflare gave that track on the phone's session.
    listening: Vec<(i64, Option<String>)>,
    /// Set when it pulls one return of its own for all of them (it talks on one, so their mixes would carry its voice); then they have no `mid`.
    own: Option<Own>,
    talking: Vec<i64>,
    /// It offered its microphone on its session...
    pushed: bool,
    /// ...and said its connection to Cloudflare is up.
    up: bool,
    /// Bringing the microphone into the rooms, once the phone is connected.
    starting: Option<JoinHandle<()>>,
}

/// The `mid` of a phone's own return on its session.
struct Own {
    mid: Option<String>,
}

struct Entry {
    device: i64,
    user: i64,
    held: tokio::sync::Mutex<Held>,
}

#[derive(Default)]
pub struct Crew {
    /// By connection: a phone that reconnects holds its own, and the old one's end takes only the old.
    entries: Mutex<HashMap<u64, Arc<Entry>>>,
}

impl Crew {
    pub fn count(&self) -> usize {
        lock(&self.entries).len()
    }

    fn devices(&self, user: Option<i64>) -> Vec<i64> {
        lock(&self.entries).values().filter(|e| user.is_none_or(|u| u == e.user)).map(|e| e.device).collect()
    }

    /// The internet went, or the module is going: every remote phone is told and disconnected. Local phones are not touched.
    pub fn drop_all(&self, shared: &Shared, reason: &'static str) {
        let Some(intercom) = shared.host.using::<IntercomCap>(INTERCOM) else { return };
        for device in self.devices(None) {
            intercom.0.send(device, &json!({"type": "link", "state": "lost", "text": LINK_LOST_TEXT}));
            intercom.0.hang_up(device, CODE_LINK_LOST, reason);
        }
    }

    pub fn drop_user(&self, shared: &Shared, user: i64, reason: &'static str) {
        let Some(intercom) = shared.host.using::<IntercomCap>(INTERCOM) else { return };
        for device in self.devices(Some(user)) {
            intercom.0.hang_up(device, CODE_SIGNED_OUT, reason);
        }
    }
}

/// The hooks of one running module: the crew, the bridge and what they need.
pub struct Hooks {
    pub shared: Arc<Shared>,
    pub crew: Arc<Crew>,
    pub bridge: Arc<Bridge>,
}

async fn release(shared: &Shared, bridge: &Bridge, phone: Phone, held: &mut Held) {
    if let Some(task) = held.starting.take() {
        task.abort();
    }
    // Closed in Cloudflare too: ending a session on Relay's side stops nothing, and the phone is not trusted to hang up.
    if !stop_hearing(shared, bridge, phone, held, |_| true).await {
        tracing::warn!("intercom_remote: phone {}'s audio could not be closed", phone.device);
    }
    for channel in std::mem::take(&mut held.talking) {
        bridge.media().untalk(channel, phone.device).await;
    }
    let cf = std::mem::take(&mut held.cf);
    if !cf.is_empty() && bridge.connected() {
        shared.realtime.close_session(&cf).await.ok();
    }
}

/// Take the channels `gone` picks out of the phone's audio. `false` when Cloudflare did not confirm that every such track stopped.
async fn stop_hearing(shared: &Shared, bridge: &Bridge, phone: Phone, held: &mut Held, gone: impl Fn(i64) -> bool) -> bool {
    let (dropped, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut held.listening).into_iter().partition(|(channel, _)| gone(*channel));
    held.listening = kept;
    if dropped.is_empty() {
        return true;
    }
    // A phone with its own return keeps that one track while it still hears something; only what the mixer puts in it changes.
    let left: Vec<i64> = held.listening.iter().map(|(channel, _)| *channel).collect();
    let (mids, mut stopped): (Vec<&str>, bool) = match &held.own {
        None => {
            let mids: Vec<&str> = dropped.iter().filter_map(|(_, mid)| mid.as_deref()).collect();
            let all = mids.len() == dropped.len();
            (mids, all)
        }
        Some(own) if left.is_empty() => (own.mid.as_deref().into_iter().collect(), own.mid.is_some()),
        Some(_) => (Vec::new(), bridge.media().mix().is_none_or(|mix| mix.open_phone(phone.conn, phone.device, &left))),
    };
    if bridge.connected() && !held.cf.is_empty() {
        for some in mids.chunks(16) {
            stopped &= shared.realtime.tracks_close(&held.cf, some).await.is_ok();
        }
    }
    if left.is_empty() && held.own.take().is_some() {
        bridge.media().unlisten_phone(phone.conn).await;
    }
    bridge.release(&dropped.iter().map(|(channel, _)| *channel).collect::<Vec<_>>()).await;
    stopped
}

/// The intercom gives its flags as the database holds them, 0 or 1.
fn chosen(rows: &[Value], may: &str, picked: &str) -> Vec<i64> {
    let yes = |v: &Value| v.as_i64().is_some_and(|n| n != 0);
    rows.iter().filter(|r| yes(&r[may]) && yes(&r[picked])).filter_map(|r| r["id"].as_i64()).collect()
}

/// Bring the phone's microphone into the rooms, and tell it how that went: it offers Talk only on `cf.talk_ready`. After the last failure it is hung up
/// on as for a lost link, so that it starts over.
async fn start_talk(shared: Arc<Shared>, bridge: Arc<Bridge>, phone: Phone, cf: String, channels: Vec<i64>) {
    for attempt in 1..=TALK_TRIES {
        let mut failed = false;
        for channel in &channels {
            if bridge.media().talk(*channel, phone.user, phone.device, &cf, &mic_name(phone.device)).await.is_err() {
                failed = true;
                break;
            }
        }
        if !failed {
            if let Some(intercom) = shared.host.using::<IntercomCap>(INTERCOM) {
                intercom.0.send(phone.device, &json!({"type": "cf.talk_ready"}));
            }
            return;
        }
        tracing::warn!("intercom_remote: remote microphone not in the rooms yet (try {attempt})");
        if attempt < TALK_TRIES {
            tokio::time::sleep(TALK_WAIT).await;
        }
    }
    tracing::error!("intercom_remote: could not bring a remote microphone into the rooms");
    if let Some(intercom) = shared.host.using::<IntercomCap>(INTERCOM) {
        intercom.0.send(phone.device, &json!({"type": "error", "for": "talk", "text": TALK_FAILED_TEXT}));
        intercom.0.hang_up(phone.device, CODE_LINK_LOST, "talk_failed");
    }
}

fn refused(kind: &str, text: &str) -> Value {
    json!({"type": "error", "for": kind, "text": text})
}

/// Short, plain fields of why a phone's audio did not connect: for the log only; nothing is acted on.
fn clipped(data: &Value) -> String {
    let mut out = serde_json::Map::new();
    for key in ["connection", "ice", "gathering", "signaling", "servers", "errors", "local", "pairs", "remote"] {
        let clip = |v: &Value, n: usize| v.as_str().map_or_else(|| v.to_string(), str::to_owned).chars().take(n).collect::<String>();
        let value = match &data[key] {
            Value::Array(a) => json!(a.iter().take(20).map(|v| clip(v, 200)).collect::<Vec<_>>()),
            v => json!(clip(v, 40)),
        };
        out.insert(key.to_owned(), value);
    }
    Value::Object(out).to_string()
}

impl Hooks {
    async fn cf(&self, phone: Phone, held: &mut Held, kind: &str, data: &Value) -> Result<Value, CloudFailure> {
        let (bridge, realtime) = (&self.bridge, &self.shared.realtime);
        if !bridge.connected() {
            return Err(crate::cloud::unexpected());
        }
        if kind == "cf.open" {
            // Each time the phone connects its audio it starts from nothing: a new connection cannot use the old session.
            release(&self.shared, bridge, phone, held).await;
            (held.pushed, held.up) = (false, false);
            held.cf = realtime.open_session().await?;
            return Ok(json!({"type": "cf.session", "sessionId": held.cf, "iceServers": realtime.ice_servers().await}));
        }
        if held.cf.is_empty() {
            return Ok(refused(kind, "Open a session first."));
        }
        let Some(intercom) = self.shared.host.using::<IntercomCap>(INTERCOM) else { return Err(crate::cloud::unexpected()) };
        Ok(match kind {
            "cf.pull" => {
                if held.pushed && !held.up {
                    // Cloudflare hangs, then refuses, a pull into a session whose connection is not up yet.
                    return Ok(refused(kind, "Audio is still connecting. Try again."));
                }
                // Relay picks the tracks: the phone's own listening channels, nothing it names itself.
                let want = chosen(&intercom.0.phone_config(phone.user).await, "can_listen", "listen_selected");
                if !stop_hearing(&self.shared, bridge, phone, held, |_| true).await {
                    return Err(crate::cloud::unexpected());
                }
                if want.is_empty() {
                    return Ok(json!({"type": "cf.pulled", "tracks": [], "sessionDescription": null}));
                }
                let mut tracks = bridge.pull_tracks(&want).await?;
                held.listening = want.iter().map(|c| (*c, None)).collect();
                // It talks on a channel it hears: give it one return without its own voice instead. If there cannot be one, the channels' mixes
                // still let it hear.
                if held.pushed && held.talking.iter().any(|c| want.contains(c)) {
                    match bridge.pull_own(phone.conn, phone.device, &want).await {
                        Ok(Some(track)) => {
                            tracks = vec![track];
                            held.own = Some(Own { mid: None });
                        }
                        Ok(None) => tracing::warn!("intercom_remote: phone {} hears itself: too many remote talkers", phone.device),
                        Err(e) => tracing::warn!("intercom_remote: phone {} hears itself: no return of its own: {} ({})", phone.device, e.kind, e.status),
                    }
                }
                let out = realtime.tracks_new(&held.cf, json!({"tracks": tracks})).await?;
                let given = out["tracks"].as_array().map_or_default(Vec::as_slice);
                let mid_of = |name: String| given.iter().find(|t| t["trackName"] == name.as_str()).and_then(|t| t["mid"].as_str()).map(str::to_owned);
                if let Some(own) = &mut held.own {
                    own.mid = mid_of(phone_id(phone.conn));
                } else {
                    for (channel, mid) in &mut held.listening {
                        *mid = mid_of(track_name(*channel));
                    }
                }
                json!({"type": "cf.pulled", "channels": want, "sessionDescription": out["sessionDescription"],
                    "requiresImmediateRenegotiation": out["requiresImmediateRenegotiation"] == json!(true)})
            }
            "cf.push" => {
                let offer = sdp(&data["sessionDescription"]);
                let mid = data["mid"].as_str().filter(|m| !m.is_empty() && m.chars().count() <= 32);
                let (Some(offer), Some(mid)) = (offer, mid) else { return Ok(refused(kind, "That offer is not valid.")) };
                let body = json!({"sessionDescription": offer, "tracks": [{"location": "local", "trackName": mic_name(phone.device), "mid": mid}]});
                let out = realtime.tracks_new(&held.cf, body).await?;
                (held.pushed, held.up) = (true, false);
                held.talking = chosen(&intercom.0.phone_config(phone.user).await, "can_talk", "talk_selected");
                json!({"type": "cf.pushed", "sessionDescription": out["sessionDescription"]})
            }
            "cf.connected" => {
                // The phone's connection to Cloudflare is up, so its microphone is a live track the bridge can pull. Bring it into the rooms.
                held.up = true;
                if !held.talking.is_empty() {
                    if let Some(task) = held.starting.take() {
                        task.abort();
                    }
                    held.starting = Some(tokio::spawn(start_talk(Arc::clone(&self.shared), Arc::clone(bridge), phone, held.cf.clone(), held.talking.clone())));
                }
                json!({"type": "cf.ack"})
            }
            "cf.diag" => {
                tracing::warn!("intercom_remote: phone {} audio did not connect: {}", phone.device, clipped(data));
                json!({"type": "cf.ack"})
            }
            "cf.renegotiate" => {
                let Some(answer) = sdp(&data["sessionDescription"]) else { return Ok(refused(kind, "That answer is not valid.")) };
                realtime.renegotiate(&held.cf, json!({"sessionDescription": answer})).await?;
                json!({"type": "cf.renegotiated"})
            }
            _ => refused(kind, "Unknown request."),
        })
    }
}

impl PhoneHooks for Hooks {
    fn unavailable(&self) -> Option<u16> {
        // The bridge reconnecting is not a bad sign-in: answering 4401 made the phone throw its credential away.
        (!self.bridge.connected()).then_some(CODE_LINK_LOST)
    }

    fn allow(&self, phone: Phone) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            self.bridge.connected()
                && store::is_remote_device(&self.shared.pool, phone.device).await.unwrap_or(false)
                && store::allowed(&self.shared.pool, phone.user).await.unwrap_or(false)
                && self.shared.host.user_can(phone.user, "intercom.use").await
        })
    }

    fn opened(&self, phone: Phone) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let entry = Arc::new(Entry { device: phone.device, user: phone.user, held: tokio::sync::Mutex::default() });
            lock(&self.crew.entries).insert(phone.conn, entry);
            self.shared.log("remote_session_started", Some(phone.user), Some(phone.device), None, json!({})).await;
        })
    }

    fn closed(&self, phone: Phone, reason: &'static str) {
        let Some(entry) = lock(&self.crew.entries).remove(&phone.conn) else { return };
        let (shared, bridge) = (Arc::clone(&self.shared), Arc::clone(&self.bridge));
        // As its own task: the record and the Cloudflare cleanup must happen whatever becomes of the socket's task.
        tokio::spawn(async move {
            // The record first: it is quick, and the calls to Cloudflare can take a while.
            shared.log("remote_session_ended", Some(phone.user), Some(phone.device), None, json!({"reason": reason})).await;
            release(&shared, &bridge, phone, &mut *entry.held.lock().await).await;
        });
    }

    fn changed(&self, phone: Phone) {
        let Some(entry) = lock(&self.crew.entries).get(&phone.conn).cloned() else { return };
        let (shared, bridge) = (Arc::clone(&self.shared), Arc::clone(&self.bridge));
        tokio::spawn(async move {
            let mut held = entry.held.lock().await;
            let Some(intercom) = shared.host.using::<IntercomCap>(INTERCOM) else { return };
            let rows = intercom.0.phone_config(phone.user).await;
            let hear = chosen(&rows, "can_listen", "listen_selected");
            let talk = chosen(&rows, "can_talk", "talk_selected");
            // Only what is taken away is done here; the phone connects again to add a channel.
            let silenced = stop_hearing(&shared, &bridge, phone, &mut held, |c| !hear.contains(&c)).await;
            let (keep, lost): (Vec<i64>, Vec<i64>) = std::mem::take(&mut held.talking).into_iter().partition(|c| talk.contains(c));
            held.talking = keep;
            if !lost.is_empty() {
                if let Some(task) = held.starting.take() {
                    task.abort();
                }
                for channel in lost {
                    bridge.media().untalk(channel, phone.device).await;
                }
                if held.up && !held.talking.is_empty() {
                    held.starting = Some(tokio::spawn(start_talk(Arc::clone(&shared), Arc::clone(&bridge), phone, held.cf.clone(), held.talking.clone())));
                }
            }
            if !silenced {
                // It may still hear a channel it must not: make it drop the whole connection and come back.
                intercom.0.hang_up(phone.device, CODE_LINK_LOST, "audio_reset");
            }
        });
    }

    fn handle<'a>(&'a self, phone: Phone, data: &'a Value) -> BoxFuture<'a, Option<Value>> {
        Box::pin(async move {
            if data["type"] == "signout" {
                // The phone's own Sign out: its credential stops working here, not only in its browser (#863).
                let intercom = self.shared.host.using::<IntercomCap>(INTERCOM)?;
                intercom.0.revoke_phone(phone.device, Some(phone.user)).await;
                return Some(json!({"type": "signed_out"}));
            }
            let kind = data["type"].as_str().filter(|k| k.starts_with("cf."))?;
            let entry = lock(&self.crew.entries).get(&phone.conn).cloned()?;
            let mut held = entry.held.lock().await;
            Some(match self.cf(phone, &mut held, kind, data).await {
                Ok(reply) => reply,
                Err(e) => {
                    tracing::warn!("intercom_remote: a request was not done: {} ({})", e.kind, e.status);
                    refused(kind, &e.text)
                }
            })
        })
    }

    fn max_message(&self) -> usize {
        // Session descriptions ride on this socket; with TURN a phone's answer lists several relay candidates.
        MAX_SDP + 1024
    }
}

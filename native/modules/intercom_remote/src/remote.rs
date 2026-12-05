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

use crate::bridge::{mic_name, Bridge};
use crate::{store, Shared};

/// The bridge is down: the phone shows "Lost the link to the church" and retries.
pub const CODE_LINK_LOST: u16 = 4503;
pub const CODE_SIGNED_OUT: u16 = 4403;
pub const LINK_LOST_TEXT: &str = "Lost the link to the church";
pub const MAX_SDP: usize = 12_000;
/// Each try is a call to the cloud, which limits an install to about 30 a minute.
const TALK_TRIES: u32 = 3;
const TALK_WAIT: Duration = Duration::from_secs(2);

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
    listening: Vec<i64>,
    talking: Vec<i64>,
    /// It offered its microphone on its session...
    pushed: bool,
    /// ...and said its connection to Cloudflare is up.
    up: bool,
    /// Bringing the microphone into the rooms, once the phone is connected.
    starting: Option<JoinHandle<()>>,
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

async fn release(shared: &Shared, bridge: &Bridge, device: i64, held: &mut Held) {
    if let Some(task) = held.starting.take() {
        task.abort();
    }
    bridge.release(&std::mem::take(&mut held.listening)).await;
    for channel in std::mem::take(&mut held.talking) {
        bridge.media().untalk(channel, device).await;
    }
    let cf = std::mem::take(&mut held.cf);
    if !cf.is_empty() && bridge.connected() {
        shared.realtime.close_session(&cf).await.ok();
    }
}

async fn start_talk(bridge: Arc<Bridge>, phone: Phone, cf: String, channels: Vec<i64>) {
    for attempt in 1..=TALK_TRIES {
        let mut failed = false;
        for channel in &channels {
            if bridge.media().talk(*channel, phone.user, phone.device, &cf, &mic_name(phone.device)).await.is_err() {
                failed = true;
                break;
            }
        }
        if !failed {
            return;
        }
        tracing::warn!("intercom_remote: remote microphone not in the rooms yet (try {attempt})");
        if attempt < TALK_TRIES {
            tokio::time::sleep(TALK_WAIT).await;
        }
    }
    tracing::error!("intercom_remote: could not bring a remote microphone into the rooms");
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
            if held.cf.is_empty() {
                held.cf = realtime.open_session().await?;
            }
            return Ok(json!({"type": "cf.session", "sessionId": held.cf, "iceServers": realtime.ice_servers().await}));
        }
        if held.cf.is_empty() {
            return Ok(refused(kind, "Open a session first."));
        }
        let Some(intercom) = self.shared.host.using::<IntercomCap>(INTERCOM) else { return Err(crate::cloud::unexpected()) };
        // The intercom gives its flags as the database holds them, 0 or 1.
        let yes = |v: &Value| v.as_i64().is_some_and(|n| n != 0);
        let chosen = |rows: &[Value], may: &str, picked: &str| -> Vec<i64> {
            rows.iter().filter(|r| yes(&r[may]) && yes(&r[picked])).filter_map(|r| r["id"].as_i64()).collect()
        };
        Ok(match kind {
            "cf.pull" => {
                if held.pushed && !held.up {
                    // Cloudflare hangs, then refuses, a pull into a session whose connection is not up yet.
                    return Ok(refused(kind, "Audio is still connecting. Try again."));
                }
                // Relay picks the tracks: the phone's own listening channels, nothing it names itself.
                let want = chosen(&intercom.0.phone_config(phone.user).await, "can_listen", "listen_selected");
                bridge.release(&std::mem::take(&mut held.listening)).await;
                if want.is_empty() {
                    return Ok(json!({"type": "cf.pulled", "tracks": [], "sessionDescription": null}));
                }
                let tracks = bridge.pull_tracks(&want).await?;
                held.listening.clone_from(&want);
                let out = realtime.tracks_new(&held.cf, json!({"tracks": tracks})).await?;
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
                    held.starting = Some(tokio::spawn(start_talk(Arc::clone(bridge), phone, held.cf.clone(), held.talking.clone())));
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
            release(&shared, &bridge, entry.device, &mut *entry.held.lock().await).await;
        });
    }

    fn handle<'a>(&'a self, phone: Phone, data: &'a Value) -> BoxFuture<'a, Option<Value>> {
        Box::pin(async move {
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

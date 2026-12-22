//! One LiveKit room per channel, the tokens that let a phone into it, and the live changes to what it may do (`rooms.py`, #239).
//!
//! Relay alone decides who hears what. A phone gets a short-lived token for exactly one room (`ch-<channel id>`) it is a member of, never able to publish at
//! join; the right to publish is switched on and off by Relay in the running room (a talk lease, #274) and a removed member is taken out of the room at once.
//!
//! Pushing to talk has to start audio in well under 100 ms, and a track published for the first time takes 400 to 700 ms to reach listeners (the #239 spike).
//! So a phone that has Talk selected on a channel it may talk on is ARMED: it may publish, it does so at once, and Relay keeps its track MUTED. A talk lease
//! only unmutes it (about 70 ms) and its end mutes it again. The cost is that an armed phone could unmute itself, and LiveKit has no event for that, so Relay
//! polls armed rooms and mutes any track that is open without a lease.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use relay_core::caps::{Secrets, SecretsCap, SECRETS};
use relay_core::{Host, Net};
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::devices::{self, Rights};
use crate::livekit::{self, identity, room_name, who, RoomError};
use crate::store;

pub const ROOM_EMPTY_S: i64 = 3600;
pub const WATCH_EVERY_S: f64 = 0.3;
pub const RECONCILE_EVERY_S: f64 = 10.0;

/// A token was refused: a fixed sentence the phone shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal(pub &'static str);

type Key = (i64, i64);

pub struct Rooms {
    net: Net,
    pool: SqlitePool,
    secrets: Option<Arc<dyn Secrets>>,
    port: u16,
    /// Where the API key pair is kept.
    folder: std::path::PathBuf,
    /// `(channel id, device id)` allowed to publish, muted unless leased.
    armed: Mutex<HashSet<Key>>,
    /// The subset that holds a lease now.
    talking: Mutex<HashSet<Key>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn permission(can_subscribe: bool, can_publish: bool) -> Value {
    json!({"canSubscribe": can_subscribe, "canPublish": can_publish, "canPublishData": false, "canPublishSources": ["MICROPHONE"]})
}

pub fn wants_armed(rights: Option<&Rights>) -> bool {
    rights.is_some_and(|r| r.can_talk && r.talk_selected)
}

fn audio_tracks(p: &Value) -> Vec<&Value> {
    p["tracks"].as_array().map_or_default(|t| t.iter().filter(|t| t["type"] == "AUDIO" || t["type"] == 0).collect())
}

impl Rooms {
    pub fn new(host: &Host, pool: SqlitePool) -> Arc<Self> {
        Self::with_port(host, pool, livekit::SIGNAL_PORT)
    }

    /// Talk to a media server on another port (a test's own).
    pub fn with_port(host: &Host, pool: SqlitePool, port: u16) -> Arc<Self> {
        Self::build(host, pool, port, livekit::state_folder())
    }

    /// As [`Rooms::with_port`], keeping the API key pair in `folder` (a test's own, not the install's).
    pub fn build(host: &Host, pool: SqlitePool, port: u16, folder: std::path::PathBuf) -> Arc<Self> {
        let secrets = host.using::<SecretsCap>(SECRETS).map(|c| Arc::clone(&c.0));
        Arc::new(Self { net: host.net().clone(), pool, secrets, port, folder, armed: Mutex::default(), talking: Mutex::default() })
    }

    /// The media server's signalling port on this computer.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The API key pair (made on first use).
    pub fn keys(&self) -> Result<(String, String), RoomError> {
        livekit::cached_keys(&self.folder, self.secrets.as_deref()).ok_or(RoomError("LiveKit did not answer."))
    }

    async fn call(&self, method: &str, body: Value) -> Result<Value, RoomError> {
        livekit::call(&self.net, self.port, &self.keys()?, method, &body).await
    }

    pub fn is_armed(&self, channel_id: i64, device_id: i64) -> bool {
        lock(&self.armed).contains(&(channel_id, device_id))
    }

    pub fn is_talking(&self, channel_id: i64, device_id: i64) -> bool {
        lock(&self.talking).contains(&(channel_id, device_id))
    }

    pub fn clear(&self) {
        lock(&self.armed).clear();
        lock(&self.talking).clear();
    }

    fn forget(&self, key: Key) {
        lock(&self.armed).remove(&key);
        lock(&self.talking).remove(&key);
    }

    /// Create the channel's room (auto-create is off). Asking for one that exists changes nothing.
    pub async fn ensure_room(&self, channel_id: i64) -> Result<(), RoomError> {
        self.call("CreateRoom", json!({"name": room_name(channel_id), "emptyTimeout": ROOM_EMPTY_S})).await.map(drop)
    }

    pub async fn ensure_all(&self) {
        for id in store::channel_ids(&self.pool).await.unwrap_or_default() {
            if self.ensure_room(id).await.is_err() {
                return; // LiveKit is not up yet: rooms are made again when a token is asked for
            }
        }
    }

    async fn participants(&self, channel_id: i64) -> Result<Vec<Value>, RoomError> {
        Ok(self.call("ListParticipants", json!({"room": room_name(channel_id)})).await?["participants"].as_array().cloned().unwrap_or_default())
    }

    async fn mute(&self, channel_id: i64, ident: &str, sid: &str, muted: bool) -> Result<(), RoomError> {
        self.call("MutePublishedTrack", json!({"room": room_name(channel_id), "identity": ident, "trackSid": sid, "muted": muted})).await.map(drop)
    }

    /// Make the user's phones in a channel's room match the database: gone with no rights, listening only, or armed.
    pub async fn apply(&self, user_id: i64, channel_id: i64) -> Result<(), RoomError> {
        let participants = self.participants(channel_id).await?;
        self.apply_to(user_id, channel_id, &participants).await
    }

    /// [`Rooms::apply`] with the room's participant list already read.
    async fn apply_to(&self, user_id: i64, channel_id: i64, participants: &[Value]) -> Result<(), RoomError> {
        let rights = devices::rights(&self.pool, user_id, channel_id).await.map_err(|_| RoomError("The database is not available."))?;
        let want_listen = rights.is_some_and(|r| r.can_listen);
        let want_armed = wants_armed(rights.as_ref());
        for p in participants {
            let ident = p["identity"].as_str().unwrap_or("");
            let Some((user, device)) = who(ident).filter(|(u, _)| *u == user_id) else { continue };
            let _ = user;
            let key = (channel_id, device);
            if !rights.is_some_and(|r| r.can_listen || r.can_talk) {
                self.forget(key);
                self.call("RemoveParticipant", json!({"room": room_name(channel_id), "identity": ident})).await?;
                continue;
            }
            let have = &p["permission"];
            if have["canSubscribe"] != json!(want_listen) || have["canPublish"] != json!(want_armed) {
                self.call("UpdateParticipant", json!({"room": room_name(channel_id), "identity": ident, "permission": permission(want_listen, want_armed)})).await?;
            }
            if want_armed {
                lock(&self.armed).insert(key);
            } else {
                self.forget(key);
            }
        }
        Ok(())
    }

    /// A talk lease starts or ends for a phone: unmute or mute its track. If it is not armed yet (the slow path) it is armed first and publishes when it
    /// sees that.
    pub async fn set_talking(&self, channel_id: i64, user_id: i64, device_id: i64, on: bool) -> Result<(), RoomError> {
        let (key, ident) = ((channel_id, device_id), identity(user_id, device_id));
        let rights = devices::rights(&self.pool, user_id, channel_id).await.map_err(|_| RoomError("The database is not available."))?;
        let on = on && rights.is_some_and(|r| r.can_talk);
        if on {
            lock(&self.talking).insert(key);
            let newly = lock(&self.armed).insert(key);
            if newly {
                let listen = rights.is_some_and(|r| r.can_listen);
                self.call("UpdateParticipant", json!({"room": room_name(channel_id), "identity": ident, "permission": permission(listen, true)})).await?;
            }
        } else {
            lock(&self.talking).remove(&key);
        }
        let mut there = false;
        for p in self.participants(channel_id).await? {
            if p["identity"].as_str() != Some(ident.as_str()) {
                continue;
            }
            there = true;
            for t in audio_tracks(&p) {
                if t["muted"].as_bool().unwrap_or(false) == on {
                    self.mute(channel_id, &ident, t["sid"].as_str().unwrap_or(""), !on).await?;
                }
            }
        }
        if on && !there {
            return Err(RoomError("The phone is not in the channel."));
        }
        Ok(())
    }

    /// Make the armed phones' tracks agree with the leases: mute one that is open without a lease, open one that is closed under a lease (the phone
    /// rejoined its room).
    pub async fn enforce(&self, channel_id: i64, only_device: Option<i64>) -> Result<(), RoomError> {
        let mine: HashSet<i64> = lock(&self.armed).iter().filter(|k| k.0 == channel_id && only_device.is_none_or(|d| d == k.1)).map(|k| k.1).collect();
        if mine.is_empty() {
            return Ok(());
        }
        for p in self.participants(channel_id).await? {
            let ident = p["identity"].as_str().unwrap_or("");
            let Some((_, device)) = who(ident).filter(|(_, d)| mine.contains(d)) else { continue };
            for t in audio_tracks(&p) {
                // Read now, not before the calls above: a talk may have just ended.
                let leased = self.is_talking(channel_id, device);
                if t["muted"].as_bool().unwrap_or(false) == leased {
                    self.mute(channel_id, ident, t["sid"].as_str().unwrap_or(""), !leased).await?;
                    if !leased {
                        tracing::warn!("intercom: muted a track that was open without a talk lease");
                    }
                }
            }
        }
        Ok(())
    }

    /// Heal drift (Relay or LiveKit restarted, a missed change): every phone in every room gets what it should.
    pub async fn reconcile(&self) -> Result<(), RoomError> {
        for ch in store::channel_ids(&self.pool).await.unwrap_or_default() {
            let mut seen: HashSet<i64> = HashSet::new();
            let participants = self.participants(ch).await?;
            for p in &participants {
                if let Some((user, _)) = who(p["identity"].as_str().unwrap_or("")) {
                    if seen.insert(user) {
                        self.apply_to(user, ch, &participants).await?;
                    }
                }
            }
        }
        Ok(())
    }

    /// One pass of the module's background loop: reconcile now and then (`reconcile_due`), and mute open tracks without a lease.
    pub async fn watch_once(&self, reconcile_due: bool) {
        let result = async {
            if reconcile_due {
                self.reconcile().await?;
            }
            let channels: HashSet<i64> = lock(&self.armed).iter().map(|k| k.0).collect();
            for ch in channels {
                self.enforce(ch, None).await?;
            }
            Ok::<(), RoomError>(())
        }
        .await;
        // LiveKit is down or restarting: the next pass tries again.
        drop(result);
    }

    /// A LiveKit webhook event, already verified and parsed: keep armed state and tracks in line.
    pub async fn event(&self, kind: &str, channel: i64, user: Option<i64>, device: Option<i64>) {
        let (Some(user), Some(device)) = (user, device) else { return };
        let done = match kind {
            "participant_joined" => self.apply(user, channel).await,
            "participant_left" => {
                // The lease outlives the visit: the phone may be back in a moment, and its track is opened again then.
                lock(&self.armed).remove(&(channel, device));
                Ok(())
            }
            "track_published" => self.enforce(channel, Some(device)).await,
            _ => Ok(()),
        };
        if done.is_err() {
            tracing::warn!("intercom: could not act on a LiveKit event");
        }
    }

    /// Take one phone out of every channel's room.
    pub async fn remove_device(&self, device_id: i64, user_id: i64) {
        let ident = identity(user_id, device_id);
        for c in store::channel_ids(&self.pool).await.unwrap_or_default() {
            self.forget((c, device_id));
            self.call("RemoveParticipant", json!({"room": room_name(c), "identity": ident})).await.ok();
        }
    }

    /// Take every phone of a user out of every room they no longer belong to (sign-out, a disabled or deleted account).
    pub async fn remove_user(&self, user_id: i64) {
        for c in store::channel_ids(&self.pool).await.unwrap_or_default() {
            self.apply(user_id, c).await.ok();
        }
    }

    /// A user's rights on a channel changed (or, with no user, the channel went): make the live rooms agree with the database.
    pub async fn member_changed(&self, user_id: Option<i64>, channel_id: i64) {
        let done = match user_id {
            None => {
                lock(&self.armed).retain(|k| k.0 != channel_id);
                lock(&self.talking).retain(|k| k.0 != channel_id);
                self.call("DeleteRoom", json!({"room": room_name(channel_id)})).await.map(drop)
            }
            Some(user) => self.apply(user, channel_id).await,
        };
        if done.is_err() {
            tracing::warn!("intercom: could not update LiveKit after a membership change");
        }
    }

    /// A token to join one channel's room, only for a channel the user belongs to.
    pub async fn issue(&self, user_id: i64, device_id: i64, name: &str, channel: &Value) -> Result<Value, Refusal> {
        let Some(channel_id) = channel.as_i64().filter(|_| !channel.is_boolean()) else { return Err(Refusal("Pick a channel.")) };
        let rights = devices::rights(&self.pool, user_id, channel_id).await.map_err(|_| Refusal("The intercom server is not running."))?;
        let Some(member) = rights.filter(|r| r.can_listen || r.can_talk) else { return Err(Refusal("You are not on that channel.")) };
        self.ensure_room(channel_id).await.map_err(|_| Refusal("The intercom server is not running."))?;
        let (key, secret) = self.keys().map_err(|_| Refusal("The intercom server is not running."))?;
        let token = livekit::mint_token(&key, &secret, channel_id, user_id, device_id, name, member.can_listen, livekit::unix_now());
        Ok(json!({"channel": channel_id, "room": room_name(channel_id), "token": token, "expires_in": livekit::TOKEN_TTL_S}))
    }
}

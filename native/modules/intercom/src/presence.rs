//! The phones that are connected right now, and the socket they talk to Relay over (`presence.py`, #273, #239).
//!
//! A phone opens `/intercom/ws` and sends its device credential (never a password or a LiveKit key). Relay answers with what that phone may use, and later
//! with LiveKit tokens for the channels it asks to join. The live set is in memory; `intercom_sessions` keeps the history. Signing a phone out closes its
//! socket and takes it out of LiveKit at once.
//!
//! Every socket is one task that owns it. Anything else that wants to say something to a phone, or hang up on it, puts it on that task's queue ([`Out`]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket};
use relay_core::future::BoxFuture;
use relay_core::remote::{Phone, PhoneHooks};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tokio::sync::{broadcast, mpsc, Notify};

use crate::arbiter::{Arbiter, Effects};
use crate::devices::{self, Rights};
use crate::rooms::Rooms;
use crate::store::{self, ChannelInfo};

pub const HELLO_WAIT: Duration = Duration::from_secs(10);
/// A phone pings every 25 s or so; silence this long is a dead connection.
pub const IDLE: Duration = Duration::from_secs(90);
pub const MAX_MESSAGE: usize = 4096;
/// Per device.
pub const TOKENS_PER_MIN: usize = 30;
/// Per address.
pub const BAD_HELLOS_PER_MIN: usize = 10;
pub const CODE_BAD_CREDENTIAL: u16 = 4401;
pub const CODE_SIGNED_OUT: u16 = 4403;
pub const CODE_TIMEOUT: u16 = 4408;
pub const CODE_REPLACED: u16 = 4409;
pub const CODE_RATE: u16 = 4429;
pub const CODE_TRY_AGAIN: u16 = 1013;
/// Messages that may wait for one phone. One that falls this far behind has stopped reading and is hung up on.
const QUEUE: usize = 256;
/// The longest one message to a phone may take to leave, so a half-open connection cannot hold its task.
pub(crate) const SEND_WAIT: Duration = Duration::from_secs(10);

/// Whether an account may still use the intercom.
pub type MayUse = Arc<dyn Fn(i64) -> BoxFuture<'static, bool> + Send + Sync>;

/// What another task asks a socket's own task to do.
#[derive(Debug)]
pub enum Out {
    /// Cheap to clone, so words going to many phones are written out once.
    Text(Utf8Bytes),
    Close(u16, &'static str),
}

pub struct Conn {
    pub device_id: i64,
    pub user_id: i64,
    pub name: String,
    pub session_id: i64,
    id: u64,
    tx: mpsc::Sender<Out>,
    /// Told when the queue is full, which `hung_up` explains when somebody asked for the hang-up.
    full: Notify,
    hung_up: Mutex<Option<(u16, &'static str)>>,
    stats: Mutex<Value>,
    /// What serves this phone when it came in from outside.
    hooks: Option<Arc<dyn PhoneHooks>>,
}

impl Conn {
    /// The phone's last receive statistics (packets lost, jitter, round trip), for the watchdog: numbers only.
    pub fn stats(&self) -> Value {
        self.stats.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Whether the phone came in from away (the remote intercom).
    pub fn remote(&self) -> bool {
        self.hooks.is_some()
    }

    /// Queue for the socket's own task. Never waits, and never grows past [`QUEUE`].
    fn post(&self, out: Out) {
        if matches!(self.tx.try_send(out), Err(mpsc::error::TrySendError::Full(_))) {
            self.full.notify_one();
        }
    }

    fn hang_up(&self, code: u16, reason: &'static str) {
        *self.hung_up.lock().unwrap_or_else(PoisonError::into_inner) = Some((code, reason));
        self.post(Out::Close(code, reason));
    }

    fn phone(&self) -> Phone {
        Phone { device: self.device_id, user: self.user_id, conn: self.id }
    }
}

/// A phone's receive statistics: numbers in range, else null.
pub fn clean_stats(data: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for key in ["packets_lost", "packets_received", "jitter_ms", "rtt_ms", "tracks"] {
        let v = data.get(key).filter(|v| v.is_number()).filter(|v| v.as_f64().is_some_and(|f| (0.0..1e9).contains(&f))).cloned().unwrap_or(Value::Null);
        out.insert(key.to_owned(), v);
    }
    Value::Object(out)
}

pub struct Presence {
    pool: SqlitePool,
    rooms: Arc<Rooms>,
    arbiter: Arc<Arbiter>,
    conns: Mutex<HashMap<i64, Arc<Conn>>>,
    bad: Mutex<HashMap<String, VecDeque<f64>>>,
    token_times: Mutex<HashMap<i64, VecDeque<f64>>>,
    token_logged: Mutex<HashMap<i64, f64>>,
    next: AtomicU64,
    /// Told when a phone's signalling proxies are to be cut, by device id.
    cuts: Mutex<HashMap<i64, broadcast::Sender<()>>>,
    start: std::time::Instant,
    /// Told whenever who is connected changes (the live page, the top bar's pill).
    changed: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Whether the link that lets crew in from outside is up; `None` while nothing provides one (#873).
    remote: Mutex<Option<bool>>,
    may_use: OnceLock<MayUse>,
    idle: OnceLock<Duration>,
    /// Caption panels that asked and are not paired yet.
    pub panels: crate::panels::Pending,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Presence {
    pub fn new(pool: SqlitePool, rooms: Arc<Rooms>, arbiter: Arc<Arbiter>) -> Arc<Self> {
        let me = Arc::new(Self {
            pool,
            rooms,
            arbiter,
            conns: Mutex::default(),
            bad: Mutex::default(),
            token_times: Mutex::default(),
            token_logged: Mutex::default(),
            next: AtomicU64::new(1),
            cuts: Mutex::default(),
            start: std::time::Instant::now(),
            changed: Mutex::default(),
            remote: Mutex::default(),
            may_use: OnceLock::new(),
            idle: OnceLock::new(),
            panels: crate::panels::Pending::default(),
        });
        me.arbiter.bind(Arc::new(Fx(Arc::downgrade(&me))));
        me
    }

    pub fn on_change(&self, f: Arc<dyn Fn() + Send + Sync>) {
        *lock(&self.changed) = Some(f);
    }

    /// Ask `f` whether an account may still use the intercom, at sign-in and in [`Self::check_permitted`].
    pub fn require(&self, f: MayUse) {
        self.may_use.set(f).ok();
    }

    /// How long a phone may say nothing, when not [`IDLE`].
    pub fn idle_after(&self, limit: Duration) {
        self.idle.set(limit).ok();
    }

    /// A panel has no account, so nothing to ask about.
    async fn permitted(&self, user_id: i64) -> bool {
        match self.may_use.get() {
            Some(f) if !crate::panels::is_panel(user_id) => f(user_id).await,
            _ => true,
        }
    }

    /// Hang up on phones whose account lost the permission. Remote phones are checked by their own hooks too.
    pub async fn check_permitted(&self) {
        for conn in self.connected() {
            if !self.permitted(conn.user_id).await {
                self.drop_device(conn.device_id, CODE_SIGNED_OUT, "signed_out");
            }
        }
    }

    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    // ---------------------------------------------------------------- state
    pub fn online(&self, device_id: i64) -> bool {
        lock(&self.conns).contains_key(&device_id)
    }

    pub fn count(&self) -> usize {
        lock(&self.conns).len()
    }

    /// The connected phones, by device id.
    pub fn connected(&self) -> Vec<Arc<Conn>> {
        let mut all: Vec<Arc<Conn>> = lock(&self.conns).values().cloned().collect();
        all.sort_by_key(|c| c.device_id);
        all
    }

    fn notify(&self) {
        if let Some(f) = lock(&self.changed).clone() {
            f();
        }
    }

    pub(crate) fn arbiter(&self) -> &Arbiter {
        &self.arbiter
    }

    pub(crate) fn rooms(&self) -> &Arc<Rooms> {
        &self.rooms
    }

    /// The user a connected phone belongs to.
    pub fn user_of(&self, device_id: i64) -> Option<i64> {
        lock(&self.conns).get(&device_id).map(|c| c.user_id)
    }

    /// Hears when this phone's signalling proxies are to be cut.
    pub(crate) fn cut_signal(&self, device_id: i64) -> broadcast::Receiver<()> {
        let mut all = lock(&self.cuts);
        all.retain(|_, tx| tx.receiver_count() > 0);
        all.entry(device_id).or_insert_with(|| broadcast::channel(1).0).subscribe()
    }

    fn cut(&self, device_id: i64) {
        if let Some(tx) = lock(&self.cuts).remove(&device_id) {
            tx.send(()).ok();
        }
    }

    /// Hang up on a phone.
    pub fn drop_device(&self, device_id: i64, code: u16, reason: &'static str) {
        self.cut(device_id);
        if let Some(conn) = lock(&self.conns).get(&device_id) {
            conn.hang_up(code, reason);
        }
    }

    pub fn drop_user(&self, user_id: i64) {
        for conn in self.connected().iter().filter(|c| c.user_id == user_id) {
            self.cut(conn.device_id);
            conn.hang_up(CODE_SIGNED_OUT, "signed_out");
        }
    }

    // ---------------------------------------------------------------- the account and phone hooks
    /// A password change or reset, a turned-off or deleted account, sign out everywhere.
    pub async fn user_signed_out(&self, user_id: i64) {
        let gone = devices::revoke_user(&self.pool, user_id, None, "account").await.unwrap_or_else(|e| {
            tracing::warn!("intercom: an account's phones could not be signed out: {}", e.text);
            Vec::new()
        });
        self.drop_user(user_id);
        // By id: the account still has its channels, so only this takes each phone out of LiveKit.
        for device in gone {
            self.revoked(device, user_id).await;
        }
        self.rooms.remove_user(user_id).await;
    }

    /// A phone was signed out: close it and take it out of LiveKit, both at once.
    pub async fn revoked(&self, device_id: i64, user_id: i64) {
        self.drop_device(device_id, CODE_SIGNED_OUT, "signed_out");
        self.rooms.remove_device(device_id, user_id).await;
    }

    /// Someone signed out of Relay in a browser: the phones used from that session are signed out of the intercom too (#863).
    pub async fn session_ended(&self, session_key: &str) {
        for device in devices::of_session(&self.pool, session_key).await.unwrap_or_default() {
            self.browser_gone(device).await;
        }
    }

    /// Sign out a phone whose browser no longer belongs to its user. It is told its credential is no good (not that somebody signed it out), so
    /// it signs in again for whoever is signed in there now.
    async fn browser_gone(&self, device_id: i64) {
        match devices::revoke_browser(&self.pool, device_id).await {
            Ok(Some((device, user))) => {
                self.drop_device(device, CODE_BAD_CREDENTIAL, "sign_in_again");
                self.rooms.remove_device(device, user).await;
            }
            Ok(None) => {}
            Err(e) => tracing::warn!("intercom: a phone could not be signed out: {}", e.text),
        }
    }

    /// Tell the phones whether crew can come in from outside, when that changes. `None` hides it.
    pub fn set_remote(&self, online: Option<bool>) {
        let mut now = lock(&self.remote);
        if *now == online {
            return;
        }
        *now = online;
        drop(now);
        let text = Utf8Bytes::from(json!({"type": "remote", "online": online}).to_string());
        for conn in self.connected() {
            self.send_text(conn.device_id, &text);
        }
    }

    /// A member's rights on a channel changed (or, with no user, the channel went).
    pub async fn member_changed(&self, user_id: Option<i64>, channel_id: i64) {
        tokio::join!(self.rooms.member_changed(user_id, channel_id), self.arbiter.member_changed(user_id, channel_id));
    }

    /// Send phones what they may use, within a moment of a change: `users` `None` is every connected phone.
    pub async fn push_config(&self, users: Option<&HashSet<i64>>) {
        let label = store::production(&self.pool).await.unwrap_or_default();
        self.notify();
        // A user's phones are all sent the same words.
        let mut cache: HashMap<i64, Utf8Bytes> = HashMap::new();
        for conn in self.connected() {
            if users.is_some_and(|u| !u.contains(&conn.user_id)) {
                continue;
            }
            let text = match cache.entry(conn.user_id) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    // A read that failed says nothing about their channels: they keep what they have.
                    let Ok(channels) = devices::phone_config(&self.pool, conn.user_id).await else {
                        tracing::warn!("intercom: a phone's channels could not be read");
                        continue;
                    };
                    e.insert(json!({"type": "config", "production": label, "channels": channels}).to_string().into())
                }
            };
            self.send_text(conn.device_id, text);
            if let Some(hooks) = &conn.hooks {
                hooks.changed(conn.phone());
            }
        }
    }

    // ---------------------------------------------------------------- talk leases
    pub(crate) fn send_to(&self, device_id: i64, msg: &Value) {
        if let Some(conn) = lock(&self.conns).get(&device_id) {
            // the phone is going away; its disconnect releases what it held
            conn.post(Out::Text(msg.to_string().into()));
        }
    }

    /// A message already written out, for one going to many phones.
    fn send_text(&self, device_id: i64, text: &Utf8Bytes) {
        if let Some(conn) = lock(&self.conns).get(&device_id) {
            conn.post(Out::Text(text.clone()));
        }
    }

    pub fn activity(&self, channel_id: i64) -> Value {
        let talkers: Vec<Value> = self.arbiter.talkers(channel_id).into_iter().map(|(user_id, name)| json!({"user_id": user_id, "name": name})).collect();
        json!({"type": "activity", "channel": channel_id, "talkers": talkers, "waiting": self.arbiter.waiting(channel_id)})
    }

    /// Tell everyone who listens on the channel who is talking now.
    async fn tell_activity(&self, channel_id: i64) {
        self.notify();
        let mut msg = self.activity(channel_id);
        let rows = store::members(&self.pool, channel_id).await.unwrap_or_default();
        let listeners: HashSet<i64> = rows.iter().filter(|r| r.1 || r.2).map(|r| r.0).collect();
        let hearing: HashSet<i64> = rows.iter().filter(|r| r.2).map(|r| r.0).collect();
        let conns = self.connected();
        msg["listening"] = json!(conns.iter().filter(|c| hearing.contains(&c.user_id)).map(|c| c.user_id).collect::<HashSet<_>>().len());
        let text = Utf8Bytes::from(msg.to_string());
        for c in conns.iter().filter(|c| listeners.contains(&c.user_id)) {
            self.send_text(c.device_id, &text);
        }
    }

    // ---------------------------------------------------------------- the socket
    pub(crate) fn too_many_bad(&self, ip: &str, add: bool) -> bool {
        let now = self.now();
        let mut all = lock(&self.bad);
        let q = all.entry(ip.to_owned()).or_default();
        while q.front().is_some_and(|t| now - t > 60.0) {
            q.pop_front();
        }
        if add {
            q.push_back(now);
        }
        let many = q.len() >= BAD_HELLOS_PER_MIN;
        if q.is_empty() {
            all.remove(ip);
        }
        many
    }

    /// 30 token requests a minute per device (#278), counted across reconnects, so a phone cannot reset its count by opening a new socket. A refusal is
    /// logged once a minute, not per request.
    fn allow_token(&self, device_id: i64) -> bool {
        let now = self.now();
        let mut all = lock(&self.token_times);
        let q = all.entry(device_id).or_default();
        while q.front().is_some_and(|t| now - t > 60.0) {
            q.pop_front();
        }
        if q.len() >= TOKENS_PER_MIN {
            let mut logged = lock(&self.token_logged);
            if now - logged.get(&device_id).copied().unwrap_or(-60.0) >= 60.0 {
                logged.insert(device_id, now);
                tracing::warn!("intercom: phone {device_id} asked for more than {TOKENS_PER_MIN} tokens a minute; refused");
            }
            return false;
        }
        q.push_back(now);
        if all.len() > 2000 {
            let gone: Vec<i64> = all.iter().filter(|(_, v)| v.back().is_none_or(|t| now - t > 60.0)).map(|(k, _)| *k).collect();
            let mut logged = lock(&self.token_logged);
            for k in gone {
                all.remove(&k);
                logged.remove(&k);
            }
        }
        true
    }

    async fn close(ws: &mut WebSocket, code: u16, reason: &'static str) {
        Self::send(ws, Message::Close(Some(CloseFrame { code, reason: reason.into() }))).await;
    }

    /// `false` when the message did not leave: the socket failed, or nothing has been read from it for too long.
    async fn send(ws: &mut WebSocket, msg: Message) -> bool {
        tokio::time::timeout(SEND_WAIT, ws.send(msg)).await.is_ok_and(|sent| sent.is_ok())
    }

    /// Serve one phone's socket until it ends. `ip` is the address it came from, for the bad-sign-in limit; `session` is the Relay sign-in of the
    /// browser it came from, when it has one.
    pub async fn serve(self: &Arc<Self>, ws: WebSocket, ip: &str, session: Option<(i64, String)>) {
        self.serve_with(ws, ip, None, session).await;
    }

    /// The same socket for a phone that came in from outside: `hooks` say who may, and answer what only such a phone sends.
    pub async fn serve_remote(self: &Arc<Self>, ws: WebSocket, ip: &str, hooks: Arc<dyn PhoneHooks>) {
        self.serve_with(ws, ip, Some(hooks), None).await;
    }

    async fn serve_with(self: &Arc<Self>, mut ws: WebSocket, ip: &str, hooks: Option<Arc<dyn PhoneHooks>>, session: Option<(i64, String)>) {
        if self.too_many_bad(ip, false) {
            Self::close(&mut ws, CODE_RATE, "slow_down").await;
            return;
        }
        let Some(auth) = self.hello(&mut ws, ip, hooks.as_deref()).await else { return };
        if let Some((user, key)) = session {
            if user != auth.user_id {
                // Somebody else's credential was left in this browser (#863): it is never theirs to use.
                self.browser_gone(auth.device_id).await;
                Self::close(&mut ws, CODE_BAD_CREDENTIAL, "sign_in_again").await;
                return;
            }
            if devices::bind_session(&self.pool, auth.device_id, &key).await.is_err() {
                Self::close(&mut ws, CODE_TRY_AGAIN, "try_again").await;
                return;
            }
        }
        if let Some(old) = lock(&self.conns).get(&auth.device_id) {
            old.hang_up(CODE_REPLACED, "replaced");
        }
        let via = if hooks.is_some() { "remote" } else { "local" };
        let Ok(session_id) = store::open_session(&self.pool, auth.device_id, auth.user_id, via).await else {
            Self::close(&mut ws, CODE_TRY_AGAIN, "try_again").await;
            return;
        };
        let (tx, mut rx) = mpsc::channel(QUEUE);
        let conn = Arc::new(Conn {
            device_id: auth.device_id,
            user_id: auth.user_id,
            name: auth.user_name.clone(),
            session_id,
            id: self.next.fetch_add(1, Ordering::SeqCst),
            tx,
            full: Notify::new(),
            hung_up: Mutex::default(),
            stats: Mutex::new(json!({})),
            hooks,
        });
        lock(&self.conns).insert(conn.device_id, Arc::clone(&conn));
        self.notify();
        if let Some(hooks) = &conn.hooks {
            hooks.opened(conn.phone()).await;
        }
        let mut reason = "closed";
        match self.welcome(&auth).await {
            Some(welcome) => {
                if Self::send(&mut ws, Message::Text(welcome.to_string().into())).await {
                    reason = self.run(&conn, &mut ws, &mut rx).await;
                }
            }
            None => Self::close(&mut ws, CODE_TRY_AGAIN, "try_again").await,
        }
        let current = {
            let mut all = lock(&self.conns);
            if all.get(&conn.device_id).is_some_and(|c| c.id == conn.id) {
                all.remove(&conn.device_id);
                true
            } else {
                false
            }
        };
        // First: the arbiter may wait on LiveKit, and what the phone held outside must not wait for that.
        if let Some(hooks) = &conn.hooks {
            hooks.closed(conn.phone(), reason);
        }
        if current {
            self.notify();
            self.arbiter.disconnected(conn.device_id).await;
        }
        store::close_session(&self.pool, session_id, conn.device_id, conn.user_id, reason).await.ok();
    }

    async fn hello(&self, ws: &mut WebSocket, ip: &str, hooks: Option<&dyn PhoneHooks>) -> Option<devices::Authenticated> {
        let first = match tokio::time::timeout(HELLO_WAIT, ws.recv()).await {
            Err(_) => {
                Self::close(ws, CODE_TIMEOUT, "timeout").await;
                return None;
            }
            Ok(None | Some(Err(_))) => return None,
            Ok(Some(Ok(m))) => m,
        };
        let data: Option<Value> = match first {
            Message::Text(t) if t.chars().count() <= MAX_MESSAGE => serde_json::from_str(t.as_str()).ok(),
            Message::Text(_) => None,
            _ => return None,
        };
        let mut got = None;
        if let Some(data) = data.as_ref().filter(|d| d.is_object() && d["type"] == "hello") {
            if let Ok(found) = devices::authenticate(&self.pool, &data["credential"]).await { got = found } else {
                Self::close(ws, CODE_TRY_AGAIN, "try_again").await;
                return None;
            }
        }
        if let (Some(hooks), Some(auth)) = (hooks, &got) {
            if let Some(code) = hooks.unavailable() {
                Self::close(ws, code, "link_lost").await; // the phone retries, and keeps its sign-in
                return None;
            }
            if !hooks.allow(Phone { device: auth.device_id, user: auth.user_id, conn: 0 }).await {
                got = None;
            }
        }
        if let (None, Some(auth)) = (hooks, &got) {
            if !self.permitted(auth.user_id).await {
                Self::close(ws, CODE_SIGNED_OUT, "signed_out").await;
                return None;
            }
        }
        // A panel that is not paired yet waits to be added to a channel; that is not somebody guessing.
        if got.is_none() && hooks.is_none() {
            if let Some((panel, key)) = data.as_ref().and_then(|d| d["credential"].as_str()).and_then(crate::panels::parts) {
                self.panels.ask(panel, key);
                Self::close(ws, CODE_BAD_CREDENTIAL, "sign_in_again").await;
                return None;
            }
        }
        if got.is_none() {
            self.too_many_bad(ip, true);
            let chosen = match &data {
                Some(data) => devices::signed_out_by_choice(&self.pool, &data["credential"]).await.unwrap_or(false),
                None => false,
            };
            if chosen {
                Self::close(ws, CODE_SIGNED_OUT, "signed_out").await;
            } else {
                Self::close(ws, CODE_BAD_CREDENTIAL, "sign_in_again").await;
            }
        }
        got
    }

    /// `None` when the channels cannot be read: an empty list would take the phone out of all of them.
    async fn welcome(&self, auth: &devices::Authenticated) -> Option<Value> {
        let channels = devices::phone_config(&self.pool, auth.user_id).await.ok()?;
        let label = store::production(&self.pool).await.unwrap_or_default();
        let activity: serde_json::Map<String, Value> = channels.iter().filter_map(|c| c["id"].as_i64()).map(|id| (id.to_string(), self.activity(id))).collect();
        let mut out = json!({"type": "welcome", "device": {"id": auth.device_id, "name": auth.name}, "org_id": 1, "production": label,
                             "user": {"id": auth.user_id, "name": auth.user_name}, "channels": channels, "rtc_path": "/intercom/rtc", "activity": activity});
        if let Some(online) = *lock(&self.remote) {
            out["remote"] = json!(online);
        }
        if let Some(fresh) = &auth.fresh {
            out["credential"] = json!(fresh); // the phone replaces what it holds
        }
        Some(out)
    }

    /// Read the phone and answer it until the socket ends. Returns why.
    async fn run(&self, conn: &Arc<Conn>, ws: &mut WebSocket, rx: &mut mpsc::Receiver<Out>) -> &'static str {
        loop {
            tokio::select! {
                () = conn.full.notified() => {
                    let asked = *lock(&conn.hung_up);
                    let (code, reason) = asked.unwrap_or((CODE_TRY_AGAIN, "try_again"));
                    Self::close(ws, code, reason).await;
                    return if conn.hooks.is_some() { reason } else { "closed" };
                }
                got = tokio::time::timeout(self.idle.get().copied().unwrap_or(IDLE), ws.recv()) => {
                    let text = match got {
                        Err(_) => {
                            Self::close(ws, CODE_TIMEOUT, "timeout").await;
                            return "timeout";
                        }
                        Ok(None | Some(Err(_) | Ok(Message::Close(_)))) => return "closed",
                        Ok(Some(Ok(Message::Text(t)))) => t,
                        Ok(Some(Ok(_))) => continue, // ping, pong and binary frames are not messages
                    };
                    let longest = conn.hooks.as_ref().map_or(MAX_MESSAGE, |h| h.max_message().max(MAX_MESSAGE));
                    if text.chars().count() > longest {
                        if !Self::send(ws, Message::Text(json!({"type": "error", "text": "Message too large."}).to_string().into())).await {
                            return "closed";
                        }
                        continue;
                    }
                    let Some(data) = serde_json::from_str::<Value>(text.as_str()).ok().filter(Value::is_object) else { continue };
                    if self.handle(conn, &data).await {
                        // What the phone is owed (the sentence that says why) goes out before the hang-up.
                        while let Ok(Out::Text(t)) = rx.try_recv() {
                            if !Self::send(ws, Message::Text(t)).await {
                                break;
                            }
                        }
                        Self::close(ws, CODE_RATE, "slow_down").await;
                        return "slow_down";
                    }
                }
                out = rx.recv() => match out {
                    Some(Out::Text(t)) => {
                        if !Self::send(ws, Message::Text(t)).await {
                            return "closed";
                        }
                    }
                    Some(Out::Close(code, reason)) => {
                        Self::close(ws, code, reason).await;
                        // A remote phone's record says why it was hung up on (the link went, the module was switched off).
                        return if conn.hooks.is_some() { reason } else { "closed" };
                    }
                    None => return "closed",
                },
            }
        }
    }

    /// Answer one message. `true` when the socket is to be closed because of it.
    async fn handle(&self, conn: &Arc<Conn>, data: &Value) -> bool {
        let reply = |msg: Value| self.send_to(conn.device_id, &msg);
        if let Some(hooks) = &conn.hooks {
            // A remote phone reaches LiveKit only through the bridge.
            if data["type"] == "token" {
                reply(json!({"type": "error", "for": "token", "text": "Not available remotely."}));
                return false;
            }
            if let Some(answer) = hooks.handle(conn.phone(), data).await {
                reply(answer);
                return false;
            }
        }
        match data["type"].as_str().unwrap_or("") {
            "ping" => reply(json!({"type": "pong"})),
            "token" => {
                if !self.allow_token(conn.device_id) {
                    reply(json!({"type": "error", "text": "Too many requests. Wait a moment."}));
                    return true;
                }
                match self.rooms.issue(conn.user_id, conn.device_id, &conn.name, &data["channel"]).await {
                    Ok(mut got) => {
                        got["type"] = json!("token");
                        reply(got);
                    }
                    Err(refusal) => reply(json!({"type": "error", "for": "token", "channel": data["channel"], "text": refusal.0})),
                }
            }
            "choice" => {
                let Some(channel) = data["channel"].as_i64().filter(|_| !data["channel"].is_boolean()) else { return false };
                let truthy = |v: &Value| v.as_bool().unwrap_or_else(|| v.as_i64().is_some_and(|i| i != 0) || v.as_str().is_some_and(|s| !s.is_empty()));
                let volume = data.get("volume").cloned().unwrap_or_else(|| json!(100));
                let talk = truthy(&data["talk_selected"]);
                match devices::set_choice(&self.pool, conn.user_id, channel, talk, truthy(&data["listen_selected"]), &volume).await {
                    // Talk selected or cleared: arm or disarm. LiveKit not being up is the watch loop's to settle.
                    Ok(()) => {
                        // Every remote phone of this user follows the same choice.
                        for other in self.connected().iter().filter(|c| c.user_id == conn.user_id) {
                            if let Some(hooks) = &other.hooks {
                                hooks.changed(other.phone());
                            }
                        }
                        if !talk {
                            self.arbiter.unchosen(conn.user_id, channel).await;
                        }
                        drop(self.rooms.apply(conn.user_id, channel).await);
                    }
                    Err(e) => reply(json!({"type": "error", "for": "choice", "text": e.text})),
                }
            }
            "talk.request" => {
                self.arbiter.request(conn.user_id, conn.device_id, &conn.name, &data["channels"], &data["seq"], data["latched"] == json!(true)).await;
            }
            "talk.release" => self.arbiter.release(conn.user_id, conn.device_id, &data["channels"]).await,
            "talk.beat" => self.arbiter.beat(conn.device_id),
            "stats" => *lock(&conn.stats) = clean_stats(data), // the live page picks it up on its next refresh
            _ => {}
        }
        false
    }
}

/// The arbiter's hands: the database, the phones' sockets and LiveKit. Weak, so the arbiter does not keep the presence alive.
struct Fx(std::sync::Weak<Presence>);

impl Effects for Fx {
    fn lookup(&self, user_id: i64, channel_id: i64) -> BoxFuture<'static, (Option<Rights>, Option<ChannelInfo>)> {
        let Some(p) = self.0.upgrade() else { return Box::pin(async { (None, None) }) };
        Box::pin(async move {
            let rights = devices::rights(&p.pool, user_id, channel_id).await.unwrap_or(None);
            let channel = store::channel(&p.pool, channel_id).await.unwrap_or(None);
            (rights, channel)
        })
    }

    fn send(&self, device_id: i64, message: Value) -> BoxFuture<'static, ()> {
        let p = self.0.upgrade();
        Box::pin(async move {
            if let Some(p) = p {
                p.send_to(device_id, &message);
            }
        })
    }

    fn apply(&self, channel_id: i64, user_id: i64, device_id: i64, on: bool) -> BoxFuture<'static, bool> {
        let p = self.0.upgrade();
        Box::pin(async move {
            let Some(p) = p else { return false };
            let done = p.rooms.set_talking(channel_id, user_id, device_id, on).await.is_ok();
            if !done {
                tracing::warn!("intercom: could not switch a talker in LiveKit");
            }
            done
        })
    }

    fn record(&self, kind: &'static str, user_id: i64, device_id: i64, channel_id: Option<i64>, detail: Value) -> BoxFuture<'static, ()> {
        let p = self.0.upgrade();
        Box::pin(async move {
            if let Some(p) = p {
                store::record(&p.pool, kind, user_id, device_id, channel_id, &detail).await.ok();
            }
        })
    }

    fn changed(&self, channel_id: i64) -> BoxFuture<'static, ()> {
        let p = self.0.upgrade();
        Box::pin(async move {
            if let Some(p) = p {
                p.tell_activity(channel_id).await;
            }
        })
    }
}

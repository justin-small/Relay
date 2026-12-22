//! Talk leases and channel priority modes (`arbiter.py`, #274).
//!
//! A phone never publishes on its own say-so: it asks (`talk.request`), Relay checks membership, mutes and the channel's mode, and only then grants a
//! lease, which is what unmutes the phone's armed track. Leases and queues live in memory only: nothing here touches the database on the request path, and
//! after a restart nobody holds one. The decision itself (`decide`, `end`, `promote`) is synchronous and runs under one lock, so two requests can never both
//! take the last place; only the effects (replies, unmuting, the log) are awaited, after the state has changed and the lock is let go.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::future::join_all;
use relay_core::future::BoxFuture;
use serde_json::{json, Value};

use crate::devices::Rights;
use crate::store::ChannelInfo;

/// A phone beats every 2 s while it holds; this long without one and the lease is gone.
pub const BEAT_EXPIRES_S: f64 = 6.0;
pub const LATCH_WARN_S: f64 = 5.0;
/// The longest a held (not latched) talk lasts: a stuck key or button must not keep a microphone open for good.
pub const HELD_LIMIT_S: f64 = 600.0;
pub const REQUESTS_PER_S: usize = 10;
pub const SWEEP_EVERY_S: f64 = 0.5;
/// Channels in one request.
pub const MAX_CHANNELS: usize = 32;

/// What the arbiter's decisions do to the world. The module wires them to the database, the phones' sockets and LiveKit (`Presence::bind`).
pub trait Effects: Send + Sync + 'static {
    /// What the user may do on the channel and how the channel works.
    fn lookup(&self, user_id: i64, channel_id: i64) -> BoxFuture<'static, (Option<Rights>, Option<ChannelInfo>)>;
    /// A message to one phone.
    fn send(&self, device_id: i64, message: Value) -> BoxFuture<'static, ()>;
    /// Unmute or mute that phone's track in LiveKit. `false` when that could not be done.
    fn apply(&self, channel_id: i64, user_id: i64, device_id: i64, on: bool) -> BoxFuture<'static, bool>;
    /// A line in the connection log.
    fn record(&self, kind: &'static str, user_id: i64, device_id: i64, channel_id: Option<i64>, detail: Value) -> BoxFuture<'static, ()>;
    /// Who is talking on a channel changed.
    fn changed(&self, channel_id: i64) -> BoxFuture<'static, ()>;
}

#[derive(Clone, Debug)]
pub struct Lease {
    pub user_id: i64,
    pub device_id: i64,
    pub name: String,
    pub priority: i64,
    pub granted_at: f64,
    pub last_beat: f64,
    pub latched: bool,
    pub latch_seconds: i64,
    pub warned: bool,
}

#[derive(Clone, Debug)]
struct Waiter {
    user_id: i64,
    device_id: i64,
    name: String,
    priority: i64,
    order: u64,
    last_beat: f64,
    latched: bool,
    latch_seconds: i64,
    seq: Value,
}

enum Op {
    Apply(i64, i64, i64, bool),
    Send(i64, Value),
    Record(&'static str, i64, i64, Option<i64>, Value),
}

#[derive(Default)]
struct Ops {
    list: Vec<Op>,
    dirty: HashSet<i64>,
}

impl Ops {
    fn send(&mut self, device: i64, message: Value) {
        self.list.push(Op::Send(device, message));
    }
}

#[derive(Default)]
struct State {
    leases: HashMap<i64, HashMap<i64, Lease>>,
    queues: HashMap<i64, Vec<Waiter>>,
    muted_channels: HashSet<i64>,
    muted_users: HashSet<i64>,
    muted_all: bool,
    rate: HashMap<i64, VecDeque<f64>>,
    flagged: HashSet<i64>,
    order: u64,
    /// `(when, press-to-granted ms)` of the last 500 grants, for the watchdog (#276).
    grants: VecDeque<(f64, f64)>,
}

pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;

fn monotonic() -> Clock {
    let start = std::time::Instant::now();
    Arc::new(move || start.elapsed().as_secs_f64())
}

pub struct Arbiter {
    clock: Clock,
    state: Mutex<State>,
    effects: Mutex<Option<Arc<dyn Effects>>>,
}

impl Default for Arbiter {
    fn default() -> Self {
        Self::new(monotonic())
    }
}

impl Arbiter {
    pub fn new(clock: Clock) -> Self {
        Self { clock, state: Mutex::default(), effects: Mutex::default() }
    }

    pub fn bind(&self, effects: Arc<dyn Effects>) {
        *self.effects.lock().unwrap_or_else(PoisonError::into_inner) = Some(effects);
    }

    fn effects(&self) -> Option<Arc<dyn Effects>> {
        self.effects.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // ------------------------------------------------------------------ views
    /// Who holds a lease on the channel, longest first: `(user id, name)`.
    pub fn talkers(&self, channel_id: i64) -> Vec<(i64, String)> {
        let s = self.state();
        let mut leases: Vec<&Lease> = s.leases.get(&channel_id).map_or_default(|m| m.values().collect());
        leases.sort_by(|a, b| a.granted_at.total_cmp(&b.granted_at));
        leases.iter().map(|l| (l.user_id, l.name.clone())).collect()
    }

    pub fn waiting(&self, channel_id: i64) -> usize {
        self.state().queues.get(&channel_id).map_or(0, Vec::len)
    }

    pub fn holds(&self, channel_id: i64, user_id: i64) -> bool {
        self.state().leases.get(&channel_id).is_some_and(|m| m.contains_key(&user_id))
    }

    /// 1-based place in the line, or 0.
    pub fn position(&self, channel_id: i64, user_id: i64) -> usize {
        self.state().queues.get(&channel_id).and_then(|q| q.iter().position(|w| w.user_id == user_id)).map_or(0, |i| i + 1)
    }

    /// The leases held now: `(channel, lease)`.
    pub fn leases(&self) -> Vec<(i64, Lease)> {
        self.state().leases.iter().flat_map(|(c, m)| m.values().map(|l| (*c, l.clone()))).collect()
    }

    /// Whether the operator has muted everyone, a channel or a user.
    pub fn muted(&self) -> (bool, Vec<i64>, Vec<i64>) {
        let s = self.state();
        let (mut channels, mut users): (Vec<i64>, Vec<i64>) = (s.muted_channels.iter().copied().collect(), s.muted_users.iter().copied().collect());
        channels.sort_unstable();
        users.sort_unstable();
        (s.muted_all, channels, users)
    }

    pub fn reset(&self) {
        let mut s = self.state();
        s.grants.clear();
        s.leases.clear();
        s.queues.clear();
        s.rate.clear();
        s.flagged.clear();
        s.muted_channels.clear();
        s.muted_users.clear();
        s.muted_all = false;
    }

    /// Press-to-granted times (ms) of requests granted since `since` (this arbiter's clock).
    pub fn grant_times(&self, since: f64) -> Vec<f64> {
        self.state().grants.iter().filter(|(at, _)| *at >= since).map(|(_, ms)| *ms).collect()
    }

    pub fn now(&self) -> f64 {
        (self.clock)()
    }

    // ------------------------------------------------------------------ the synchronous core
    fn full(s: &State, ch: i64, channel: &ChannelInfo) -> bool {
        i64::try_from(s.leases.get(&ch).map_or(0, HashMap::len)).unwrap_or(i64::MAX) >= channel.max_talkers
    }

    fn queue_order(s: &mut State, ch: i64) {
        if let Some(q) = s.queues.get_mut(&ch) {
            q.sort_by_key(|w| (w.priority, w.order));
        }
    }

    #[allow(clippy::too_many_arguments, reason = "a grant carries everything the lease records")]
    fn grant(&self, s: &mut State, ch: i64, user_id: i64, device_id: i64, name: &str, priority: i64, latched: bool, channel: &ChannelInfo, seq: &Value, ops: &mut Ops) {
        let now = self.now();
        s.leases.entry(ch).or_default().insert(
            user_id,
            Lease { user_id, device_id, name: name.to_owned(), priority, granted_at: now, last_beat: now, latched, latch_seconds: channel.latch_seconds, warned: false },
        );
        ops.list.push(Op::Apply(ch, user_id, device_id, true));
        ops.send(device_id, json!({"type": "talk.granted", "channel": ch, "seq": seq}));
        ops.dirty.insert(ch);
    }

    fn end(s: &mut State, ch: i64, user_id: i64, ops: &mut Ops, message: Option<Value>) {
        let Some(lease) = s.leases.get_mut(&ch).and_then(|m| m.remove(&user_id)) else { return };
        if s.leases.get(&ch).is_some_and(HashMap::is_empty) {
            s.leases.remove(&ch);
        }
        ops.list.push(Op::Apply(ch, lease.user_id, lease.device_id, false));
        if let Some(mut message) = message {
            message["channel"] = json!(ch);
            ops.send(lease.device_id, message);
        }
        ops.dirty.insert(ch);
    }

    fn drop_waiter(s: &mut State, ch: i64, user_id: i64) -> bool {
        let Some(q) = s.queues.get_mut(&ch) else { return false };
        let Some(at) = q.iter().position(|w| w.user_id == user_id) else { return false };
        q.remove(at);
        if q.is_empty() {
            s.queues.remove(&ch);
        }
        true
    }

    fn tell_positions(s: &State, ch: i64, ops: &mut Ops) {
        for (i, w) in s.queues.get(&ch).into_iter().flatten().enumerate() {
            ops.send(w.device_id, json!({"type": "talk.queued", "channel": ch, "position": i + 1, "seq": w.seq}));
        }
        ops.dirty.insert(ch);
    }

    /// Give free places to the head of the queue. Someone who let go is no longer in it.
    fn promote(&self, s: &mut State, ch: i64, channel: &ChannelInfo, ops: &mut Ops) {
        let mut moved = false;
        while s.queues.get(&ch).is_some_and(|q| !q.is_empty()) && !Self::full(s, ch, channel) {
            let Some(q) = s.queues.get_mut(&ch) else { break };
            let head = q.remove(0);
            if q.is_empty() {
                s.queues.remove(&ch);
            }
            self.grant(s, ch, head.user_id, head.device_id, &head.name, head.priority, head.latched, channel, &head.seq, ops);
            moved = true;
        }
        if moved {
            Self::tell_positions(s, ch, ops);
        }
    }

    /// One channel's answer to one request: `granted`, `queued`, or a refusal reason. Pure state, no awaiting.
    #[allow(clippy::too_many_arguments, reason = "the arguments are separate facts that do not form a type of their own")]
    fn decide(&self, s: &mut State, user_id: i64, device_id: i64, name: &str, ch: i64, rights: Option<Rights>, channel: Option<&ChannelInfo>, latched: bool, seq: &Value, ops: &mut Ops) -> String {
        let deny = |ops: &mut Ops, reason: &str| {
            ops.send(device_id, json!({"type": "talk.denied", "channel": ch, "reason": reason, "seq": seq}));
            reason.to_owned()
        };
        let (Some(rights), Some(channel)) = (rights, channel) else { return deny(ops, "not_allowed") };
        if !rights.can_talk {
            return deny(ops, "not_allowed");
        }
        if s.muted_all || s.muted_channels.contains(&ch) || s.muted_users.contains(&user_id) {
            return deny(ops, "muted");
        }
        let priority = rights.priority;
        let now = self.now();
        if let Some(held) = s.leases.get_mut(&ch).and_then(|m| m.get_mut(&user_id)) {
            // pressing again, or from another phone
            if held.device_id != device_id {
                ops.list.push(Op::Apply(ch, user_id, held.device_id, false));
                ops.send(held.device_id, json!({"type": "talk.released", "channel": ch, "reason": "replaced"}));
                held.device_id = device_id;
            }
            // Said even when nothing moved: the phone may have left the room and come back since the grant.
            ops.list.push(Op::Apply(ch, user_id, device_id, true));
            held.last_beat = now;
            held.latched = latched;
            ops.send(device_id, json!({"type": "talk.granted", "channel": ch, "seq": seq}));
            return "granted".into();
        }
        Self::drop_waiter(s, ch, user_id);
        s.order += 1;
        let me = Waiter { user_id, device_id, name: name.to_owned(), priority, order: s.order, last_beat: now, latched, latch_seconds: channel.latch_seconds, seq: seq.clone() };
        let mode = channel.mode.as_str();
        if !Self::full(s, ch, channel) {
            // others are waiting on a One-at-a-time channel: join the line
            if !(mode == "queue" && s.queues.get(&ch).is_some_and(|q| !q.is_empty())) {
                self.grant(s, ch, user_id, device_id, name, priority, latched, channel, seq, ops);
                return "granted".into();
            }
        } else if mode == "preempt" {
            let victim = s.leases.get(&ch).and_then(|m| m.values().max_by(|a, b| (a.priority, a.granted_at).partial_cmp(&(b.priority, b.granted_at)).unwrap_or(std::cmp::Ordering::Equal))).cloned();
            if let Some(victim) = victim {
                if priority < victim.priority {
                    // strictly higher; equal never pre-empts
                    Self::end(s, ch, victim.user_id, ops, Some(json!({"type": "talk.preempted", "by": name})));
                    ops.list.push(Op::Record("talk_preempted", victim.user_id, victim.device_id, Some(ch), json!({"by": user_id, "by_priority": priority, "priority": victim.priority})));
                    self.grant(s, ch, user_id, device_id, name, priority, latched, channel, seq, ops);
                    return "granted".into();
                }
            }
            ops.list.push(Op::Record("talk_denied", user_id, device_id, Some(ch), json!({"reason": "busy"})));
            return deny(ops, "busy");
        } else if mode == "party" {
            ops.list.push(Op::Record("talk_denied", user_id, device_id, Some(ch), json!({"reason": "full"})));
            return deny(ops, "full");
        }
        // One at a time, channel full or others waiting
        s.queues.entry(ch).or_default().push(me);
        Self::queue_order(s, ch);
        self.promote(s, ch, channel, ops);
        if s.leases.get(&ch).is_some_and(|m| m.contains_key(&user_id)) {
            return "granted".into();
        }
        Self::tell_positions(s, ch, ops);
        "queued".into()
    }

    // ------------------------------------------------------------------ effects
    async fn run(&self, mut ops: Ops) {
        let Some(fx) = self.effects() else { return };
        // Each further round follows a lease that ended because its audio could not be opened, so it runs out of leases and waiters.
        loop {
            let (mut sends, mut applies) = (Vec::new(), Vec::new());
            for op in ops.list {
                match op {
                    Op::Send(device, message) => sends.push(fx.send(device, message)),
                    Op::Apply(ch, user, device, on) => {
                        let done = fx.apply(ch, user, device, on);
                        applies.push(async move { (!done.await && on).then_some((ch, user, device)) });
                    }
                    Op::Record(kind, user, device, ch, detail) => {
                        let fut = fx.record(kind, user, device, ch, detail);
                        tokio::spawn(fut);
                    }
                }
            }
            let (_, applied) = tokio::join!(join_all(sends), join_all(applies));
            for ch in ops.dirty {
                tokio::spawn(fx.changed(ch));
            }
            ops = Ops::default();
            let mut freed = Vec::new();
            {
                let mut s = self.state();
                for (ch, user, device) in applied.into_iter().flatten() {
                    if s.leases.get(&ch).and_then(|m| m.get(&user)).is_some_and(|l| l.device_id == device) {
                        Self::end(&mut s, ch, user, &mut ops, Some(json!({"type": "talk.released", "reason": "no_audio"})));
                        freed.push(ch);
                    }
                }
            }
            if freed.is_empty() {
                return;
            }
            self.promote_into(&fx, freed, &mut ops).await;
        }
    }

    /// Give free places on these channels to the head of each queue. The channel row is needed for its limits; any member's lookup returns it.
    async fn promote_into(&self, fx: &Arc<dyn Effects>, chans: Vec<i64>, ops: &mut Ops) {
        for ch in chans {
            let head = self.state().queues.get(&ch).and_then(|q| q.first()).map(|w| w.user_id);
            let Some(head) = head else { continue };
            let (_, channel) = fx.lookup(head, ch).await;
            if let Some(channel) = channel {
                let mut s = self.state();
                self.promote(&mut s, ch, &channel, ops);
            }
        }
    }

    fn allow(&self, s: &mut State, device_id: i64) -> bool {
        let now = self.now();
        let q = s.rate.entry(device_id).or_default();
        while q.front().is_some_and(|t| now - t >= 1.0) {
            q.pop_front();
        }
        if q.len() >= REQUESTS_PER_S {
            return false;
        }
        q.push_back(now);
        s.flagged.remove(&device_id);
        true
    }

    // ------------------------------------------------------------------ what phones ask
    /// `talk.request`: answer for each channel (each answers independently). Returns `(channel, outcome)` in the order asked.
    pub async fn request(&self, user_id: i64, device_id: i64, name: &str, channels: &Value, seq: &Value, latched: bool) -> Vec<(i64, String)> {
        let started = self.now();
        let mut ops = Ops::default();
        let limited = {
            let mut s = self.state();
            if self.allow(&mut s, device_id) {
                false
            } else {
                ops.send(device_id, json!({"type": "error", "for": "talk", "seq": seq, "text": "Too many requests. Wait a moment."}));
                if s.flagged.insert(device_id) {
                    // logged once per burst, not per refused request
                    ops.list.push(Op::Record("talk_rate_limited", user_id, device_id, None, json!({})));
                }
                true
            }
        };
        if limited {
            self.run(ops).await;
            return Vec::new();
        }
        let Some(list) = channels.as_array().filter(|l| !l.is_empty() && l.len() <= MAX_CHANNELS) else { return Vec::new() };
        let mut wanted: Vec<i64> = Vec::new();
        for c in list {
            if let Some(c) = c.as_i64().filter(|_| !c.is_boolean()) {
                if !wanted.contains(&c) {
                    wanted.push(c);
                }
            }
        }
        let looked = match self.effects() {
            Some(fx) => join_all(wanted.iter().map(|c| fx.lookup(user_id, *c))).await,
            None => Vec::new(),
        };
        let mut out = Vec::new();
        {
            let mut s = self.state();
            for (ch, (rights, channel)) in wanted.iter().zip(looked) {
                let answer = self.decide(&mut s, user_id, device_id, name, *ch, rights, channel.as_ref(), latched, seq, &mut ops);
                out.push((*ch, answer));
            }
        }
        self.run(ops).await;
        if out.iter().any(|(_, a)| a == "granted") {
            // measured to the grant being sent, so LiveKit's unmute is included
            let done = self.now();
            let mut s = self.state();
            s.grants.push_back((done, (done - started) * 1000.0));
            if s.grants.len() > 500 {
                s.grants.pop_front();
            }
        }
        out
    }

    /// `talk.release`: let go on some channels (default: all this phone holds or waits for).
    pub async fn release(&self, user_id: i64, device_id: i64, channels: &Value) {
        let mut ops = Ops::default();
        let touched = {
            let mut s = self.state();
            let mut mine: Vec<i64> = s.leases.iter().filter(|(_, m)| m.get(&user_id).is_some_and(|l| l.device_id == device_id)).map(|(c, _)| *c).collect();
            mine.extend(s.queues.iter().filter(|(_, q)| q.iter().any(|w| w.user_id == user_id && w.device_id == device_id)).map(|(c, _)| *c));
            mine.sort_unstable();
            mine.dedup();
            if let Some(list) = channels.as_array() {
                mine.retain(|c| list.iter().any(|l| l.as_i64() == Some(*c)));
            }
            let mut touched = Vec::new();
            for ch in mine {
                let holding = s.leases.get(&ch).and_then(|m| m.get(&user_id)).is_some_and(|l| l.device_id == device_id);
                if holding {
                    Self::end(&mut s, ch, user_id, &mut ops, None);
                    touched.push(ch);
                } else if Self::drop_waiter(&mut s, ch, user_id) {
                    Self::tell_positions(&s, ch, &mut ops);
                }
            }
            touched
        };
        self.promote_all(touched, ops).await;
    }

    /// `talk.beat`: this phone is still there and still holding.
    pub fn beat(&self, device_id: i64) {
        let now = self.now();
        let mut s = self.state();
        for lease in s.leases.values_mut().flat_map(HashMap::values_mut) {
            if lease.device_id == device_id {
                lease.last_beat = now;
            }
        }
        for w in s.queues.values_mut().flatten() {
            if w.device_id == device_id {
                w.last_beat = now;
            }
        }
    }

    /// Give free places to the head of each queue, then run the effects.
    async fn promote_all(&self, mut chans: Vec<i64>, mut ops: Ops) {
        chans.sort_unstable();
        chans.dedup();
        if let Some(fx) = self.effects() {
            self.promote_into(&fx, chans, &mut ops).await;
        }
        self.run(ops).await;
    }

    /// Talk was cleared on a channel: whatever the user holds or waits for there goes, on every phone of theirs.
    pub async fn unchosen(&self, user_id: i64, channel_id: i64) {
        self.revoke_matching("not_selected", |ch, l| ch == channel_id && l.user_id == user_id).await;
    }

    // ------------------------------------------------------------------ things that happen to a phone or channel
    /// The phone's socket closed: everything it held goes at once.
    pub async fn disconnected(&self, device_id: i64) {
        let mut ops = Ops::default();
        let mut touched = Vec::new();
        {
            let mut s = self.state();
            let held: Vec<(i64, i64)> = s.leases.iter().flat_map(|(c, m)| m.values().filter(|l| l.device_id == device_id).map(|l| (*c, l.user_id))).collect();
            for (ch, user) in held {
                Self::end(&mut s, ch, user, &mut ops, None);
                touched.push(ch);
            }
            let waiting: Vec<(i64, i64)> = s.queues.iter().flat_map(|(c, q)| q.iter().filter(|w| w.device_id == device_id).map(|w| (*c, w.user_id))).collect();
            for (ch, user) in waiting {
                Self::drop_waiter(&mut s, ch, user);
                Self::tell_positions(&s, ch, &mut ops);
            }
            s.rate.remove(&device_id);
            s.flagged.remove(&device_id);
        }
        self.promote_all(touched, ops).await;
    }

    /// A member's rights changed or went, or (`user_id` `None`) the channel did.
    pub async fn member_changed(&self, user_id: Option<i64>, channel_id: i64) {
        let mut ops = Ops::default();
        let Some(user_id) = user_id else {
            {
                let mut s = self.state();
                let users: Vec<i64> = s.leases.get(&channel_id).map_or_default(|m| m.keys().copied().collect());
                for uid in users {
                    Self::end(&mut s, channel_id, uid, &mut ops, Some(json!({"type": "talk.released", "reason": "channel_removed"})));
                }
                s.queues.remove(&channel_id);
            }
            self.run(ops).await;
            return;
        };
        let rights = match self.effects() {
            Some(fx) => fx.lookup(user_id, channel_id).await.0,
            None => None,
        };
        if rights.is_none_or(|r| !r.can_talk) {
            {
                let mut s = self.state();
                Self::end(&mut s, channel_id, user_id, &mut ops, Some(json!({"type": "talk.released", "reason": "rights"})));
                Self::drop_waiter(&mut s, channel_id, user_id);
                Self::tell_positions(&s, channel_id, &mut ops);
            }
            self.promote_all(vec![channel_id], ops).await;
        } else {
            if let Some(held) = self.state().leases.get_mut(&channel_id).and_then(|m| m.get_mut(&user_id)) {
                held.priority = rights.map_or(held.priority, |r| r.priority);
            }
            self.run(ops).await;
        }
    }

    async fn revoke_matching(&self, reason: &str, lease_match: impl Fn(i64, &Lease) -> bool) {
        let mut ops = Ops::default();
        let mut touched = Vec::new();
        {
            let mut s = self.state();
            let hit: Vec<(i64, i64)> = s.leases.iter().flat_map(|(c, m)| m.values().filter(|l| lease_match(*c, l)).map(|l| (*c, l.user_id))).collect();
            for (ch, user) in hit {
                Self::end(&mut s, ch, user, &mut ops, Some(json!({"type": "talk.released", "reason": reason})));
                touched.push(ch);
            }
            // a waiter is matched through the lease it would have held
            let waiting: Vec<(i64, Waiter)> = s.queues.iter().flat_map(|(c, q)| q.iter().map(|w| (*c, w.clone()))).collect();
            for (ch, w) in waiting {
                let as_lease = Lease { user_id: w.user_id, device_id: w.device_id, name: w.name.clone(), priority: w.priority, granted_at: 0.0, last_beat: w.last_beat, latched: w.latched, latch_seconds: w.latch_seconds, warned: false };
                if lease_match(ch, &as_lease) {
                    Self::drop_waiter(&mut s, ch, w.user_id);
                    ops.send(w.device_id, json!({"type": "talk.released", "channel": ch, "reason": reason}));
                    Self::tell_positions(&s, ch, &mut ops);
                }
            }
        }
        self.promote_all(touched, ops).await;
    }

    // Operator overrides (#241): revoke what is affected and refuse new requests until unmuted.
    pub async fn mute_channel(&self, channel_id: i64, on: bool) {
        if on {
            self.state().muted_channels.insert(channel_id);
            self.revoke_matching("muted", |ch, _| ch == channel_id).await;
        } else {
            self.state().muted_channels.remove(&channel_id);
        }
    }

    pub async fn mute_user(&self, user_id: i64, on: bool) {
        if on {
            self.state().muted_users.insert(user_id);
            self.revoke_matching("muted", |_, l| l.user_id == user_id).await;
        } else {
            self.state().muted_users.remove(&user_id);
        }
    }

    pub async fn mute_all(&self, on: bool) {
        self.state().muted_all = on;
        if on {
            self.revoke_matching("muted", |_, _| true).await;
        }
    }

    pub async fn release_all(&self) {
        self.revoke_matching("released_by_operator", |_, _| true).await;
    }

    // ------------------------------------------------------------------ time
    /// Expire leases with no heartbeat and latches past their limit; warn five seconds before a latch ends.
    pub async fn sweep(&self) {
        let now = self.now();
        let mut ops = Ops::default();
        let mut touched = Vec::new();
        {
            let mut s = self.state();
            let leases: Vec<(i64, Lease)> = s.leases.iter().flat_map(|(c, m)| m.values().map(|l| (*c, l.clone()))).collect();
            for (ch, lease) in leases {
                if now - lease.last_beat > BEAT_EXPIRES_S {
                    Self::end(&mut s, ch, lease.user_id, &mut ops, Some(json!({"type": "talk.released", "reason": "expired"})));
                    touched.push(ch);
                } else if !lease.latched && now - lease.granted_at >= HELD_LIMIT_S {
                    Self::end(&mut s, ch, lease.user_id, &mut ops, Some(json!({"type": "talk.released", "reason": "held_limit"})));
                    touched.push(ch);
                } else if lease.latched && lease.latch_seconds > 0 {
                    let left = lease.latch_seconds as f64 - (now - lease.granted_at);
                    if left <= 0.0 {
                        Self::end(&mut s, ch, lease.user_id, &mut ops, Some(json!({"type": "talk.released", "reason": "latch_limit"})));
                        touched.push(ch);
                    } else if left <= LATCH_WARN_S && !lease.warned {
                        if let Some(l) = s.leases.get_mut(&ch).and_then(|m| m.get_mut(&lease.user_id)) {
                            l.warned = true;
                        }
                        let seconds_left = (left + 0.999) as i64;
                        ops.send(lease.device_id, json!({"type": "talk.warning", "channel": ch, "seconds_left": seconds_left}));
                    }
                }
            }
            let stale: Vec<(i64, Waiter)> = s.queues.iter().flat_map(|(c, q)| q.iter().filter(|w| now - w.last_beat > BEAT_EXPIRES_S).map(|w| (*c, w.clone()))).collect();
            for (ch, w) in stale {
                Self::drop_waiter(&mut s, ch, w.user_id);
                ops.send(w.device_id, json!({"type": "talk.released", "channel": ch, "reason": "expired"}));
                Self::tell_positions(&s, ch, &mut ops);
            }
            s.rate.retain(|_, q| q.back().is_some_and(|t| now - t < 1.0));
        }
        if !ops.list.is_empty() {
            self.promote_all(touched, ops).await;
        }
    }
}

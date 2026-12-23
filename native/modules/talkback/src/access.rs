//! Who may read which talkback lane (#97, #843). There are two ways in, and each gives exactly its own lanes:
//!
//! * **Members**: Relay accounts the operator put on a lane, reading signed in on the crew page (HTTPS). What they may read is [`lanes_for`] their account id.
//! * **Guests**: anyone with a lane's PIN, on the viewer port. A PIN is set per lane and kept only as an argon2id hash. A guest POSTs one and gets a random token
//!   in an `HttpOnly` cookie holding the lanes that PIN opens; another PIN adds its lanes. Tokens live in memory: a new PIN drops its lane from every token,
//!   and switching the module off or a restart drops them all.
//!
//! The viewer port is plain HTTP, so a PIN keeps out casual viewers, not someone who can read the network.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::http::{header, HeaderMap};
use rand::RngCore;
use sha2::{Digest, Sha256};
use tokio::sync::watch;

pub const MIN_PIN: usize = 6;
pub const MAX_PIN: usize = 12;
/// The cookie that holds a reader's token.
pub const COOKIE: &str = "relay_talkback";
/// How long a token is good for: a long service day.
pub const TOKEN_LIFE: Duration = Duration::from_hours(12);
/// The most tokens held at once; the one nearest its end goes to make room.
pub const MAX_TOKENS: usize = 256;
/// Wrong PINs are counted over this long.
pub const WINDOW: Duration = Duration::from_mins(5);
/// The most wrong PINs one address may try in a window.
pub const PER_ADDRESS: usize = 5;
/// The most wrong PINs all addresses together may try in a window.
pub const ALL_ADDRESSES: usize = 30;
const TOKEN_BYTES: usize = 32;
const MAX_HASH: usize = 200;

/// Digits only, [`MIN_PIN`] to [`MAX_PIN`] of them.
pub fn valid_pin(pin: &str) -> bool {
    (MIN_PIN..=MAX_PIN).contains(&pin.len()) && pin.bytes().all(|b| b.is_ascii_digit())
}

/// Whether a stored value has the shape of a hash this module wrote.
pub fn is_hash(stored: &str) -> bool {
    stored.len() <= MAX_HASH && stored.starts_with("$argon2id$") && PasswordHash::new(stored).is_ok()
}

fn random<const N: usize>() -> [u8; N] {
    let mut out = [0; N];
    rand::rngs::OsRng.fill_bytes(&mut out);
    out
}

pub fn hash_pin(pin: &str) -> Option<String> {
    let salt = SaltString::encode_b64(&random::<16>()).ok()?;
    Argon2::default().hash_password(pin.as_bytes(), &salt).ok().map(|h| h.to_string())
}

/// Whether `pin` is the one `stored` is the hash of (compared in constant time). With no PIN set it does the same work and says no, so the time an answer takes does
/// not say whether there is one. Slow on purpose: call it off the async runtime.
pub fn verify_pin(pin: &str, stored: Option<&str>) -> bool {
    if let Some(h) = stored.and_then(|s| PasswordHash::new(s).ok()) {
        return Argon2::default().verify_password(pin.as_bytes(), &h).is_ok();
    }
    let _ = hash_pin(pin);
    false
}

/// The lanes whose PIN `pin` is, out of `pins` (lane id to hash). Lanes that share one hash cost one check; with no PIN set it does the work of one check and
/// finds none. Slow on purpose: call it off the async runtime.
pub fn lanes_opened(pin: &str, pins: &BTreeMap<String, String>) -> BTreeSet<String> {
    if pins.is_empty() {
        let _ = verify_pin(pin, None);
    }
    let mut checked: HashMap<&str, bool> = HashMap::new();
    pins.iter()
        .filter(|(_, hash)| *checked.entry(hash.as_str()).or_insert_with(|| verify_pin(pin, Some(hash))))
        .map(|(lane, _)| lane.clone())
        .collect()
}

/// The lanes, out of `lanes` and in their order, that account `user` is a member of.
pub fn lanes_for(members: &BTreeMap<String, BTreeSet<i64>>, lanes: &[String], user: i64) -> Vec<String> {
    lanes.iter().filter(|l| members.get(*l).is_some_and(|m| m.contains(&user))).cloned().collect()
}

/// A token as sent: the SHA-256 of its bytes, which is what is held.
pub type TokenId = [u8; 32];

/// The id of a token written as 64 lower-case hex digits, or `None` for anything else.
pub fn token_id(raw: &str) -> Option<TokenId> {
    if raw.len() != TOKEN_BYTES * 2 || !raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    Some(Sha256::digest(raw.as_bytes()).into())
}

/// The tokens in a request's cookies. A browser may send the name more than once (another path or port set one), so all are tried.
pub fn tokens_in(headers: &HeaderMap) -> impl Iterator<Item = TokenId> + '_ {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .filter(|(name, _)| *name == COOKIE)
        .filter_map(|(_, value)| token_id(value))
}

#[derive(Default)]
struct Held {
    /// Each token's end and the lanes it opens.
    tokens: HashMap<TokenId, (Instant, BTreeSet<String>)>,
    /// Wrong PINs (and ones still being checked) in the window, oldest first. Never more than [`ALL_ADDRESSES`].
    tries: VecDeque<(Instant, IpAddr)>,
}

/// What has happened that may end a member's stream.
#[derive(Clone, Debug, Default)]
pub struct Members {
    /// Goes up when everyone is dropped (the module is switched off).
    dropped: u64,
    /// How many times each account has had all its sign-ins ended.
    signed_out: HashMap<i64, u64>,
    /// The browser sign-ins lately ended, by their key: the newest [`ENDED_KEPT`], far more than end while one stream wakes.
    ended_sessions: VecDeque<String>,
}

const ENDED_KEPT: usize = 256;

impl Members {
    /// What [`Members::ended`] compares for `user`: take it before checking who they are.
    pub fn mark(&self, user: i64) -> (u64, u64) {
        (self.dropped, self.signed_out.get(&user).copied().unwrap_or(0))
    }

    /// Whether `user` was signed out, or everyone dropped, since `mark` was taken.
    pub fn ended(&self, user: i64, mark: (u64, u64)) -> bool {
        self.mark(user) != mark
    }

    /// Whether the browser sign-in named `key` has ended.
    pub fn session_over(&self, key: &str) -> bool {
        self.ended_sessions.iter().any(|k| k == key)
    }
}

/// The guests' tokens, the wrong PINs lately tried, and what open streams wake on.
pub struct Access {
    held: Mutex<Held>,
    /// Counts revocations, so an open stream can wake and a PIN being checked can tell it is out of date.
    revoked: watch::Sender<u64>,
    members: watch::Sender<Members>,
}

impl Default for Access {
    fn default() -> Self {
        Self { held: Mutex::default(), revoked: watch::Sender::new(0), members: watch::Sender::default() }
    }
}

impl Access {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Count a try from `who` before its PIN is checked, so many at once cannot slip past the limit. `Err` is how long to wait.
    pub fn attempt(&self, who: IpAddr, now: Instant) -> Result<(), Duration> {
        let mut h = self.held();
        h.tries.retain(|(at, _)| now.saturating_duration_since(*at) < WINDOW);
        let mine: Vec<Instant> = h.tries.iter().filter(|(_, ip)| *ip == who).map(|(at, _)| *at).collect();
        let oldest = if mine.len() >= PER_ADDRESS {
            mine.first().copied()
        } else if h.tries.len() >= ALL_ADDRESSES {
            h.tries.front().map(|(at, _)| *at)
        } else {
            None
        };
        if let Some(at) = oldest {
            return Err((at + WINDOW).saturating_duration_since(now));
        }
        h.tries.push_back((now, who));
        Ok(())
    }

    /// The PIN was right: that try does not count.
    pub fn forgive(&self, who: IpAddr, at: Instant) {
        let mut h = self.held();
        if let Some(i) = h.tries.iter().position(|t| *t == (at, who)) {
            h.tries.remove(i);
        }
    }

    /// Read before the PINs' hashes are, and given back to [`Access::issue`].
    pub fn generation(&self) -> u64 {
        *self.revoked.borrow()
    }

    /// A new token for `lanes`, taking over what the token `had` opens (which then stops working). `None` if there is no lane to open, or if anything was
    /// dropped since `generation` was read (the PIN that was checked may no longer be the PIN).
    pub fn issue(&self, generation: u64, now: Instant, mut lanes: BTreeSet<String>, had: Option<TokenId>) -> Option<String> {
        if lanes.is_empty() {
            return None;
        }
        let token: String = random::<TOKEN_BYTES>().iter().map(|b| format!("{b:02x}")).collect();
        let id = token_id(&token)?;
        let mut h = self.held();
        if *self.revoked.borrow() != generation {
            return None;
        }
        h.tokens.retain(|_, (until, _)| *until > now);
        if let Some((_, old)) = had.and_then(|t| h.tokens.remove(&t)) {
            lanes.extend(old);
        }
        while h.tokens.len() >= MAX_TOKENS {
            let first = h.tokens.iter().min_by_key(|(_, (until, _))| *until).map(|(id, _)| *id)?;
            h.tokens.remove(&first);
        }
        h.tokens.insert(id, (now + TOKEN_LIFE, lanes));
        Some(token)
    }

    /// The lanes a token opens now.
    pub fn opens(&self, id: &TokenId, now: Instant) -> BTreeSet<String> {
        self.held().tokens.get(id).filter(|(until, _)| *until > now).map_or_default(|(_, lanes)| lanes.clone())
    }

    /// Whether a token opens `lane` now.
    pub fn may(&self, id: &TokenId, lane: &str, now: Instant) -> bool {
        self.held().tokens.get(id).is_some_and(|(until, lanes)| *until > now && lanes.contains(lane))
    }

    /// The first token in the request's cookies that is still good.
    pub fn reader(&self, headers: &HeaderMap, now: Instant) -> Option<TokenId> {
        tokens_in(headers).find(|id| !self.opens(id, now).is_empty())
    }

    /// Take `lane` away from every token (its PIN changed or the lane is gone). A token left with nothing is dropped. Open streams are told at once.
    pub fn revoke_lane(&self, lane: &str) {
        let mut h = self.held();
        h.tokens.retain(|_, (_, lanes)| {
            lanes.remove(lane);
            !lanes.is_empty()
        });
        self.revoked.send_modify(|g| *g += 1);
    }

    /// Drop every token and every member's stream. Open streams are told at once.
    pub fn revoke_all(&self) {
        let mut h = self.held();
        h.tokens.clear();
        self.revoked.send_modify(|g| *g += 1);
        self.members.send_modify(|m| m.dropped += 1);
    }

    pub fn watch(&self) -> watch::Receiver<u64> {
        self.revoked.subscribe()
    }

    /// Who is on a lane may have changed.
    pub fn members_changed(&self) {
        // Nothing in `Members` changes: waking the streams is the whole message, and each looks the lanes up again.
        self.members.send_modify(|_| {});
    }

    /// Every sign-in of `user` has ended: their open streams stop.
    pub fn signed_out(&self, user: i64) {
        self.members.send_modify(|m| *m.signed_out.entry(user).or_default() += 1);
    }

    /// One browser sign-in has ended: the streams it opened stop.
    pub fn session_ended(&self, key: &str) {
        self.members.send_modify(|m| {
            m.ended_sessions.push_back(key.to_owned());
            if m.ended_sessions.len() > ENDED_KEPT {
                m.ended_sessions.pop_front();
            }
        });
    }

    pub fn watch_members(&self) -> watch::Receiver<Members> {
        self.members.subscribe()
    }
}

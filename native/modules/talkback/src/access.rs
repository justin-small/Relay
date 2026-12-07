//! Who may read talkback on the viewer port (#97): one PIN, set by an admin. The PIN is kept only as an argon2id hash. A reader POSTs it once and gets a random token
//! in an `HttpOnly` cookie, which the page's routes and the stream both check. Tokens live in memory: a new PIN, switching the module off or a restart drops them all.
//!
//! The viewer port is plain HTTP, so this keeps out casual viewers, not someone who can read the network.

use std::collections::{HashMap, VecDeque};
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
    tokens: HashMap<TokenId, Instant>,
    /// Wrong PINs (and ones still being checked) in the window, oldest first. Never more than [`ALL_ADDRESSES`].
    tries: VecDeque<(Instant, IpAddr)>,
}

/// The tokens that are good now and the wrong PINs lately tried.
pub struct Access {
    held: Mutex<Held>,
    /// Counts revocations, so an open stream can wake and a PIN being checked can tell it is out of date.
    revoked: watch::Sender<u64>,
}

impl Default for Access {
    fn default() -> Self {
        Self { held: Mutex::default(), revoked: watch::Sender::new(0) }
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

    /// Read before the PIN's hash is, and given back to [`Access::issue`].
    pub fn generation(&self) -> u64 {
        *self.revoked.borrow()
    }

    /// A new token, or `None` if everyone was dropped since `generation` was read (the PIN that was checked is no longer the PIN).
    pub fn issue(&self, generation: u64, now: Instant) -> Option<String> {
        let token: String = random::<TOKEN_BYTES>().iter().map(|b| format!("{b:02x}")).collect();
        let id = token_id(&token)?;
        let mut h = self.held();
        if *self.revoked.borrow() != generation {
            return None;
        }
        h.tokens.retain(|_, until| *until > now);
        while h.tokens.len() >= MAX_TOKENS {
            let first = h.tokens.iter().min_by_key(|(_, until)| **until).map(|(id, _)| *id)?;
            h.tokens.remove(&first);
        }
        h.tokens.insert(id, now + TOKEN_LIFE);
        Some(token)
    }

    pub fn good(&self, id: &TokenId, now: Instant) -> bool {
        self.held().tokens.get(id).is_some_and(|until| *until > now)
    }

    /// The first good token in the request's cookies.
    pub fn reader(&self, headers: &HeaderMap, now: Instant) -> Option<TokenId> {
        tokens_in(headers).find(|id| self.good(id, now))
    }

    /// Drop every token. Open streams are told at once.
    pub fn revoke_all(&self) {
        let mut h = self.held();
        h.tokens.clear();
        self.revoked.send_modify(|g| *g += 1);
    }

    pub fn watch(&self) -> watch::Receiver<u64> {
        self.revoked.subscribe()
    }
}

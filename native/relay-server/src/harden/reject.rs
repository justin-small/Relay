//! The rejected-request log (#691): what was refused, from whom, where and when, with a counter per kind. Kept in memory (the last
//! few hundred) and written to the tracing log; the Security page reads it. The path is logged without its query (a token can be
//! in it) and cut short.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tokio::sync::watch;

const KEEP: usize = 500;
const PATH_MAX: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    Lockout,
    BadHost,
    BadOrigin,
    TooLarge,
    RateLimited,
    SlowHeader,
    SlowBody,
    TooManyConnections,
}

impl Why {
    pub const ALL: [Why; 8] = [Why::Lockout, Why::BadHost, Why::BadOrigin, Why::TooLarge, Why::RateLimited, Why::SlowHeader, Why::SlowBody, Why::TooManyConnections];

    pub fn name(self) -> &'static str {
        match self {
            Why::Lockout => "lockout",
            Why::BadHost => "bad_host",
            Why::BadOrigin => "bad_origin",
            Why::TooLarge => "too_large",
            Why::RateLimited => "rate_limited",
            Why::SlowHeader => "slow_header",
            Why::SlowBody => "slow_body",
            Why::TooManyConnections => "too_many_connections",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Why::Lockout => "Sign-in locked out",
            Why::BadHost => "Unknown Host header",
            Why::BadOrigin => "Cross-site request",
            Why::TooLarge => "Body too large",
            Why::RateLimited => "Rate limited",
            Why::SlowHeader => "Slow or oversize headers",
            Why::SlowBody => "Stalled body",
            Why::TooManyConnections => "Too many connections",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub why: Why,
    pub peer: String,
    pub path: String,
    pub at: u64,
}

pub struct Rejections {
    inner: Mutex<Inner>,
    total: watch::Sender<u64>,
}

#[derive(Default)]
struct Inner {
    recent: VecDeque<Entry>,
    counts: BTreeMap<Why, u64>,
}

impl Default for Rejections {
    fn default() -> Self {
        Self { inner: Mutex::default(), total: watch::channel(0).0 }
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Rejections {
    pub fn record(&self, why: Why, peer: &str, path: &str) {
        let path: String = path.split('?').next().unwrap_or("").chars().take(PATH_MAX).collect();
        tracing::warn!(kind = why.name(), peer, path = %path, "request refused");
        {
            let mut inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            *inner.counts.entry(why).or_insert(0) += 1;
            if inner.recent.len() >= KEEP {
                inner.recent.pop_front();
            }
            inner.recent.push_back(Entry { why, peer: peer.to_owned(), path, at: now() });
        }
        self.total.send_modify(|n| *n += 1);
    }

    pub fn count(&self, why: Why) -> u64 {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).counts.get(&why).copied().unwrap_or(0)
    }

    /// Who was last refused for this reason, when that was within `seconds`.
    pub fn lately(&self, why: Why, seconds: u64) -> Option<String> {
        let since = now().saturating_sub(seconds);
        let inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.recent.iter().rev().take_while(|e| e.at >= since).find(|e| e.why == why).map(|e| e.peer.clone())
    }

    pub fn total(&self) -> u64 {
        *self.total.borrow()
    }

    /// A receiver that changes whenever something is refused: a test (or the page) waits on it instead of sleeping.
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.total.subscribe()
    }

    /// The counters and the newest `limit` entries, newest first.
    pub fn describe(&self, limit: usize) -> Value {
        let inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let counts: Vec<Value> = Why::ALL.iter().map(|w| json!({"kind": w.name(), "label": w.label(), "count": inner.counts.get(w).copied().unwrap_or(0)})).collect();
        let recent: Vec<Value> = inner
            .recent
            .iter()
            .rev()
            .take(limit)
            .map(|e| json!({"kind": e.why.name(), "label": e.why.label(), "peer": e.peer, "path": e.path, "at": e.at}))
            .collect();
        json!({"total": inner.counts.values().sum::<u64>(), "counts": counts, "recent": recent})
    }
}

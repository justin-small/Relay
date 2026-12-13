//! How often one person may ask: a sliding minute per person, so a looping client cannot drive the gear without end.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(60);
/// The most people remembered at once.
const PEOPLE: usize = 500;

pub struct Limit {
    per_minute: usize,
    seen: Mutex<BTreeMap<i64, VecDeque<Instant>>>,
}

impl Limit {
    pub fn new(per_minute: usize) -> Self {
        Self { per_minute, seen: Mutex::default() }
    }

    /// Count one request from `user`; false when they have had their share of the last minute.
    pub fn allow(&self, user: i64) -> bool {
        self.allow_at(user, Instant::now())
    }

    pub fn allow_at(&self, user: i64, now: Instant) -> bool {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.len() >= PEOPLE && !seen.contains_key(&user) {
            seen.retain(|_, times| times.back().is_some_and(|t| now.duration_since(*t) < WINDOW));
        }
        let times = seen.entry(user).or_default();
        while times.front().is_some_and(|t| now.duration_since(*t) >= WINDOW) {
            times.pop_front();
        }
        if times.len() >= self.per_minute {
            return false;
        }
        times.push_back(now);
        true
    }
}

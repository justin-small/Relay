//! The shared rate table (#691): a sliding window per key, where a key is a class plus a peer address or an account name. One
//! table for every listener, so an address cannot get a fresh allowance by trying another port.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::limits::{Class, Rate};

/// Keys kept before the idle ones are swept.
const SWEEP_AT: usize = 8192;

#[derive(Default)]
pub struct RateTable {
    hits: Mutex<HashMap<(Class, String), VecDeque<Instant>>>,
}

impl RateTable {
    /// Would one more event for `key` pass? `None` when it does, else how long until it would. Does not count it.
    pub fn check(&self, class: Class, key: &str, rate: Rate, now: Instant) -> Option<Duration> {
        let mut hits = self.hits.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let queue = hits.get_mut(&(class, key.to_owned()))?;
        Self::trim(queue, rate.window, now);
        if queue.len() < rate.count as usize {
            return None;
        }
        let oldest = *queue.front()?;
        Some(rate.window.saturating_sub(now.saturating_duration_since(oldest)).max(Duration::from_secs(1)))
    }

    /// Count one event. Returns `Some(wait)` when it was over the limit (it is still counted only up to the limit, so a flood cannot
    /// push its own release further away).
    pub fn hit(&self, class: Class, key: &str, rate: Rate, now: Instant) -> Option<Duration> {
        let mut hits = self.hits.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if hits.len() >= SWEEP_AT {
            hits.retain(|_, q| q.back().is_some_and(|t| now.saturating_duration_since(*t) < Duration::from_secs(3600)));
        }
        let queue = hits.entry((class, key.to_owned())).or_default();
        Self::trim(queue, rate.window, now);
        if queue.len() >= rate.count as usize {
            let oldest = *queue.front()?;
            return Some(rate.window.saturating_sub(now.saturating_duration_since(oldest)).max(Duration::from_secs(1)));
        }
        queue.push_back(now);
        None
    }

    fn trim(queue: &mut VecDeque<Instant>, window: Duration, now: Instant) {
        while queue.front().is_some_and(|t| now.saturating_duration_since(*t) >= window) {
            queue.pop_front();
        }
    }

    pub fn keys(&self) -> usize {
        self.hits.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nth_plus_one_event_in_a_window_is_refused_and_the_window_slides() {
        let table = RateTable::default();
        let rate = Rate::new(3, 10);
        let t0 = Instant::now();
        for i in 0..3 {
            assert!(table.hit(Class::Login, "a", rate, t0 + Duration::from_secs(i)).is_none());
        }
        assert!(table.hit(Class::Login, "a", rate, t0 + Duration::from_secs(3)).is_some());
        assert!(table.hit(Class::Login, "b", rate, t0 + Duration::from_secs(3)).is_none(), "another key has its own allowance");
        assert!(table.hit(Class::Token, "a", rate, t0 + Duration::from_secs(3)).is_none(), "another class has its own allowance");
        assert!(table.hit(Class::Login, "a", rate, t0 + Duration::from_secs(10)).is_none(), "the first event has left the window");
    }
}

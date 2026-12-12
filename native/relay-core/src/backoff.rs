//! The pause between tries at a dropped connection. It grows through a list of waits and starts over only after a
//! connection that stayed up, so a server that accepts and closes at once is not tried again every second. A little is
//! added at random so that many links do not come back in step.

use std::hash::{BuildHasher, RandomState};
use std::time::Duration;

/// A try that lasted this long was a working connection: the next pause is the first one again.
pub const HEALTHY: Duration = Duration::from_secs(10);

/// Where one link is in its list of waits.
#[derive(Debug, Default)]
pub struct Backoff {
    attempt: usize,
}

impl Backoff {
    /// How long to pause after a try that lasted `up`: the next of `waits` (the last repeats), plus up to a fifth.
    pub fn pause(&mut self, waits: &[Duration], up: Duration) -> Duration {
        if up >= HEALTHY {
            self.attempt = 0;
        }
        let wait = waits.get(self.attempt.min(waits.len().saturating_sub(1))).copied().unwrap_or(Duration::from_secs(1));
        self.attempt = self.attempt.saturating_add(1);
        wait + jitter(wait / 5)
    }
}

/// Anything from nothing to `most`; std's hasher keys are random, which is random enough to spread retries.
fn jitter(most: Duration) -> Duration {
    let nanos = u64::try_from(most.as_nanos()).unwrap_or(u64::MAX);
    Duration::from_nanos(RandomState::new().hash_one(0_u8) % nanos.saturating_add(1))
}

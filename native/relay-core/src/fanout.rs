//! Compute once, send to many: one producer per key, alive only while somebody is subscribed, publishing its latest value on a `watch`
//! channel. A live feed with many screens then reads the database and writes its JSON once, not once per screen.
//!
//! A frame that carries the time of day must not be replayed to a late reader: that reader makes its own first frame and uses [`Sent`]
//! to leave out the shared one that says the same.

use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use tokio::sync::watch;
use tokio::time::Instant;

pub struct Fanout<K, T = Bytes> {
    live: Mutex<HashMap<K, watch::Sender<Option<T>>>>,
}

impl<K, T> Default for Fanout<K, T> {
    fn default() -> Self {
        Self { live: Mutex::new(HashMap::new()) }
    }
}

impl<K, T> Fanout<K, T>
where
    K: Eq + Hash + Clone + Send + 'static,
    T: Send + Sync + 'static,
{
    fn live(&self) -> MutexGuard<'_, HashMap<K, watch::Sender<Option<T>>>> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Listen to `key`, starting `produce` if nobody else is listening. The receiver's first `changed` is the latest value, if there is
    /// one. The producer is dropped when the last receiver is; when it returns by itself, its receivers see the channel close.
    pub fn subscribe<F, Fut>(self: &Arc<Self>, key: K, produce: F) -> watch::Receiver<Option<T>>
    where
        F: FnOnce(watch::Sender<Option<T>>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let mut live = self.live();
        if let Some(tx) = live.get(&key) {
            let mut rx = tx.subscribe();
            rx.mark_changed();
            return rx;
        }
        let (tx, rx) = watch::channel(None);
        live.insert(key.clone(), tx.clone());
        drop(live);
        let (all, work) = (Arc::clone(self), produce(tx.clone()));
        tokio::spawn(async move {
            // Removed on the way out however that is, a producer's panic included, or later listeners would join a dead feed.
            let held = Held { all, key, tx };
            tokio::pin!(work);
            loop {
                tokio::select! {
                    () = &mut work => break,
                    () = held.tx.closed() => {
                        // Under the lock, so nobody can subscribe between the count and the removal.
                        let mut live = held.all.live();
                        if held.tx.receiver_count() == 0 {
                            live.remove(&held.key);
                            return;
                        }
                    }
                }
            }
        });
        rx
    }

    /// How many producers are running.
    pub fn len(&self) -> usize {
        self.live().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A running producer's entry, taken out of the map when its task ends.
struct Held<K: Eq + Hash, T> {
    all: Arc<Fanout<K, T>>,
    key: K,
    tx: watch::Sender<Option<T>>,
}

impl<K: Eq + Hash, T> Drop for Held<K, T> {
    fn drop(&mut self) {
        let mut live = self.all.live.lock().unwrap_or_else(PoisonError::into_inner);
        if live.get(&self.key).is_some_and(|held| held.same_channel(&self.tx)) {
            live.remove(&self.key);
        }
    }
}

/// The next value, or `None` once the producer has ended. Safe to drop in a `select!`: nothing is lost.
pub async fn next<T: Clone>(rx: &mut watch::Receiver<Option<T>>) -> Option<T> {
    loop {
        rx.changed().await.ok()?;
        if let Some(value) = rx.borrow_and_update().clone() {
            return Some(value);
        }
    }
}

/// A finished frame and what it says, without the parts that move by themselves (the time of day).
#[derive(Clone)]
pub struct Framed {
    pub sig: Arc<str>,
    pub frame: Bytes,
}

/// What one reader was last sent. A reader that is given its own first frame (so the time in it is current) uses this to leave out the
/// shared one that says the same.
pub struct Sent {
    sig: Arc<str>,
    at: Instant,
}

impl Sent {
    pub fn new(first: &Framed) -> Self {
        Self { sig: Arc::clone(&first.sig), at: Instant::now() }
    }

    /// Whether to send `next`: not when it says what was sent less than `within` ago.
    pub fn wants(&mut self, next: &Framed, within: Duration) -> bool {
        if self.sig == next.sig && self.at.elapsed() < within {
            return false;
        }
        *self = Self::new(next);
        true
    }
}

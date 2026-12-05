//! A value that is slow to read, shared by everyone who asks for it within a short time (#784): the list of sound cards, which
//! takes the system tens of milliseconds and was read on a runtime worker for every request.

use std::time::{Duration, Instant};

/// The last value read and when. Callers that arrive while it is being read wait for that read instead of starting their own.
pub struct Fresh<T> {
    last: tokio::sync::Mutex<Option<(Instant, T)>>,
}

impl<T> Default for Fresh<T> {
    fn default() -> Self {
        Self { last: tokio::sync::Mutex::new(None) }
    }
}

impl<T: Clone + Default + Send + 'static> Fresh<T> {
    /// The value, read with `read` on the blocking pool when the last one is `max_age` old or older. A read that panics gives
    /// the default and is not kept.
    pub async fn get(&self, max_age: Duration, read: impl FnOnce() -> T + Send + 'static) -> T {
        let mut last = self.last.lock().await;
        if let Some((_, value)) = last.as_ref().filter(|(at, _)| at.elapsed() < max_age) {
            return value.clone();
        }
        match tokio::task::spawn_blocking(read).await {
            Ok(value) => {
                *last = Some((Instant::now(), value.clone()));
                value
            }
            Err(e) => {
                tracing::warn!("a background read failed: {e}");
                T::default()
            }
        }
    }
}

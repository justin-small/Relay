//! The module's mutex: one that recovers from poisoning.
//!
//! What these locks guard (numbers, lists, handles) is replaced whole or is fine half-updated, so a panic while one was held must not stop
//! that part of NDI until Relay is restarted.

use std::sync::{LockResult, MutexGuard, PoisonError};

#[derive(Debug, Default)]
pub struct Mutex<T>(std::sync::Mutex<T>);

impl<T> Mutex<T> {
    pub fn new(value: T) -> Mutex<T> {
        Mutex(std::sync::Mutex::new(value))
    }

    /// Never `Err`: the signature is `std`'s, so a guard can still go to a `Condvar`.
    pub fn lock(&self) -> LockResult<MutexGuard<'_, T>> {
        Ok(self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_while_it_was_held_does_not_lose_the_lock() {
        let m = Mutex::new(1);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = m.lock();
            panic!("while held");
        }));
        assert!(panicked.is_err());
        assert_eq!(m.lock().map(|g| *g).ok(), Some(1));
    }
}

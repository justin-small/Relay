//! The shared slow read behind the sound card list (#784).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use relay_audio::fresh::Fresh;

const LONG: Duration = Duration::from_secs(60);

fn counting(reads: &Arc<AtomicUsize>) -> impl FnOnce() -> usize + Send + 'static {
    let reads = Arc::clone(reads);
    move || reads.fetch_add(1, Ordering::SeqCst) + 1
}

#[tokio::test]
async fn callers_close_together_share_one_read_and_an_old_value_is_read_again() {
    let (fresh, reads) = (Arc::new(Fresh::<usize>::default()), Arc::new(AtomicUsize::new(0)));
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..50 {
        let (fresh, read) = (Arc::clone(&fresh), counting(&reads));
        tasks.spawn(async move { fresh.get(LONG, read).await });
    }
    while let Some(got) = tasks.join_next().await {
        assert_eq!(got.unwrap(), 1);
    }
    assert_eq!(fresh.get(LONG, counting(&reads)).await, 1);
    assert_eq!(fresh.get(Duration::ZERO, counting(&reads)).await, 2);
    assert_eq!(reads.load(Ordering::SeqCst), 2);
}

/// On a one-thread runtime, a read on the runtime's own thread would never let the task it waits for run.
#[tokio::test]
async fn the_read_does_not_hold_the_runtime() {
    let (said, hear) = mpsc::channel();
    tokio::spawn(async move { said.send(()) });
    let ran = Fresh::<bool>::default().get(LONG, move || hear.recv_timeout(Duration::from_secs(5)).is_ok()).await;
    assert!(ran, "another task ran while the value was being read");
}

#[tokio::test]
async fn a_read_that_panics_is_not_kept() {
    let fresh = Fresh::<usize>::default();
    assert_eq!(fresh.get(LONG, || panic!("no sound system")).await, 0);
    assert_eq!(fresh.get(LONG, || 7).await, 7);
}

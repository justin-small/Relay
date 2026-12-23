//! One producer per key however many listen, gone when nobody does.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use relay_core::fanout::{next, Fanout, Framed, Sent};
use tokio::sync::{oneshot, watch};

/// Says when it is dropped, which is how a producer is seen to stop.
struct Gone(Option<oneshot::Sender<()>>);

impl Drop for Gone {
    fn drop(&mut self) {
        if let Some(tx) = self.0.take() {
            tx.send(()).ok();
        }
    }
}

async fn forever(out: watch::Sender<Option<u32>>, _gone: Gone) {
    out.send_replace(Some(7));
    std::future::pending::<()>().await;
}

#[tokio::test]
async fn listeners_share_one_producer_which_stops_after_the_last() {
    let fanout: Arc<Fanout<u8, u32>> = Arc::default();
    let started = Arc::new(AtomicUsize::new(0));
    let (stopped, mut on_stop) = oneshot::channel();
    let mut first = fanout.subscribe(1, |out| {
        started.fetch_add(1, Ordering::SeqCst);
        forever(out, Gone(Some(stopped)))
    });
    assert_eq!(next(&mut first).await, Some(7));
    let mut late = fanout.subscribe(1, |out| {
        started.fetch_add(1, Ordering::SeqCst);
        forever(out, Gone(None))
    });
    assert_eq!(next(&mut late).await, Some(7), "a late listener is given the latest at once");
    assert_eq!((started.load(Ordering::SeqCst), fanout.len()), (1, 1));

    drop(first);
    drop(late);
    tokio::time::timeout(Duration::from_secs(5), &mut on_stop).await.expect("the producer stops").expect("by being dropped");
    assert!(fanout.is_empty());
}

#[tokio::test]
async fn a_producer_that_ends_closes_its_listeners_and_is_started_again() {
    let fanout: Arc<Fanout<u8, u32>> = Arc::default();
    let mut rx = fanout.subscribe(1, |_| async {});
    assert_eq!(next(&mut rx).await, None);
    let mut again = fanout.subscribe(1, |out| forever(out, Gone(None)));
    assert_eq!(next(&mut again).await, Some(7));
}

#[tokio::test(start_paused = true)]
async fn a_reader_is_not_sent_the_same_thing_twice_in_a_row_within_the_window() {
    let frame = |sig: &str| Framed { sig: Arc::from(sig), frame: bytes::Bytes::new() };
    let window = Duration::from_secs(1);
    let mut sent = Sent::new(&frame("a"));
    assert!(!sent.wants(&frame("a"), window));
    assert!(sent.wants(&frame("b"), window));
    tokio::time::advance(window).await;
    assert!(sent.wants(&frame("b"), window), "a repeat after the window is a heartbeat");
}

#[tokio::test]
async fn a_producer_that_panics_does_not_leave_a_dead_feed() {
    let fanout: Arc<Fanout<u8, u32>> = Arc::default();
    let mut rx = fanout.subscribe(1, |_| async { panic!("the producer failed") });
    assert_eq!(next(&mut rx).await, None);
    let mut again = fanout.subscribe(1, |out| forever(out, Gone(None)));
    assert_eq!(next(&mut again).await, Some(7));
}

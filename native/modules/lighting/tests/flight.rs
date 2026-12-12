#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! One read at a time: callers that arrive while a lighting program is being read share the answer.

use std::sync::atomic::{AtomicUsize, Ordering};

use relay_module_lighting::backend::{BackendError, Flight};

async fn read(flight: &Flight, reads: &AtomicUsize, answer: Result<(), BackendError>) -> Result<(), BackendError> {
    flight
        .run(async {
            reads.fetch_add(1, Ordering::SeqCst);
            // Stay in the air long enough for the other callers to arrive.
            tokio::task::yield_now().await;
            answer
        })
        .await
}

#[tokio::test]
async fn callers_that_arrive_during_a_read_share_its_answer_and_later_ones_read_again() {
    let (flight, reads) = (Flight::default(), AtomicUsize::new(0));
    let down = Err(BackendError::new("Not there."));
    let got = tokio::join!(read(&flight, &reads, down.clone()), read(&flight, &reads, Ok(())), read(&flight, &reads, Ok(())));
    assert_eq!(got, (down.clone(), down.clone(), down), "a failure is shared too, so it costs one wait");
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert_eq!(read(&flight, &reads, Ok(())).await, Ok(()), "a caller afterwards is not given the old answer");
    assert_eq!(reads.load(Ordering::SeqCst), 2);
}

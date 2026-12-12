//! Reconnect pauses grow until a connection stays up.

use std::time::Duration;

use relay_core::backoff::{Backoff, HEALTHY};

#[test]
fn backoff_grows_to_its_last_wait_and_starts_over_only_after_a_healthy_connection() {
    let waits = [1, 4, 16].map(Duration::from_secs);
    let mut backoff = Backoff::default();
    let mut pause = |up| {
        let got = backoff.pause(&waits, up);
        // Each pause is a listed wait plus at most a fifth.
        *waits.iter().find(|w| got >= **w && got <= **w + **w / 5).unwrap()
    };
    let short = Duration::from_millis(5); // accepted, then closed at once
    assert_eq!([pause(short), pause(short), pause(short), pause(short)], [waits[0], waits[1], waits[2], waits[2]]);
    assert_eq!(pause(HEALTHY), waits[0]);
    assert_eq!(pause(short), waits[1]);
}

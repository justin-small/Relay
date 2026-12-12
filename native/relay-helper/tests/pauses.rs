#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The pauses between the helper's tries at Relay.

use std::time::Duration;

use relay_helper::client::pauses;

#[test]
fn a_connection_relay_closes_at_once_is_retried_more_slowly_and_one_that_stayed_up_starts_over() {
    let secs = Duration::from_secs;
    let mut pause = secs(1);
    let mut taken = Vec::new();
    for up in [0, 0, 0, 0, 0, 0, 0, 60, 0] {
        let (now, next) = pauses(pause, secs(up));
        taken.push(now.as_secs());
        pause = next;
    }
    assert_eq!(taken, [1, 2, 4, 8, 16, 30, 30, 1, 2]);
}

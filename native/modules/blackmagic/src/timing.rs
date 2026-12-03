//! The waits the module uses; a test makes them milliseconds. The defaults are what the Python module used.

use std::time::{Duration, Instant};
use std::sync::OnceLock;

#[derive(Clone, Debug)]
pub struct Timing {
    /// A switcher that says nothing for this long is dropped and asked again.
    pub atem_quiet: Duration,
    /// A switcher's packet is sent again after this long unanswered.
    pub atem_resend: Duration,
    /// A text device that says nothing for this long is dropped.
    pub text_quiet: Duration,
    /// How long a connection to a text device may take.
    pub connect: Duration,
    /// How often a text link looks at its connection (a ping, the deck's slot question, a quiet link).
    pub text_tick: Duration,
    /// Each wait after a failed session is the next of these, then the last again.
    pub backoff: [Duration; 5],
    /// The refind loop looks at the devices this often.
    pub refind_poll: Duration,
    /// How often the switchers' video channel refs are read from core, for the tally.
    pub channel_poll: Duration,
    /// Not connected this long: look for it by its unique id.
    pub refind_after: f64,
    /// And not more often than this per device.
    pub refind_every: f64,
    /// How long the deck waits between its questions about a slot, as a multiple of the Python seconds (1.0 normally).
    pub scale: f64,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            atem_quiet: Duration::from_secs(5),
            atem_resend: Duration::from_millis(60),
            text_quiet: Duration::from_secs(30),
            connect: Duration::from_secs(5),
            text_tick: Duration::from_secs(1),
            backoff: [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(4), Duration::from_secs(8), Duration::from_secs(15)],
            refind_poll: Duration::from_secs(5),
            channel_poll: Duration::from_secs(2),
            refind_after: 20.0,
            refind_every: 60.0,
            scale: 1.0,
        }
    }
}

fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

/// Seconds on a clock that only goes forward (Python's `time.monotonic`), from the first time it is asked.
pub fn mono() -> f64 {
    start().elapsed().as_secs_f64() + 1.0e6
}

//! What tells a computer or converter that sends NDI, for a search of the network ([`relay_core::finds`]).

use relay_core::finds::{Clue, Setup, Sign};

/// Relay lists every NDI source by itself once the module is on, so there is nothing to add.
pub const SIGNS: &[Sign] = &[Sign {
    id: "source",
    what: "NDI video source",
    probes: &[],
    clues: &[(Clue::Announces("_ndi._tcp"), 95), (Clue::Announces("_birddog._tcp"), 90)],
    setup: Setup::SwitchOn,
    fields: &[],
}];

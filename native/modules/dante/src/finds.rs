//! What tells a Dante device, for a search of the network ([`relay_core::finds`]).

use relay_core::finds::{Clue, Setup, Sign};

/// Relay lists every Dante device by itself once the module is on, so there is nothing to add.
pub const SIGNS: &[Sign] = &[Sign {
    id: "device",
    what: "Dante audio device",
    probes: &[],
    clues: &[(Clue::Announces("_netaudio-arc._udp"), 95), (Clue::Announces("_netaudio-cmc._udp"), 90), (Clue::Maker("Audinate"), 80)],
    setup: Setup::SwitchOn,
    fields: &[],
}];

//! What tells an Art-Net node, for a search of the network ([`relay_core::finds`]).

use relay_core::finds::{Adopt, Answer, Found, Probe, Setup, Sign, Way};
use serde_json::{json, Value};

use crate::packet;

const MOST_TARGETS: usize = 16;

pub const SIGNS: &[Sign] = &[Sign {
    id: "node",
    what: "Art-Net lighting node",
    probes: &[Probe { way: Way::Same(packet::ARTNET_PORT), ask: packet::art_poll, reads: read }],
    clues: &[],
    setup: Setup::Add,
    fields: &[],
}];

fn read(got: &[u8]) -> Option<Answer> {
    let node = packet::parse_poll_reply(got)?;
    Some(Answer::new(node.long_name, node.name))
}

/// # Errors
/// The list is full.
pub fn adopt(settings: &Value, found: &Found) -> Result<Adopt, &'static str> {
    let targets = relay_core::finds::with_one_more(&settings["poll_targets"], MOST_TARGETS, json!(found.facts.ip))?;
    Ok(Adopt::new("PUT", "/api/admin/dmx/settings", json!({"poll_targets": targets})))
}

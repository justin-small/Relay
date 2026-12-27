//! What tells a Tally Arbiter server from another program on its port, for a search of the network ([`relay_core::finds`]).

use relay_core::finds::{self, Adopt, Answer, Found, Probe, Setup, Sign, Way};
use serde_json::{json, Value};

pub const SIGNS: &[Sign] = &[Sign {
    id: "tally_arbiter",
    what: "Tally Arbiter",
    probes: &[Probe { way: Way::Tcp(4455), ask: || finds::get("/"), reads: read }],
    clues: &[],
    setup: Setup::Add,
    fields: &[],
}];

fn read(got: &[u8]) -> Option<Answer> {
    let (status, body) = finds::page(got)?;
    (status == 200 && body.contains("Tally Arbiter")).then(|| Answer::new("", ""))
}

/// # Errors
/// Relay already has a server.
pub fn adopt(settings: &Value, found: &Found) -> Result<Adopt, &'static str> {
    if settings["host"].as_str().is_some_and(|h| !h.is_empty()) {
        return Err("Relay already has a Tally Arbiter server. Change its address on the Tally Arbiter page.");
    }
    let mut body = settings.clone();
    (body["host"], body["port"]) = (json!(found.facts.ip), json!(crate::settings::DEFAULT_PORT));
    Ok(Adopt::new("PUT", "/api/admin/tally-arbiter/settings", body))
}

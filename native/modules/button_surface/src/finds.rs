//! What tells a computer running Bitfocus Companion, for a search of the network ([`relay_core::finds`]).

use relay_core::finds::{self, Adopt, Answer, Clue, Found, Probe, Setup, Sign, Way};
use serde_json::{json, Value};

pub const SIGNS: &[Sign] = &[Sign {
    id: "companion",
    what: "Bitfocus Companion",
    probes: &[
        Probe { way: Way::Tcp(8000), ask: || finds::get("/"), reads: |got| read(got, 8000) },
        Probe { way: Way::Tcp(8888), ask: || finds::get("/"), reads: |got| read(got, 8888) },
    ],
    clues: &[(Clue::Announces("_companion-satellite._tcp"), 80)],
    setup: Setup::Add,
    fields: &[],
}];

fn read(got: &[u8], port: u16) -> Option<Answer> {
    let (_, body) = finds::page(got)?;
    body.contains("Bitfocus Companion").then(|| Answer::new("", "").key(port.to_string()))
}

/// # Errors
/// Relay already has a Companion.
pub fn adopt(settings: &Value, found: &Found) -> Result<Adopt, &'static str> {
    if settings["companion"].as_str().is_some_and(|c| !c.is_empty()) {
        return Err("Relay already has a Companion. Change its address on the Panel buttons page.");
    }
    let port = if found.key().is_empty() { "8000" } else { found.key() };
    let body = json!({"companion": format!("http://{}:{port}", found.facts.ip), "buttons": settings["buttons"].as_array().cloned().unwrap_or_default()});
    Ok(Adopt::new("POST", "/api/admin/button-surface", body))
}

//! What tells a computer running ProPresenter, for a search of the network ([`relay_core::finds`]).

use relay_core::finds::{self, with_one_more, Adopt, Answer, Clue, Found, Probe, Setup, Sign, Way};
use serde_json::{json, Value};

use crate::settings::MAX_COMPUTERS;

const SERVICE: &str = "_proapiv1ws._tcp";

/// ProPresenter's port is the operator's choice, so what it announces is the first thing to go by; two usual ones are tried too.
pub const SIGNS: &[Sign] = &[Sign {
    id: "propresenter",
    what: "ProPresenter",
    probes: &[
        Probe { way: Way::Tcp(1025), ask: || finds::get("/version"), reads: |got| read(got, 1025) },
        Probe { way: Way::Tcp(50001), ask: || finds::get("/version"), reads: |got| read(got, 50001) },
    ],
    clues: &[(Clue::Announces(SERVICE), 95)],
    setup: Setup::Add,
    fields: &[],
}];

fn read(got: &[u8], port: u16) -> Option<Answer> {
    let said = finds::json(got)?;
    let what = said["host_description"].as_str().filter(|d| d.contains("ProPresenter"))?;
    Some(Answer::new(what, said["name"].as_str().unwrap_or("")).key(port.to_string()))
}

/// # Errors
/// The list is full, or ProPresenter's port is not known.
pub fn adopt(settings: &Value, found: &Found) -> Result<Adopt, &'static str> {
    let port = found.facts.service(SERVICE).map(|s| s.port).filter(|p| *p != 0).or_else(|| found.key().parse().ok());
    let port = port.ok_or("Relay did not see ProPresenter there. Turn on Network in ProPresenter's settings and find devices again.")?;
    let computers = with_one_more(&settings["computers"], MAX_COMPUTERS, json!({"name": found.name, "host": found.facts.ip, "port": port}))?;
    Ok(Adopt::new("POST", "/api/admin/propresenter", json!({"enabled": true, "computers": computers})))
}

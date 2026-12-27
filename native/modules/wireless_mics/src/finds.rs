//! What tells a Shure receiver from other gear on the network, for a search of it ([`relay_core::finds`]).

use relay_core::finds::{Adopt, Answer, Clue, Found, Probe, Setup, Sign, Way};
use serde_json::{json, Value};

use crate::settings::MAX_RECEIVERS;

const RECEIVERS: [&str; 4] = ["ULXD", "QLXD", "SLXD", "AD4"];

pub const SIGNS: &[Sign] = &[
    Sign {
        id: "receiver",
        what: "Shure wireless receiver",
        probes: &[Probe { way: Way::Tcp(2202), ask: || b"< GET DEVICE_ID >< GET MODEL >".to_vec(), reads: read_receiver }],
        clues: &[(Clue::Maker("Shure"), 45), (Clue::Port(2202), 45), (Clue::Hostname("ulxd"), 60), (Clue::Hostname("qlxd"), 60), (Clue::Hostname("slxd"), 60)],
        setup: Setup::Add,
        fields: &[],
    },
    Sign {
        id: "other",
        what: "Shure device",
        probes: &[Probe { way: Way::Tcp(2202), ask: || b"< GET MODEL >".to_vec(), reads: read_other }],
        clues: &[(Clue::Maker("Shure"), 60)],
        setup: Setup::Listed("Relay reads Shure's wireless receivers only."),
        fields: &[],
    },
];

/// The value of the last whole `< REP <key> {...} >`.
fn reported(got: &[u8], key: &str) -> Option<String> {
    let text = String::from_utf8_lossy(got);
    let from = text.rfind(&format!("REP {key} "))? + "REP ".len() + key.len() + 1;
    let (value, _) = text.get(from..)?.split_once('>')?;
    Some(value.trim().trim_matches(['{', '}']).trim().to_owned())
}

fn is_receiver(model: &str) -> bool {
    RECEIVERS.iter().any(|r| model.to_uppercase().contains(r))
}

fn channels(model: &str) -> u8 {
    let model = model.to_uppercase();
    if model.contains("D4Q") {
        4
    } else if model.contains("D4D") {
        2
    } else if model.contains("D4") {
        1
    } else {
        4
    }
}

fn read_receiver(got: &[u8]) -> Option<Answer> {
    let name = reported(got, "DEVICE_ID").unwrap_or_default();
    match reported(got, "MODEL") {
        Some(model) if is_receiver(&model) => Some(Answer::new(model.as_str(), name).key(channels(&model).to_string())),
        Some(_) => None,
        // Older receivers do not know MODEL; anything Shure answers to a name.
        None => (!name.is_empty()).then(|| Answer::new("", name).sure(80)),
    }
}

fn read_other(got: &[u8]) -> Option<Answer> {
    reported(got, "MODEL").filter(|m| !m.is_empty() && !is_receiver(m)).map(|m| Answer::new(m, ""))
}

/// # Errors
/// The list is full.
pub fn adopt(settings: &Value, found: &Found) -> Result<Adopt, &'static str> {
    let have = settings["receivers"].as_array().map_or(&[][..], Vec::as_slice);
    // The route keeps only receivers that have an id, and this one is new.
    let id = (1..=MAX_RECEIVERS).map(|n| format!("r{n}")).find(|id| !have.iter().any(|r| r["id"] == id.as_str())).ok_or("That list is full. Take one out first.")?;
    let channels = found.key().parse::<u8>().unwrap_or(4);
    let mut body = settings.clone();
    body["receivers"] = relay_core::finds::with_one_more(&settings["receivers"], MAX_RECEIVERS, json!({"id": id, "name": found.name, "host": found.facts.ip, "port": crate::shure::DEFAULT_PORT, "channels": channels}))?.into();
    Ok(Adopt::new("PUT", "/api/admin/wireless-mics/settings", body))
}

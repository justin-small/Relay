//! What tells a UPS from other gear that answers SNMP, for a search of the network ([`relay_core::finds`]).

use relay_core::finds::{with_one_more, Adopt, Answer, Clue, Field, Found, Probe, Setup, Sign, Way};
use serde_json::{json, Value};

use crate::settings::MOST_UNITS;

/// The standard UPS model, and APC's own.
const MODEL: &[u32] = &[1, 3, 6, 1, 2, 1, 33, 1, 1, 2, 0];
const APC_MODEL: &[u32] = &[1, 3, 6, 1, 4, 1, 318, 1, 1, 1, 1, 1, 1, 0];

pub const SIGNS: &[Sign] = &[Sign {
    id: "ups",
    what: "UPS battery backup",
    probes: &[Probe { way: Way::Snmp(MODEL), ask: Vec::new, reads: read }, Probe { way: Way::Snmp(APC_MODEL), ask: Vec::new, reads: read }],
    clues: &[
        (Clue::SnmpId("1.3.6.1.4.1.318"), 70),
        (Clue::Maker("APC"), 65),
        (Clue::Maker("CyberPower"), 65),
        (Clue::Maker("Eaton"), 60),
        (Clue::Snmp("smart-ups"), 90),
    ],
    setup: Setup::Add,
    fields: &[Field::secret("community", "SNMP community string for every UPS, if it is not \"public\"")],
}];

fn read(got: &[u8]) -> Option<Answer> {
    let model = String::from_utf8_lossy(got).trim().to_owned();
    (!model.is_empty()).then(|| Answer::new(model, ""))
}

/// # Errors
/// The list is full.
pub fn adopt(settings: &Value, found: &Found) -> Result<Adopt, &'static str> {
    let mut body = settings.clone();
    body["units"] = with_one_more(&settings["units"], MOST_UNITS, json!({"name": found.name, "host": found.facts.ip, "port": 161}))?.into();
    // Empty keeps the one that is saved.
    body["community"] = json!(found.field("community"));
    Ok(Adopt::new("PUT", "/api/admin/ups/settings", body))
}

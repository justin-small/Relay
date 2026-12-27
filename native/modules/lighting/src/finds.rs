//! What tells a computer running a lighting program, for a search of the network ([`relay_core::finds`]).

use relay_core::finds::{self, with_one_more, Adopt, Answer, Clue, Field, Found, Probe, Setup, Sign, Way};
use serde_json::{json, Value};

use crate::settings::MAX_PROGRAMS;
use crate::{qlcplus, tlc};

pub const SIGNS: &[Sign] = &[
    Sign {
        id: "qlcplus",
        what: "QLC+ lighting",
        probes: &[Probe { way: Way::Tcp(qlcplus::DEFAULT_PORT), ask: || finds::get("/"), reads: read }],
        clues: &[(Clue::Port(qlcplus::DEFAULT_PORT), 45)],
        setup: Setup::Add,
        fields: &[Field::secret("password", "Password, if it has one")],
    },
    Sign {
        id: "thelightingcontroller",
        what: "TheLightingController",
        probes: &[],
        clues: &[(Clue::Port(tlc::DEFAULT_PORT), 65)],
        setup: Setup::Add,
        fields: &[Field::secret("password", "Password, if it has one")],
    },
];

fn read(got: &[u8]) -> Option<Answer> {
    let (status, body) = finds::page(got)?;
    let ours = body.contains("QLC+") || body.contains("Q Light Controller");
    match status {
        200 if ours => Some(Answer::new("", "")),
        401 => String::from_utf8_lossy(got).contains("QLC+").then(|| Answer::new("", "").needs(&["password"])),
        _ => None,
    }
}

/// # Errors
/// The list is full.
pub fn adopt(settings: &Value, found: &Found) -> Result<Adopt, &'static str> {
    let port = if found.sign == "qlcplus" { qlcplus::DEFAULT_PORT } else { tlc::DEFAULT_PORT };
    let password = found.fields.get("password").map_or("", String::as_str);
    let programs = with_one_more(&settings["programs"], MAX_PROGRAMS, json!({"name": found.name, "backend": found.sign, "host": found.facts.ip, "port": port, "password": password}))?;
    Ok(Adopt::new("PUT", "/api/admin/lighting/settings", json!({"programs": programs})))
}

//! What tells a UniFi console from the access points and switches it runs, for a search of the network ([`relay_core::finds`]).

use relay_core::finds::{Adopt, Answer, Clue, Field, Found, Probe, Setup, Sign, Way};
use serde_json::{json, Value};

const PORT: u16 = 10001;
/// Products that run the Network application.
const CONSOLES: [&str; 9] = ["UDM", "UDR", "UDW", "UCG", "UCK", "UX7", "EFG", "DREAM", "CLOUD"];

pub const SIGNS: &[Sign] = &[
    Sign {
        id: "console",
        what: "UniFi console",
        probes: &[Probe { way: Way::Udp(PORT), ask, reads: |got| read(got).filter(|a| is_console(&a.model)) }],
        clues: &[(Clue::Web("unifi os"), 80), (Clue::Hostname("unifi"), 50), (Clue::Hostname("udm"), 60)],
        setup: Setup::Add,
        fields: &[Field::secret("api_key", "UniFi API key").required()],
    },
    Sign {
        id: "gear",
        what: "UniFi network device",
        probes: &[Probe { way: Way::Udp(PORT), ask, reads: |got| read(got).filter(|a| !is_console(&a.model)) }],
        clues: &[(Clue::Maker("Ubiquiti"), 80), (Clue::SnmpId("1.3.6.1.4.1.41112"), 85)],
        setup: Setup::Listed("Add the UniFi console instead: Relay reads its access points and switches from there."),
        fields: &[],
    },
];

fn ask() -> Vec<u8> {
    vec![1, 0, 0, 0]
}

fn is_console(model: &str) -> bool {
    let model = model.to_uppercase();
    CONSOLES.iter().any(|c| model.contains(c))
}

/// Ubiquiti's answer: version, command, a two-byte length, then items of a one-byte kind, a two-byte length and the value.
fn read(got: &[u8]) -> Option<Answer> {
    let [version, _command, high, low, rest @ ..] = got else { return None };
    if !matches!(version, 1 | 2) || usize::from(u16::from_be_bytes([*high, *low])) != rest.len() {
        return None;
    }
    let (mut name, mut product, mut model) = (String::new(), String::new(), String::new());
    let mut left = rest;
    while let [kind, high, low, after @ ..] = left {
        let (value, next) = after.split_at_checked(usize::from(u16::from_be_bytes([*high, *low])))?;
        let text = || String::from_utf8_lossy(value).chars().filter(|c| !c.is_control()).take(60).collect::<String>();
        match kind {
            0x0b => name = text(),
            0x0c => product = text(),
            0x14 | 0x15 => model = text(),
            _ => {}
        }
        left = next;
    }
    let model = if model.is_empty() { product } else { model };
    (!name.is_empty() || !model.is_empty()).then(|| Answer::new(model, name))
}

/// # Errors
/// Relay already has a console.
pub fn adopt(settings: &Value, found: &Found) -> Result<Adopt, &'static str> {
    if settings["host"].as_str().is_some_and(|h| !h.is_empty()) {
        return Err("Relay already has a UniFi console. Change its address on the UniFi page.");
    }
    let mut body = settings.clone();
    (body["host"], body["port"], body["api_key"]) = (json!(found.facts.ip), json!(crate::settings::DEFAULT_PORT), json!(found.field("api_key")));
    Ok(Adopt::new("PUT", "/api/admin/unifi/settings", body).then("Now open the UniFi page and trust its certificate."))
}

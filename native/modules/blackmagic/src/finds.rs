//! What tells Blackmagic gear apart on the network, for a search of it ([`relay_core::finds`]).

use relay_core::finds::{Adopt, Answer, Clue, Found, Probe, Setup, Sign, Way};
use serde_json::json;

use crate::atem;

pub const SIGNS: &[Sign] = &[
    Sign {
        id: "atem",
        what: "ATEM switcher",
        probes: &[Probe { way: Way::Udp(atem::PORT), ask: || atem::HELLO.to_vec(), reads: read_atem }],
        clues: &[
            (Clue::Announces("_switcher_ctrl._udp"), 95),
            (Clue::AnnouncesWord("_blackmagic._tcp", "atem"), 95),
            (Clue::Hostname("atem"), 60),
            (Clue::Maker("Blackmagic Design"), 40),
        ],
        setup: Setup::Add,
        fields: &[],
    },
    Sign {
        id: "hyperdeck",
        what: "HyperDeck recorder",
        probes: &[Probe { way: Way::Tcp(9993), ask: Vec::new, reads: read_hyperdeck }],
        clues: &[
            (Clue::Announces("_hyperdeck_ctrl._tcp"), 95),
            (Clue::AnnouncesWord("_blackmagic._tcp", "hyperdeck"), 95),
            (Clue::Port(9993), 60),
            (Clue::Maker("Blackmagic Design"), 40),
        ],
        setup: Setup::Add,
        fields: &[],
    },
    Sign {
        id: "videohub",
        what: "Videohub router",
        probes: &[Probe { way: Way::Tcp(9990), ask: Vec::new, reads: read_videohub }],
        // A Constellation announces and answers as one too, for the router inside it: only the answer's model tells.
        clues: &[(Clue::Announces("_videohub._tcp"), 60), (Clue::Port(9990), 30)],
        setup: Setup::Add,
        fields: &[],
    },
    Sign {
        id: "other",
        what: "Blackmagic device",
        probes: &[],
        clues: &[(Clue::Announces("_blackmagic._tcp"), 75), (Clue::Maker("Blackmagic Design"), 75)],
        setup: Setup::Listed("Relay controls Blackmagic's switchers, recorders and routers only."),
        fields: &[],
    },
];

fn read_atem(got: &[u8]) -> Option<Answer> {
    let head = atem::parse_header(got).ok()?;
    (head.flags & atem::NEW_SESSION != 0).then(|| Answer::new("", ""))
}

fn after<'a>(text: &'a str, label: &str) -> Option<&'a str> {
    text.lines().find_map(|l| l.trim().strip_prefix(label)).map(str::trim)
}

fn read_hyperdeck(got: &[u8]) -> Option<Answer> {
    let text = String::from_utf8_lossy(got);
    if !text.starts_with("500 connection info") {
        return None;
    }
    // The model's line has to have ended.
    let whole = text.get(..text.rfind('\n')?)?;
    Some(Answer::new(after(whole, "model:")?, ""))
}

fn read_videohub(got: &[u8]) -> Option<Answer> {
    let text = String::from_utf8_lossy(got);
    let device = text.split_once("VIDEOHUB DEVICE:")?.1.replace("\r\n", "\n");
    let (device, _) = device.split_once("\n\n")?;
    let model = after(device, "Model name:").unwrap_or("");
    let answer = Answer::new(model, after(device, "Friendly name:").unwrap_or(""));
    Some(if model.to_lowercase().contains("atem") || model.to_lowercase().contains("constellation") { answer.sure(60) } else { answer })
}

pub fn adopt(found: &Found) -> Adopt {
    let port = match found.sign.as_str() {
        "atem" => atem::PORT,
        "hyperdeck" => 9993,
        _ => 9990,
    };
    Adopt::new("POST", "/api/admin/blackmagic/devices", json!({"kind": found.sign, "host": found.facts.ip, "port": port, "name": found.name}))
}

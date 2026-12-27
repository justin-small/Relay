//! What tells the desks apart on the network, for a search of it ([`relay_core::finds`]).

use relay_core::finds::{with_one_more, Adopt, Answer, Clue, Field, Found, Probe, Setup, Sign, Way};
use serde_json::{json, Value};

use crate::settings::MAX_DESKS;

const YAMAHA: &[(&str, &str)] = &[
    ("cl1", "CL1"),
    ("cl3", "CL3"),
    ("cl5", "CL5"),
    ("ql1", "QL1"),
    ("ql5", "QL5"),
    ("tf1", "TF1"),
    ("tf3", "TF3"),
    ("tf5", "TF5"),
    ("dm3", "DM3"),
    ("dm7", "DM7"),
];
const ALLEN_HEATH: &[(&str, &str)] = &[
    ("avantis", "Avantis"),
    ("dlive", "dLive"),
    ("gld", "GLD"),
    ("qu16", "Qu-16"),
    ("qu24", "Qu-24"),
    ("qu32", "Qu-32"),
    ("sq5", "SQ-5"),
    ("sq6", "SQ-6"),
    ("sq7", "SQ-7"),
];

pub const SIGNS: &[Sign] = &[
    Sign {
        id: "x32",
        what: "Behringer X32 or Midas M32",
        probes: &[Probe { way: Way::Udp(10023), ask: || b"/xinfo\0\0".to_vec(), reads: read_x32 }],
        clues: &[(Clue::Hostname("x32"), 60), (Clue::Hostname("m32"), 60)],
        setup: Setup::Add,
        fields: &[],
    },
    Sign {
        id: "wing",
        what: "Behringer WING",
        probes: &[Probe { way: Way::Udp(2222), ask: || b"WING?".to_vec(), reads: read_wing }],
        clues: &[(Clue::Hostname("wing"), 40)],
        setup: Setup::Add,
        fields: &[],
    },
    Sign {
        id: "yamaha",
        what: "Yamaha mixer",
        probes: &[Probe { way: Way::Tcp(49280), ask: || b"devinfo productname\n".to_vec(), reads: read_yamaha }],
        clues: &[(Clue::Maker("Yamaha"), 45), (Clue::Port(49280), 55)],
        setup: Setup::Add,
        fields: &[Field::choice("model", "Model", YAMAHA)],
    },
    Sign {
        id: "allen_heath",
        what: "Allen & Heath mixer",
        // These desks say nothing about themselves on the port Relay uses, so the operator says which one it is.
        probes: &[],
        clues: &[(Clue::Port(51325), 85), (Clue::Port(51321), 60)],
        setup: Setup::Add,
        fields: &[Field::choice("model", "Model", ALLEN_HEATH)],
    },
];

/// The texts of an OSC message: each ends in a zero and is padded to four bytes.
fn osc_texts(got: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = got;
    while out.len() < 8 {
        let Some(end) = rest.iter().position(|b| *b == 0) else { break };
        let (text, _) = rest.split_at(end);
        out.push(String::from_utf8_lossy(text).into_owned());
        let Some(next) = rest.get((end / 4 + 1) * 4..) else { break };
        rest = next;
    }
    out
}

fn read_x32(got: &[u8]) -> Option<Answer> {
    let texts = osc_texts(got);
    let [address, tags, _ip, name, model, ..] = texts.as_slice() else { return None };
    if address != "/xinfo" || !tags.starts_with(",ssss") {
        return None;
    }
    let family = if model.starts_with("M32") {
        "m32"
    } else if model.starts_with("X32") {
        "x32"
    } else {
        return None;
    };
    Some(Answer::new(model.as_str(), name.as_str()).key(family))
}

fn read_wing(got: &[u8]) -> Option<Answer> {
    let text = std::str::from_utf8(got).ok()?;
    let mut parts = text.trim_end_matches(['\0', '\r', '\n']).split(',');
    if parts.next()? != "WING" {
        return None;
    }
    let (_ip, name, model) = (parts.next()?, parts.next()?, parts.next()?);
    Some(Answer::new(model, name).key("wing"))
}

fn read_yamaha(got: &[u8]) -> Option<Answer> {
    let text = String::from_utf8_lossy(got);
    let line = text.get(..text.rfind('\n')?)?.lines().find(|l| l.starts_with("OK devinfo productname"))?;
    let model = line.split('"').nth(1)?.trim().to_owned();
    let plain: String = model.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect();
    let id = YAMAHA.iter().find(|(id, _)| plain.starts_with(id)).map_or("", |(id, _)| id);
    let answer = Answer::new(model, "").key(id);
    Some(if id.is_empty() { answer.sure(90) } else { answer })
}

/// # Errors
/// The list is full, or no model was given.
pub fn adopt(settings: &Value, found: &Found) -> Result<Adopt, &'static str> {
    let model = if found.field("model").is_empty() { found.key() } else { found.field("model") };
    // The two that answer with their model need none; an unanswered X32 is taken as one.
    let model = if model.is_empty() { found.sign.as_str() } else { model };
    crate::models::model(model).ok_or("Choose the mixer's model.")?;
    let desks = with_one_more(&settings["desks"], MAX_DESKS, json!({"model": model, "name": found.name, "host": found.facts.ip}))?;
    let adopt = Adopt::new("PUT", "/api/admin/audio_mixers/settings", json!({"desks": desks}));
    Ok(if found.sign == "allen_heath" { adopt.then("Check its MIDI channel on the Mixers page: it must match the desk's.") } else { adopt })
}

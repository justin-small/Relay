//! Behringer X32 / Midas M32 and Behringer WING over OSC (`behringer.py`), from Behringer's published OSC documents and the Companion modules for X32 and
//! WING (MIT).
//!
//! **X32 / M32** (UDP 10023). `/xremote` every few seconds makes the desk send every change for ten seconds. Faders are 0..1 on the X32's four-piece law;
//! `/mix/on` is 1 when the channel is *not* muted; colours are 0-15 (8-15 the same colours inverted). Scenes are numbered from 0 (`/-action/goscene`,
//! `/-show/prepos/current`). `/meters ,si /meters/0` streams a blob of 70 linear meter values every 50 ms for ten seconds: inputs 0-31, aux 32-39, FX returns
//! 40-47, buses 48-63, matrices 64-69 (1.0 is 0 dBFS).
//!
//! **WING** (UDP 2223). `/*S` every few seconds subscribes to changes. A parameter's answer is `,sff`: its text, its 0..1 value and its real value (dB for a
//! fader), or just one of them; a value Relay sends as a float is the real value. `/mute` is 1 when muted. Scenes: `/$ctl/lib/$actionidx <n>` then
//! `/$ctl/lib/$action GO`; `/$ctl/lib/$actidx` is the current one and `/$ctl/lib` answers with `$scenes list [a, b, ...]`.
//! Its meters are not on OSC: see [`crate::wing_meters`].

use crate::models::{db_to_pos, pos_to_db, OFF_DB};
use crate::osc::Arg;

pub const X32_COLOURS: [&str; 8] = ["off", "red", "green", "yellow", "blue", "purple", "cyan", "white"];
/// The WING's own colour numbers, which count from 1: gray-blue, medium blue, dark blue, turquoise, green, olive, yellow,
/// orange, red, coral, pink, mauve (proved on a desk: 7 is yellow, 9 is red). Slot 0 is "off" because the desk has no
/// such colour; it is what an unknown number reads as.
pub const WING_COLOURS: [&str; 13] = ["off", "blue", "blue", "blue", "cyan", "green", "green", "yellow", "orange", "red", "pink", "pink", "purple"];
pub const X32_METERS: &str = "/meters/0";

/// One of the four things Relay asks of a strip on an X32.
pub type Paths = Vec<(&'static str, String)>;

pub fn path<'a>(paths: &'a Paths, what: &str) -> Option<&'a str> {
    paths.iter().find(|(w, _)| *w == what).map(|(_, p)| p.as_str())
}

// -- X32 / M32 ------------------------------------------------------------------------------------------------------------------
fn x32_base(kind: &str, n: u32) -> Option<String> {
    match kind {
        "in" => Some(format!("/ch/{n:02}")),
        "mix" => Some(format!("/bus/{n:02}")),
        "main" => (n == 1).then(|| "/main/st".to_owned()),
        "dca" => Some(format!("/dca/{n}")),
        _ => None,
    }
}

/// The fader, on, name and colour addresses of one strip.
pub fn x32_paths(kind: &str, n: u32) -> Paths {
    let Some(b) = x32_base(kind, n) else { return Vec::new() };
    let mix = if kind == "dca" { "" } else { "/mix" };
    vec![("fader", format!("{b}{mix}/fader")), ("on", format!("{b}{mix}/on")), ("name", format!("{b}/config/name")), ("colour", format!("{b}/config/color"))]
}

fn digits(s: &str, min: usize, max: usize) -> Option<u32> {
    ((min..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

/// `(strip key, "fader" | "on" | "name" | "colour")` for an address Relay follows.
pub fn x32_strip(address: &str) -> Option<(String, &'static str)> {
    let segs: Vec<&str> = address.strip_prefix('/')?.split('/').collect();
    let (node, num) = (*segs.first()?, *segs.get(1)?);
    let (mix, rest) = if segs.get(2) == Some(&"mix") { (true, &segs[3..]) } else { (false, &segs[2..]) };
    let what = match rest {
        ["fader"] => "fader",
        ["on"] => "on",
        ["config", "name"] => "name",
        ["config", "color"] => "colour",
        _ => return None,
    };
    let kind = match node {
        "ch" => "in",
        "bus" => "mix",
        "main" => "main",
        "dca" => "dca",
        _ => return None,
    };
    let n = if num == "st" { 1 } else { digits(num, 1, 2)? };
    if matches!(what, "fader" | "on") && (kind == "dca") == mix {
        return None; // /ch/01/mix/fader but /dca/1/fader
    }
    if matches!(what, "name" | "colour") && mix {
        return None;
    }
    if (kind == "main") != (num == "st") {
        return None;
    }
    Some((format!("{kind}{n}"), what))
}

/// `(input, mix, "level" | "on")` for `/ch/NN/mix/NN/level|on`.
pub fn x32_send(address: &str) -> Option<(u32, u32, &'static str)> {
    let segs: Vec<&str> = address.strip_prefix('/')?.split('/').collect();
    let ["ch", i, "mix", m, what] = segs[..] else { return None };
    let what = match what {
        "level" => "level",
        "on" => "on",
        _ => return None,
    };
    Some((digits(i, 2, 2)?, digits(m, 2, 2)?, what))
}

pub fn x32_scene_name(address: &str) -> Option<u32> {
    let segs: Vec<&str> = address.strip_prefix('/')?.split('/').collect();
    let ["-show", "showfile", "scene", n, "name"] = segs[..] else { return None };
    digits(n, 3, 3)
}

pub fn x32_colour(value: i64) -> &'static str {
    X32_COLOURS[usize::try_from(value.rem_euclid(8)).unwrap_or(0)]
}

pub fn x32_colour_value(colour: &str) -> i32 {
    X32_COLOURS.iter().position(|c| *c == colour).unwrap_or(0) as i32
}

pub fn x32_level(db: f64) -> f32 {
    db_to_pos(Some(db)) as f32
}

pub fn x32_db(value: f64) -> f64 {
    pos_to_db(value)
}

/// dBFS for each value of a `/meters/0` blob (`None` for silence): int32 count, then little-endian floats.
pub fn x32_meters(blob: &[u8]) -> Option<Vec<Option<f64>>> {
    let head: [u8; 4] = blob.get(..4)?.try_into().ok()?;
    let count = i32::from_le_bytes(head);
    let n = usize::try_from(count).ok()?.min((blob.len() - 4) / 4);
    if n == 0 {
        return None;
    }
    Some(
        (0..n)
            .map(|k| {
                let v = f64::from(f32::from_le_bytes([blob[4 + 4 * k], blob[5 + 4 * k], blob[6 + 4 * k], blob[7 + 4 * k]]));
                (v > 1e-5).then(|| 20.0 * v.log10())
            })
            .collect(),
    )
}

pub fn x32_meter_index(kind: &str, n: u32) -> Option<usize> {
    match kind {
        "in" if n <= 32 => Some(n as usize - 1),
        "mix" if n <= 16 => Some(48 + n as usize - 1),
        _ => None,
    }
}

// -- WING -----------------------------------------------------------------------------------------------------------------------
pub fn wing_paths(kind: &str, n: u32) -> Paths {
    let b = match kind {
        "in" => format!("/ch/{n}"),
        "mix" => format!("/bus/{n}"),
        "main" => format!("/main/{n}"),
        "dca" => format!("/dca/{n}"),
        _ => return Vec::new(),
    };
    vec![("fader", format!("{b}/fdr")), ("mute", format!("{b}/mute")), ("name", format!("{b}/name")), ("colour", format!("{b}/col"))]
}

/// `(strip key, "fader" | "mute" | "name" | "colour")`.
pub fn wing_strip(address: &str) -> Option<(String, &'static str)> {
    let segs: Vec<&str> = address.strip_prefix('/')?.split('/').collect();
    let [node, num, what] = segs[..] else { return None };
    let kind = match node {
        "ch" => "in",
        "bus" => "mix",
        "main" => "main",
        "dca" => "dca",
        _ => return None,
    };
    let what = match what {
        "fdr" => "fader",
        "mute" => "mute",
        "name" => "name",
        "col" => "colour",
        _ => return None,
    };
    Some((format!("{kind}{}", digits(num, 1, 2)?), what))
}

pub fn wing_send(address: &str) -> Option<(u32, u32, &'static str)> {
    let segs: Vec<&str> = address.strip_prefix('/')?.split('/').collect();
    let ["ch", i, "send", m, what] = segs[..] else { return None };
    let what = match what {
        "lvl" => "lvl",
        "on" => "on",
        _ => return None,
    };
    Some((digits(i, 1, 2)?, digits(m, 1, 2)?, what))
}

fn number_of(a: &Arg) -> Option<f64> {
    match a {
        Arg::Int(i) => Some(f64::from(*i)),
        Arg::Float(f) => Some(f64::from(*f)),
        _ => None,
    }
}

/// The real value of a WING answer: the last number of `,sff`, a lone number, or a number written as text.
pub fn wing_number(args: &[Arg]) -> Option<f64> {
    let nums: Vec<f64> = args.iter().filter_map(number_of).collect();
    if args.len() >= 3 && nums.len() >= 2 {
        return nums.last().copied();
    }
    if let Some(n) = nums.first() {
        return Some(*n);
    }
    let text = args.iter().find_map(Arg::text)?;
    let t = text.trim().to_lowercase();
    if matches!(t.as_str(), "-inf" | "-oo" | "off") {
        return Some(OFF_DB);
    }
    t.parse().ok()
}

/// The colour number of a WING answer. The desk writes colours from 1 but its answer ends in the number counted from 0
/// (`,sfi "7" 0.35 6`), so read the text the desk shows, not the last number.
pub fn wing_colour_number(args: &[Arg]) -> Option<f64> {
    if args.len() >= 3 {
        if let Some(n) = args.first().and_then(Arg::text).and_then(|t| t.trim().parse::<f64>().ok()) {
            return Some(n);
        }
    }
    wing_number(args)
}

pub fn wing_text(args: &[Arg]) -> Option<String> {
    args.iter().find_map(Arg::text).map(str::to_owned)
}

pub fn wing_colour(value: Option<f64>) -> &'static str {
    let i = value.unwrap_or(0.0) as i64;
    usize::try_from(i).ok().and_then(|i| WING_COLOURS.get(i)).copied().unwrap_or("off")
}

pub fn wing_colour_value(colour: &str) -> f32 {
    WING_COLOURS.iter().position(|c| *c == colour).unwrap_or(0) as f32
}

/// The scene names of a `$scenes list [a, b, ...]` answer.
pub fn wing_scenes(args: &[Arg]) -> Option<Vec<String>> {
    let text = args.iter().filter_map(Arg::text).collect::<Vec<_>>().join(" ");
    let mut from = 0;
    while let Some(at) = text[from..].find("$scenes") {
        let rest = &text[from + at + "$scenes".len()..];
        from += at + 1;
        let after_ws = rest.trim_start();
        if after_ws.len() == rest.len() {
            continue;
        }
        let Some(after_list) = after_ws.strip_prefix("list") else { continue };
        let after_ws = after_list.trim_start();
        if after_ws.len() == after_list.len() {
            continue;
        }
        let Some(inner) = after_ws.strip_prefix('[') else { continue };
        let Some(end) = inner.find(']') else { continue };
        return Some(inner[..end].split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect());
    }
    None
}

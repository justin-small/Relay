//! Yamaha CL, QL, TF and DM over RCP, Yamaha's remote control protocol on TCP 49280 (`yamaha.py`).
//!
//! One text command a line, answered `OK ...` or `ERROR ...`; a change made anywhere arrives as `NOTIFY set ...`. A parameter is an address and two indexes
//! from 0 (`MIXER:Current/InCh/Fader/Level 4 0` is input 5's fader). Levels are hundredths of a dB with -32768 for -inf; `Fader/On` is 1 when the channel is
//! *not* muted. Scenes are recalled with `ssrecall_ex <library> <n>` and reported with `sscurrent_ex`; `ssinfo_ex` answers a scene's title. CL and QL call
//! their scene library `scene_a`; TF and DM are written to `MIXER:Lib/Scene`, which no one has tried on a real desk yet.

use crate::models::{Model, OFF_DB};

pub const SEND_LEVEL: &str = "MIXER:Current/InCh/ToMix/Level";
pub const SEND_ON: &str = "MIXER:Current/InCh/ToMix/On";
pub const NEG_INF: i64 = -32768;

pub fn node(kind: &str) -> &'static str {
    match kind {
        "in" => "MIXER:Current/InCh",
        "mix" => "MIXER:Current/Mix",
        "main" => "MIXER:Current/St",
        _ => "MIXER:Current/DCA",
    }
}

/// The desk's name for one of Relay's colours.
pub fn colour_word(colour: &str) -> &'static str {
    match colour {
        "purple" => "Purple",
        "pink" => "Pink",
        "red" => "Red",
        "orange" => "Orange",
        "yellow" => "Yellow",
        "blue" => "Blue",
        "cyan" => "SkyBlue",
        "green" => "Green",
        _ => "Off",
    }
}

pub fn library(model: &Model) -> &'static str {
    if matches!(&model.id[..2], "cl" | "ql") { "scene_a" } else { "MIXER:Lib/Scene" }
}

/// The words of a line: a quoted one without its quotes (backslash escapes kept), or a run of non-space characters.
pub fn tokens(line: &str) -> Vec<String> {
    let c: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        if c[i].is_whitespace() {
            i += 1;
            continue;
        }
        if c[i] == '"' {
            let mut j = i + 1;
            let mut closed = false;
            while j < c.len() {
                match c[j] {
                    '\\' if j + 1 < c.len() => j += 2,
                    '"' => {
                        closed = true;
                        break;
                    }
                    _ => j += 1,
                }
            }
            if closed {
                out.push(c[i + 1..j].iter().collect());
                i = j + 1;
                continue;
            }
        }
        let start = i;
        while i < c.len() && !c[i].is_whitespace() {
            i += 1;
        }
        out.push(c[start..i].iter().collect());
    }
    out
}

pub fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace(['\\', '"'], ""))
}

pub fn level(db: f64) -> i64 {
    if db <= OFF_DB { NEG_INF } else { (db * 100.0).round_ties_even().clamp(-13800.0, 1000.0) as i64 }
}

pub fn db(value: i64) -> f64 {
    if value <= -13800 { OFF_DB } else { value as f64 / 100.0 }
}

pub fn index(kind: &str, n: u32) -> (&'static str, i64, i64) {
    (node(kind), if kind == "main" { 0 } else { i64::from(n) - 1 }, 0)
}

pub enum Val<'a> {
    Int(i64),
    Text(&'a str),
}

pub fn set_cmd(kind: &str, n: u32, what: &str, value: &Val) -> String {
    let (node, x, y) = index(kind, n);
    let v = match value {
        Val::Int(i) => i.to_string(),
        Val::Text(t) => quote(t),
    };
    format!("set {node}/{what} {x} {y} {v}\n")
}

pub fn get_cmd(kind: &str, n: u32, what: &str) -> String {
    let (node, x, y) = index(kind, n);
    format!("get {node}/{what} {x} {y}\n")
}

fn strip_of(node_name: &str, x: i64) -> Option<String> {
    let kind = ["in", "mix", "main", "dca"].into_iter().find(|k| node(k) == node_name)?;
    Some(if kind == "main" { "main1".to_owned() } else { format!("{kind}{}", x + 1) })
}

pub fn colour_of(text: &str) -> &'static str {
    let t: String = text.trim().to_lowercase().replace(' ', "");
    ["purple", "pink", "red", "orange", "yellow", "blue", "cyan", "green", "off"].into_iter().find(|c| colour_word(c).to_lowercase() == t && *c != "white").unwrap_or("off")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Level(String, f64),
    /// True is unmuted.
    On(String, bool),
    Name(String, String),
    Colour(String, String),
    SendLevel(u32, u32, f64),
    SendOn(u32, u32, bool),
    Scene(i64),
    SceneName(i64, String),
    Product(String),
}

fn int(s: &str) -> Option<i64> {
    s.trim().parse().ok()
}

/// What one line from the desk says; `None` for any other.
pub fn parse(line: &str) -> Option<Line> {
    let t = tokens(line.trim());
    if t.len() < 3 || !matches!(t[0].as_str(), "OK" | "NOTIFY") {
        return None;
    }
    let cmd = t[1].as_str();
    if matches!(cmd, "get" | "set") && t.len() >= 6 {
        let addr = t[2].as_str();
        let (x, y) = (int(&t[3])?, int(&t[4])?);
        let raw = t[5].as_str();
        if addr == SEND_LEVEL || addr == SEND_ON {
            let v = int(raw)?;
            let (i, m) = (u32::try_from(x + 1).ok()?, u32::try_from(y + 1).ok()?);
            return Some(if addr == SEND_LEVEL { Line::SendLevel(i, m, db(v)) } else { Line::SendOn(i, m, v == 1) });
        }
        let (node_name, what) = addr.rsplit_once("/Fader/").map(|(n, w)| (n, format!("Fader/{w}"))).or_else(|| addr.rsplit_once("/Label/").map(|(n, w)| (n, format!("Label/{w}"))))?;
        if !matches!(node_name, "MIXER:Current/InCh" | "MIXER:Current/Mix" | "MIXER:Current/St" | "MIXER:Current/DCA") {
            return None;
        }
        let key = strip_of(node_name, x)?;
        return match what.as_str() {
            "Fader/Level" => Some(Line::Level(key, db(int(raw)?))),
            "Fader/On" => Some(Line::On(key, int(raw)? == 1)),
            "Label/Name" => Some(Line::Name(key, raw.to_owned())),
            "Label/Color" => Some(Line::Colour(key, colour_of(raw).to_owned())),
            _ => None,
        };
    }
    if cmd == "sscurrent_ex" && t.len() >= 4 {
        return int(&t[3]).map(Line::Scene);
    }
    if cmd == "ssinfo_ex" && t.len() >= 5 {
        return int(&t[3]).map(|n| Line::SceneName(n, t[4].clone()));
    }
    if cmd == "devinfo" && t.len() >= 4 && t[2] == "productname" {
        return Some(Line::Product(t[3].clone()));
    }
    None
}

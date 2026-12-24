//! The desks Audio Mixers knows (`models.py`), and the one way every desk's strips are named.
//!
//! Every desk is mirrored as strips keyed the same way whatever its brand: `in<n>` (input channels), `mix<n>` (aux mixes or buses, the destinations a send
//! goes to), `main<n>` (the main mix) and `dca<n>`, each numbered from 1 as the desk's own surface numbers them. A model says which protocol family speaks to
//! the desk and how many of each strip it has. Fader levels are kept in dB, with [`OFF_DB`] for a fader all the way down; the touch faders on boards draw them
//! on one shared fader law ([`db_to_pos`], [`pos_to_db`]) and each driver turns dB into its desk's own numbers.
//!
//! Built from the published protocols, not on real hardware: every model is untested until someone runs it against the desk ([`TESTED`]).

/// The first four are what every desk has. The rest are the Avantis's other strips: mono and stereo groups (`grp`, `sgrp`), stereo aux mixes (`smix`;
/// `mix` are the mono ones), mono and stereo matrices, mono and stereo FX sends, FX returns (`fxr`) and mute groups (`mgrp`).
pub const KINDS: [&str; 13] = ["in", "mix", "main", "dca", "grp", "sgrp", "smix", "mtx", "smtx", "fxs", "sfxs", "fxr", "mgrp"];
/// A fader at the bottom (-inf on the desk).
pub const OFF_DB: f64 = -90.0;
pub const MAX_DB: f64 = 10.0;
pub const COLOURS: [&str; 10] = ["off", "red", "green", "yellow", "blue", "purple", "cyan", "white", "orange", "pink"];
/// Models proved on a real desk; none yet.
pub const TESTED: [&str; 0] = [];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: &'static str,
    pub label: &'static str,
    /// `"ah"` (Avantis, dLive, GLD, Qu), `"sq"`, `"x32"`, `"wing"`, `"yamaha"`.
    pub family: &'static str,
    pub port: u16,
    /// One count for each of [`KINDS`].
    pub counts: [u32; KINDS.len()],
    pub scenes: u32,
    /// 0: the desk takes no names over its protocol.
    pub name_len: usize,
    pub colours: bool,
    pub meters: bool,
    pub note: &'static str,
}

impl Model {
    pub fn count(&self, kind: &str) -> u32 {
        KINDS.iter().position(|k| *k == kind).map_or(0, |i| self.counts[i])
    }

    /// The colours of [`COLOURS`] this desk's strips can be; none for a desk that takes no colours.
    pub fn colour_choices(&self) -> Vec<&'static str> {
        let not: &[&str] = match self.family {
            _ if !self.colours => return Vec::new(),
            "wing" => &["off", "white"],
            "yamaha" => &["white"],
            _ => &["orange", "pink"],
        };
        COLOURS.into_iter().filter(|c| !not.contains(c)).collect()
    }

    /// The highest MIDI channel the desk can be set to, 0 for a desk that is not spoken to over MIDI. An Avantis or dLive uses five
    /// channels in a row from the one set, so it stops at 12.
    pub fn midi_channels(&self) -> i64 {
        match self.id {
            "avantis" | "dlive" => 12,
            _ if matches!(self.family, "ah" | "sq") => 16,
            _ => 0,
        }
    }
}

#[allow(clippy::too_many_arguments, reason = "the arguments are separate facts that do not form a type of their own")]
const fn m(id: &'static str, label: &'static str, family: &'static str, port: u16, counts: [u32; 4], scenes: u32, name_len: usize, note: &'static str) -> Model {
    let [inputs, mixes, mains, dcas] = counts;
    Model { id, label, family, port, counts: [inputs, mixes, mains, dcas, 0, 0, 0, 0, 0, 0, 0, 0, 0], scenes, name_len, colours: true, meters: false, note }
}

const fn sq(id: &'static str, label: &'static str, note: &'static str) -> Model {
    Model { colours: false, ..m(id, label, "sq", 51325, [48, 12, 1, 8], 300, 0, note) }
}

const fn osc(id: &'static str, label: &'static str, note: &'static str) -> Model {
    Model { meters: true, ..m(id, label, "x32", 10023, [32, 16, 1, 8], 100, 12, note) }
}

pub const MODELS: [Model; 22] = [
    // Every strip the Avantis protocol can address (96 inputs from firmware 2.0); a desk answers only for the ones its show has.
    Model {
        counts: [96, 40, 3, 16, 40, 20, 20, 40, 20, 12, 12, 12, 8],
        ..m("avantis", "Allen & Heath Avantis", "ah", 51325, [0; 4], 500, 8, "MIDI over TCP. Turn on the console's MIDI and set its base channel (Utility > Control > MIDI).")
    },
    m("dlive", "Allen & Heath dLive", "ah", 51325, [128, 24, 1, 24], 500, 8, "MIDI over TCP to the MixRack (51325). Set the base MIDI channel to match the MixRack."),
    m("gld", "Allen & Heath GLD", "ah", 51325, [48, 20, 0, 16], 500, 8, "MIDI over TCP. Set the MIDI channel to match Setup > Control > MIDI."),
    m("qu16", "Allen & Heath Qu-16", "ah", 51325, [16, 7, 1, 4], 100, 6, "MIDI over TCP. Set the MIDI channel to match Setup > Control > MIDI."),
    m("qu24", "Allen & Heath Qu-24", "ah", 51325, [24, 7, 1, 4], 100, 6, ""),
    m("qu32", "Allen & Heath Qu-32", "ah", 51325, [32, 7, 1, 4], 100, 6, ""),
    sq("sq5", "Allen & Heath SQ-5", "MIDI over TCP (NRPN). The SQ sends no channel names or colours over MIDI."),
    sq("sq6", "Allen & Heath SQ-6", ""),
    sq("sq7", "Allen & Heath SQ-7", ""),
    osc("x32", "Behringer X32", "OSC over UDP 10023. Relay asks for updates every few seconds (/xremote)."),
    osc("m32", "Midas M32", ""),
    Model {
        meters: true,
        ..m("wing", "Behringer WING", "wing", 2223, [40, 16, 4, 16], 999, 16, "OSC over UDP 2223. Relay renews its subscription every few seconds. Level meters are asked for over TCP 2222 and come back over UDP.")
    },
    m("cl1", "Yamaha CL1", "yamaha", 49280, [48, 24, 1, 16], 300, 8, "RCP over TCP 49280. Allow remote control from this computer's address on the console."),
    m("cl3", "Yamaha CL3", "yamaha", 49280, [64, 24, 1, 16], 300, 8, ""),
    m("cl5", "Yamaha CL5", "yamaha", 49280, [72, 24, 1, 16], 300, 8, ""),
    m("ql1", "Yamaha QL1", "yamaha", 49280, [32, 16, 1, 16], 300, 8, ""),
    m("ql5", "Yamaha QL5", "yamaha", 49280, [64, 16, 1, 16], 300, 8, ""),
    m("tf1", "Yamaha TF1", "yamaha", 49280, [40, 20, 1, 8], 100, 8, ""),
    m("tf3", "Yamaha TF3", "yamaha", 49280, [48, 20, 1, 8], 100, 8, ""),
    m("tf5", "Yamaha TF5", "yamaha", 49280, [48, 20, 1, 8], 100, 8, ""),
    m("dm3", "Yamaha DM3", "yamaha", 49280, [16, 6, 1, 8], 200, 32, ""),
    m("dm7", "Yamaha DM7", "yamaha", 49280, [120, 48, 1, 24], 500, 32, ""),
];

pub const FAMILIES: [(&str, &str); 5] = [
    ("ah", "Allen & Heath (MIDI)"),
    ("sq", "Allen & Heath SQ (MIDI)"),
    ("x32", "Behringer X32 / Midas M32 (OSC)"),
    ("wing", "Behringer WING (OSC)"),
    ("yamaha", "Yamaha (RCP)"),
];

pub fn model(id: &str) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.id == id)
}

pub fn family_label(family: &str) -> &'static str {
    FAMILIES.iter().find(|(f, _)| *f == family).map_or("", |(_, l)| l)
}

pub fn strip_key(kind: &str, n: u32) -> String {
    format!("{kind}{n}")
}

/// `("in", 3)` for `"in3"`; `None` for anything that is not a strip key (`(in|mix|main|dca)([1-9]\d{0,2})`).
pub fn parse_strip(key: &str) -> Option<(&'static str, u32)> {
    let kind = KINDS.iter().copied().find(|k| key.starts_with(k))?;
    let digits = &key[kind.len()..];
    let ok = (1..=3).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()) && !digits.starts_with('0');
    ok.then(|| (kind, digits.parse().unwrap_or(0)))
}

pub fn strips(model: &Model) -> Vec<String> {
    KINDS.iter().flat_map(|k| (1..=model.count(k)).map(move |n| strip_key(k, n))).collect()
}

pub fn has_strip(model: &Model, key: &str) -> bool {
    parse_strip(key).is_some_and(|(k, n)| (1..=model.count(k)).contains(&n))
}

pub fn kind_name(kind: &str) -> &'static str {
    match kind {
        "in" => "Input",
        "mix" => "Mix",
        "main" => "Main",
        "dca" => "DCA",
        "grp" => "Group",
        "sgrp" => "Stereo group",
        "smix" => "Stereo mix",
        "mtx" => "Matrix",
        "smtx" => "Stereo matrix",
        "fxs" => "FX send",
        "sfxs" => "Stereo FX send",
        "fxr" => "FX return",
        _ => "Mute group",
    }
}

pub fn default_name(key: &str) -> String {
    let (kind, n) = parse_strip(key).unwrap_or(("in", 0));
    if kind != "main" || n > 1 { format!("{} {n}", kind_name(kind)) } else { "Main".to_owned() }
}

/// `x` rounded to `places` decimals as Python's `round` does (the exact value of the double, ties to even), by way of the text.
pub fn round_to(x: f64, places: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let scale = 10f64.powi(i32::try_from(places).unwrap_or(i32::MAX));
    let y = x * scale;
    // Arithmetic is enough unless the value is all but half way, where only the text knows the double's exact side.
    if y.abs() < 1e12 && ((y - y.floor()) - 0.5).abs() > 1e-3 {
        return y.round() / scale;
    }
    format!("{x:.places$}").parse().unwrap_or(x)
}

/// A level in dB clamped to the faders' range, [`OFF_DB`] for -inf; `None` for NaN.
pub fn clamp_db(value: f64) -> Option<f64> {
    if value.is_nan() {
        return None;
    }
    Some(if value <= OFF_DB { OFF_DB } else { round_to(value.min(MAX_DB), 2) })
}

pub fn db_text(db: Option<f64>) -> String {
    match db {
        None => "?".to_owned(),
        Some(d) if d <= OFF_DB => "-∞".to_owned(),
        Some(d) => format!("{d:+.1}").replace("+0.0", "0.0"),
    }
}

/// One fader law for every touch fader (the X32's four straight pieces): position 0..1 to dB.
pub fn pos_to_db(pos: f64) -> f64 {
    let p = if pos.is_nan() { 1.0 } else { pos.clamp(0.0, 1.0) };
    if p <= 0.0 {
        return OFF_DB;
    }
    let db = if p >= 0.5 {
        p * 40.0 - 30.0
    } else if p >= 0.25 {
        p * 80.0 - 50.0
    } else if p >= 0.0625 {
        p * 160.0 - 70.0
    } else {
        p * 480.0 - 90.0
    };
    if db <= OFF_DB { OFF_DB } else { round_to(db, 2) }
}

pub fn db_to_pos(db: Option<f64>) -> f64 {
    let Some(db) = db.filter(|d| *d > OFF_DB) else { return 0.0 };
    let d = db.min(MAX_DB);
    let p = if d >= -10.0 {
        (d + 30.0) / 40.0
    } else if d >= -30.0 {
        (d + 50.0) / 80.0
    } else if d >= -60.0 {
        (d + 70.0) / 160.0
    } else {
        (d + 90.0) / 480.0
    };
    round_to(p.clamp(0.0, 1.0), 4)
}

/// A strip name a desk can take: printable ASCII, trimmed to the desk's length.
pub fn clean_name(value: &str, limit: usize) -> String {
    if limit == 0 {
        return String::new();
    }
    let plain: String = value.chars().filter(|c| (' '..='~').contains(c)).collect();
    plain.trim().chars().take(limit).collect::<String>().trim().to_owned()
}

/// Epoch seconds now.
pub fn wall() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

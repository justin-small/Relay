//! One Avantis input's processing, as the console holds it, read over AH-Net: preamp, filters, gate, inserts, EQ, compressor, delay, its level,
//! sends and groups.
//!
//! AH-Net is Allen & Heath's own protocol and is not published. The records were worked out from the "Avantis Director" program (V2.03) and compared with one
//! channel's screens on a real Avantis on 2026-12-27. What was not seen on a screen is marked "inferred". A value Relay cannot read is `null`, never a guess.
//!
//! The only things written are single values of the desk's mixer ([`write`]): the mixer takes a value under the number it reports it with. Tried on
//! "Avantis Director" V2.03 offline (2027-01-02), not on a real desk. An object also takes an opcode that sets its whole record (0x000A) and one that
//! resets it (0x000C): neither may be added.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::models::round_to;

/// Ask an object's number by its name.
const LOOK_UP: u16 = 0x0004;
/// Send a parameter's value now and whenever it changes, until the connection closes.
const FOLLOW: u16 = 0x0006;
/// Send the object's whole record.
const READ: u16 = 0x000B;
const FOUND: u16 = 0x0002;
const NOT_FOUND: u16 = 0x0003;
const TAKEN: u16 = 0x0008;

/// The first of the numbers Relay signs its asks with; an answer carries it back.
const OWN: u16 = 0x3100;
const OWN_MIXER: u16 = 0x3000;
const OWN_MAPPER: u16 = 0x3001;
const OWN_METERS: u16 = 0x3002;
const OWN_SOCKET: u16 = 0x3003;

const SOURCES: u16 = 0x1000;
const METERS: u16 = 0x1000;
const BUSES: u16 = 56;
const FX_SENDS: u16 = 16;
const DCAS: u16 = 16;
const DCAS_AND_GROUPS: u16 = 24;
/// Meter points per input in the first group of meters.
const METER_POINTS: usize = 5;

/// Which answer: the number it was signed with and its opcode.
pub type Key = (u16, u16);
pub type Answers = HashMap<Key, Vec<u8>>;

/// A frame of the object protocol.
#[derive(Debug, PartialEq, Eq)]
pub struct Frame {
    pub key: Key,
    pub payload: Vec<u8>,
}

/// What to send, and the answer it brings.
pub struct Ask {
    pub key: Key,
    pub bytes: Vec<u8>,
}

fn frame(object: u16, own: u16, opcode: u16, payload: &[u8]) -> Vec<u8> {
    let len = u16::try_from(payload.len()).unwrap_or(u16::MAX);
    let mut out = vec![0xF0];
    for word in [1, object, own, opcode, len] {
        out.extend(word.to_be_bytes());
    }
    out.extend_from_slice(payload);
    out.push(0xF7);
    out
}

fn look_up(name: &str, own: u16) -> Ask {
    let mut text = name.as_bytes().to_vec();
    text.push(0);
    Ask { key: (own, FOUND), bytes: frame(0, own, LOOK_UP, &text) }
}

fn read(object: u16, own: u16) -> Ask {
    Ask { key: (own, FOUND), bytes: frame(object, own, READ, &[]) }
}

/// `now` asks for the present value too; a meter only streams.
fn follow(object: u16, own: u16, param: u16, wanted: u16, now: bool) -> Ask {
    let mut payload = vec![0, 0];
    for word in [own, param, wanted] {
        payload.extend(word.to_be_bytes());
    }
    payload.extend([0, if now { 0xFF } else { 0 }]);
    Ask { key: (own, param), bytes: frame(object, 3, FOLLOW, &payload) }
}

fn word(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*b.get(at)?, *b.get(at.checked_add(1)?)?]))
}

/// The next object frame, taken off `buf`; `None` when more bytes are needed. A frame ends where its length says, since a value can hold the end byte.
pub fn next(buf: &mut Vec<u8>) -> Option<Frame> {
    loop {
        let start = buf.iter().position(|b| matches!(b, 0xE0 | 0xF0)).unwrap_or(buf.len());
        buf.drain(..start);
        if *buf.first()? == 0xE0 {
            // A session frame: nothing in it is asked for here.
            if buf.len() < 8 {
                return None;
            }
            buf.drain(..8);
            continue;
        }
        let end = 11 + usize::from(word(buf, 9)?);
        if *buf.get(end)? != 0xF7 {
            buf.drain(..1);
            continue;
        }
        let whole: Vec<u8> = buf.drain(..=end).collect();
        let (Some(own), Some(opcode)) = (word(&whole, 3), word(&whole, 7)) else { continue };
        match opcode {
            TAKEN => {}
            // The desk has no object of that name: an answer with nothing in it.
            NOT_FOUND => return Some(Frame { key: (own, FOUND), payload: Vec::new() }),
            _ => return Some(Frame { key: (own, opcode), payload: whole.get(11..end).unwrap_or_default().to_vec() }),
        }
    }
}

// -- what to ask -------------------------------------------------------------------------------------------------------------------
/// An input's processing blocks, by the desk's own names.
const BLOCKS: [(&str, &str); 14] = [
    ("trim", "Digital Attenuator Input Channel "),
    ("model", "Preamp Model Input Channel "),
    ("hpf", "Highpass Filter Input Channel "),
    ("lpf", "Lowpass Filter Input Channel "),
    ("gate", "Gate, Input Channel "),
    ("gate_filter", "SCF Gate, Input Channel "),
    ("gate_key", "Gate side chain source, Input Channel "),
    ("insert_a", "Insert 1, Input Channel "),
    ("peq", "Parametric EQ, Input Channel "),
    ("comp", "Compressor, Input Channel "),
    ("comp_key", "Compressor side chain source, Input Channel "),
    ("insert_b", "Insert 2, Input Channel "),
    ("delay", "Delay, Input Channel "),
    ("direct_out", "Direct Output, Input Channel "),
];

fn block_key(block: &str) -> Key {
    let i = BLOCKS.iter().position(|(b, _)| *b == block).and_then(|i| u16::try_from(i).ok()).unwrap_or(u16::MAX - OWN);
    (OWN + i, FOUND)
}

/// The first asks: the number of everything this input is made of. `n` counts from 1.
pub fn look_ups(n: u16) -> Vec<Ask> {
    let mut asks: Vec<Ask> = BLOCKS
        .iter()
        .map(|(block, name)| look_up(&format!("{name}{n:02}"), block_key(block).0))
        .collect();
    asks.extend([look_up("Input Mixer", OWN_MIXER), look_up("Channel Mapper", OWN_MAPPER), look_up("Metering Sources", OWN_METERS)]);
    asks
}

fn object(found: &Answers, key: Key) -> Option<u16> {
    found.get(&key).and_then(|p| word(p, 0))
}

/// The values of one input in the desk's mixer. `ch` counts from 0.
struct Strip {
    ch: u16,
}

impl Strip {
    const fn one(&self, base: u16) -> u16 {
        base + self.ch
    }

    const fn of(&self, base: u16, per: u16, i: u16) -> u16 {
        base + self.ch * per + i
    }

    fn all(&self) -> Vec<u16> {
        let mut out: Vec<u16> = [FADER, MAIN, MONO, MUTE, PAN, HELD].iter().map(|b| self.one(*b)).collect();
        for base in [IN_GROUP, SEND_ON, SEND_PRE, SEND_LEVEL, SEND_PAN] {
            out.extend((0..BUSES).map(|i| self.of(base, BUSES, i)));
        }
        out.extend((0..DCAS_AND_GROUPS).map(|i| self.of(IN_DCA, DCAS_AND_GROUPS, i)));
        out.extend((0..FX_SENDS).map(|i| self.of(FX_LEVEL, FX_SENDS, i)));
        out
    }
}

const FX_LEVEL: u16 = 0x2500;
const FADER: u16 = 0x2B00;
const MAIN: u16 = 0x2B60;
const MONO: u16 = 0x2BC0;
const MUTE: u16 = 0x2C20;
const PAN: u16 = 0x2C80;
const IN_GROUP: u16 = 0x3040;
const SEND_ON: u16 = 0x4540;
const SEND_PRE: u16 = 0x5A40;
const SEND_LEVEL: u16 = 0x6F40;
const SEND_PAN: u16 = 0x8440;
const IN_DCA: u16 = 0x9940;
/// Muted by a DCA, a mute group or solo in place.
const HELD: u16 = 0xA240;

/// The second asks: every value, from the numbers the first brought.
pub fn values(n: u16, found: &Answers) -> Vec<Ask> {
    let ch = n.saturating_sub(1).min(95);
    let mut asks: Vec<Ask> = BLOCKS.iter().filter_map(|(block, _)| Some(read(object(found, block_key(block))?, block_key(block).0))).collect();
    if let Some(mixer) = object(found, (OWN_MIXER, FOUND)) {
        asks.extend(Strip { ch }.all().into_iter().map(|p| follow(mixer, OWN_MIXER, p, p, true)));
    }
    if let Some(mapper) = object(found, (OWN_MAPPER, FOUND)) {
        asks.push(follow(mapper, OWN_MAPPER, SOURCES, SOURCES, true));
    }
    if let Some(meters) = object(found, (OWN_METERS, FOUND)) {
        asks.push(follow(meters, OWN_METERS, METERS, METERS + 1, false));
    }
    asks
}

/// What is patched to the input: the desk's source type and its index from 0.
fn source(n: u16, got: &Answers) -> Option<(u8, u16)> {
    let at = usize::from(n.checked_sub(1)?) * 3;
    let table = got.get(&(OWN_MAPPER, SOURCES))?;
    Some((*table.get(at)?, word(table, at + 1)?))
}

/// The third ask: the number of the preamp on the input's socket, when it has one.
pub fn preamp_look_up(n: u16, got: &Answers) -> Option<Ask> {
    let (kind, i) = source(n, got)?;
    let socket = i.checked_add(1)?;
    let name = match kind {
        0 if i < 12 => format!("StageBox Analogue Input, Number {socket:02}"),
        1 => format!("StageBox Port B Analogue Input, Slot 1, Number {socket:02}"),
        // The desk's own spelling: no comma after the 2.
        2 => format!("StageBox Port B Analogue Input, Slot 2 Number {socket:02}"),
        3 => format!("StageBox GX Analogue Input, Number {socket:02}"),
        _ => return None,
    };
    Some(look_up(&name, OWN_SOCKET))
}

pub fn preamp_read(found: &Answers) -> Option<Ask> {
    Some(read(object(found, (OWN_SOCKET, FOUND))?, OWN_SOCKET))
}

/// The socket patched to the input as the desk's MIDI control names it, when it is one that control reaches.
fn control_socket(n: u16, got: &Answers) -> Option<Value> {
    match source(n, got)? {
        (0, i) if i < 12 => Some(json!({"socket": "local", "n": i + 1})),
        (3, i) if i < 64 => Some(json!({"socket": "slink", "n": i + 1})),
        _ => None,
    }
}

// -- the values Relay writes ----------------------------------------------------------------------------------------------------------
/// Furthest a pan goes to either side.
pub const PAN_MAX: i32 = PAN_MIDDLE;

/// One value of an input's strip in the desk's mixer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Steps right of the middle, within [`PAN_MAX`].
    Pan(i32),
    /// Whether the send to bus `bus` is taken before the fader.
    Pre { bus: u16, on: bool },
    /// Whether the input is in the group on bus `bus`.
    Group { bus: u16, on: bool },
}

/// The frame that sets `change` on input `n` (from 1), the ask that reads it back, and the value that ask should then bring.
/// `None` without the mixer's number, or for an input, bus or pan the desk does not have.
pub fn write(n: u16, change: Change, found: &Answers) -> Option<(Vec<u8>, Ask, Vec<u8>)> {
    let mixer = object(found, (OWN_MIXER, FOUND))?;
    let strip = Strip { ch: n.checked_sub(1).filter(|ch| *ch < 96)? };
    let bus_param = |base, bus| (bus < BUSES).then(|| strip.of(base, BUSES, bus));
    let (param, value) = match change {
        Change::Pan(steps) => {
            let raw = (-PAN_MAX..=PAN_MAX).contains(&steps).then(|| u16::try_from(steps + PAN_MIDDLE).ok())??;
            (strip.one(PAN), raw.to_be_bytes().to_vec())
        }
        Change::Pre { bus, on } => (bus_param(SEND_PRE, bus)?, vec![u8::from(on)]),
        Change::Group { bus, on } => (bus_param(IN_GROUP, bus)?, vec![u8::from(on)]),
    };
    Some((frame(mixer, OWN_MIXER, param, &value), follow(mixer, OWN_MIXER, param, param, true), value))
}

// -- one bus across the inputs, and the inputs' meters --------------------------------------------------------------------------------
/// The ask that finds the desk's mixer, for [`bus_values`].
pub fn mixer_look_up() -> Vec<Ask> {
    vec![look_up("Input Mixer", OWN_MIXER)]
}

/// What inputs 1 to `inputs` send to bus `bus` (from 0, in the order of [`Buses::names`]).
pub fn bus_values(bus: u16, inputs: u16, found: &Answers) -> Vec<Ask> {
    let Some(mixer) = object(found, (OWN_MIXER, FOUND)).filter(|_| bus < BUSES) else { return Vec::new() };
    (0..inputs.min(96))
        .flat_map(|ch| [SEND_ON, SEND_PRE, SEND_LEVEL].map(|base| Strip { ch }.of(base, BUSES, bus)))
        .map(|p| follow(mixer, OWN_MIXER, p, p, true))
        .collect()
}

/// `{"in1": {"on", "pre", "db"}, …}`; what the desk left out is `null`.
pub fn bus_sends(bus: u16, inputs: u16, got: &Answers) -> Value {
    let mut out = serde_json::Map::new();
    for ch in 0..inputs.min(96) {
        let mix = Mix { got, strip: Strip { ch } };
        let at = |base| mix.strip.of(base, BUSES, bus);
        out.insert(format!("in{}", ch + 1), json!({"on": mix.on(at(SEND_ON)), "pre": mix.on(at(SEND_PRE)), "db": mix.level(at(SEND_LEVEL))}));
    }
    Value::Object(out)
}

pub fn meters_look_up() -> Vec<Ask> {
    vec![look_up("Metering Sources", OWN_METERS)]
}

/// Ask for the inputs' meters until the connection closes.
pub fn meters_follow(found: &Answers) -> Option<Ask> {
    Some(follow(object(found, (OWN_METERS, FOUND))?, OWN_METERS, METERS, METERS + 1, false))
}

/// Each input's level before its fader, from a frame of [`meters_follow`]; `None` for any other frame. The desk's silence is -96.
pub fn input_levels(f: &Frame) -> Option<Vec<Option<f64>>> {
    (f.key == (OWN_METERS, METERS)).then(|| f.payload.as_chunks::<{ METER_POINTS * 2 }>().0.iter().take(96).map(|b| word(b, 0).and_then(db)).collect())
}

// -- what the numbers mean ---------------------------------------------------------------------------------------------------------
/// The width a console shows for each step, widest first (in octaves).
const WIDTHS: [&str; 25] =
    ["1.5", "1.4", "1.3", "1.2", "1.1", "1", "0.95", "0.9", "0.85", "0.8", "3/4", "0.7", "2/3", "0.6", "0.55", "0.5", "0.45", "0.4", "1/3", "0.3", "1/4", "0.2", "1/6", "0.13", "1/9"];
const RATIOS: [&str; 41] = [
    "1", "1.03", "1.05", "1.07", "1.1", "1.15", "1.2", "1.25", "1.3", "1.35", "1.4", "1.5", "1.6", "1.7", "1.8", "1.9", "2", "2.3", "2.5", "2.7", "3", "3.3", "3.5", "3.7", "4", "4.3", "4.5", "4.7", "5",
    "5.3", "5.5", "5.7", "6", "7", "8", "10", "12", "16", "20", "40", "Infinity",
];
const COMPRESSORS: [&str; 11] = ["Manual Peak", "Manual RMS", "Opto", "16T", "16VU", "Ducker", "Amplifier 76", "Dyna Comp", "Level Amp", "Bus", "Distressor"];
const GATES: [&str; 4] = ["Gate", "Ducker", "Dual Threshold Expander", "Source Expander"];
const TUBES: [&str; 6] = ["Pentode", "Triode", "Warm Pentode", "Dual Pentode", "Pentode Triode", "Hi Drive"];
const HPF_SLOPES: [&str; 5] = ["12 dB Butterworth", "18 dB Butterworth", "24 dB Butterworth", "18 dB Bessel", "48 dB Butterworth"];
const LPF_SLOPES: [&str; 3] = ["12 dB Butterworth", "24 dB Butterworth", "48 dB Butterworth"];
const BANDS: [&str; 5] = ["Bell", "LF shelf", "HF shelf", "Low pass", "High pass"];
/// A pan's middle; a step to the right is one more.
const PAN_MIDDLE: i32 = 37;

fn pick<'a>(names: &[&'a str], i: impl Into<usize>) -> Option<&'a str> {
    names.get(i.into()).copied()
}

fn hz(v: u16) -> f64 {
    round_to(4.0 * (f64::from(v) / 4608.0).exp2(), 2)
}

fn ms(v: u16) -> f64 {
    round_to(10f64.powf((f64::from(v) - 1.0) * 0.000_167_846_679_687_5) / 1000.0, 3)
}

/// A signed level of a processing block; its lowest value is off.
fn db(v: u16) -> Option<f64> {
    let v = v.cast_signed();
    (v > -0x7FFF).then(|| round_to(f64::from(v) / 256.0, 2))
}

/// A level of the mixer: off reads as -90, as it does everywhere else in this module.
fn mix_db(v: u16) -> f64 {
    round_to((f64::from(v) - 32768.0) / 256.0, 2).max(crate::models::OFF_DB)
}

/// A record of at least `len` bytes.
fn record<'a>(got: &'a Answers, block: &str, len: usize) -> Option<&'a [u8]> {
    got.get(&block_key(block)).map(Vec::as_slice).filter(|r| r.len() >= len)
}

fn flag(r: &[u8], at: usize) -> Option<bool> {
    r.get(at).map(|b| *b != 0)
}

fn trim(got: &Answers) -> Option<Value> {
    let r = record(got, "trim", 5)?;
    Some(json!({"db": db(word(r, 1)?), "polarity": flag(r, 3)?}))
}

/// The console's valve preamp model. Seen on a screen: the tube stage, its tube, level and drive. The dual stage's own controls are not read.
fn preamp_model(got: &Answers) -> Option<Value> {
    let r = record(got, "model", 18)?;
    let kind = *r.get(1)?;
    let mut out = json!({"model": pick(&["Off", "Dual stage valve", "Tube stage"], kind), "in": kind != 0 && flag(r, 2)?});
    if kind == 2 {
        out["tube"] = json!(pick(&TUBES, (word(r, 14)? ^ 0x8000) >> 4));
        out["level"] = json!(mix_db(word(r, 12)?));
        out["drive"] = json!(round_to(f64::from(word(r, 16)?.min(255)) / 2.55, 0));
    }
    Some(out)
}

fn hpf(got: &Answers) -> Option<Value> {
    let r = record(got, "hpf", 5)?;
    Some(json!({"hz": hz(word(r, 1)?), "slope": pick(&HPF_SLOPES, *r.get(3)?), "in": !flag(r, 4)?}))
}

fn lpf(got: &Answers) -> Option<Value> {
    let r = record(got, "lpf", 11)?;
    Some(json!({"hz": hz(word(r, 3)?), "slope": pick(&LPF_SLOPES, *r.get(8)?), "in": !flag(r, 10)?}))
}

/// The filter in front of a gate's or compressor's detector: two bands (a low cut, then a high cut) and one bypass.
fn key_filter(r: &[u8], at: usize) -> Option<Value> {
    Some(json!({"low": hz(word(r, at + 2)?), "high": hz(word(r, at + 11)?), "in": !flag(r, at + 18)?}))
}

/// What a gate or compressor listens to.
fn key_source(got: &Answers, block: &str, n: u16) -> Option<Value> {
    let r = record(got, block, 3)?;
    let (kind, i) = (*r.get(1)?, u16::from(*r.get(2)?) + 1);
    Some(match kind {
        1 if i == n => json!("Self keyed"),
        1 => json!(format!("Input {i}")),
        _ => Value::Null,
    })
}

fn gate(got: &Answers, n: u16) -> Option<Value> {
    let r = record(got, "gate", 19)?;
    let kind = *r.get(1)?;
    let mut out = json!({
        "type": pick(&GATES, kind), "in": flag(r, 18)?, "depth": db(word(r, 8)?),
        "attack": ms(word(r, 15)?), "hold": ms(word(r, 10)?), "release": ms(word(r, 13)?),
        "key": key_source(got, "gate_key", n), "filter": record(got, "gate_filter", 23).and_then(|f| key_filter(f, 1)),
    });
    match kind {
        0 | 1 => out["threshold"] = json!(db(word(r, 2)?)),
        2 => {
            out["upper"] = json!(db(word(r, 4)?));
            out["lower"] = json!(db(word(r, 6)?));
        }
        _ => {}
    }
    Some(out)
}

/// Inferred: seen as 0 on inputs whose insert is unassigned and 1 on others. What is inserted is not in this record.
fn insert(got: &Answers, block: &str) -> Option<Value> {
    Some(json!({"used": flag(record(got, block, 3)?, 1)?}))
}

fn peq(got: &Answers) -> Option<Value> {
    let r = record(got, "peq", 38)?;
    let bands: Vec<Value> = r
        .get(1..37)?
        .as_chunks::<9>()
        .0
        .iter()
        .filter_map(|b| {
            Some(json!({"db": db(word(b, 0)?), "hz": hz(word(b, 2)?), "width": pick(&WIDTHS, *b.get(4)?), "type": pick(&BANDS, *b.get(6)?), "in": !flag(b, 8)?}))
        })
        .collect();
    Some(json!({"in": !flag(r, 37)?, "bands": bands}))
}

fn comp(got: &Answers, n: u16) -> Option<Value> {
    let r = record(got, "comp", 88)?;
    let kind = *r.get(1)?;
    let mut out = json!({"type": pick(&COMPRESSORS, kind), "in": flag(r, 2)?, "key": key_source(got, "comp_key", n), "filter": key_filter(r, 68), "read": kind <= 1});
    // The other compressors keep their controls elsewhere in the record, in units of their own.
    if kind <= 1 {
        out["threshold"] = json!(db(word(r, 8)?));
        out["ratio"] = json!(pick(&RATIOS, word(r, 14)?));
        out["attack"] = json!(ms(word(r, 10)?));
        out["release"] = json!(ms(word(r, 12)?));
        out["gain"] = json!(db(word(r, 16)?));
        out["soft_knee"] = json!(flag(r, 18)?);
        out["parallel"] = json!(flag(r, 7)?);
    }
    Some(out)
}

/// Inferred: the time counts samples at the desk's 96 kHz.
fn delay(got: &Answers) -> Option<Value> {
    let r = record(got, "delay", 4)?;
    Some(json!({"ms": round_to(f64::from(word(r, 1)?) / 96.0, 2), "in": !flag(r, 3)?}))
}

fn direct_out(got: &Answers) -> Option<Value> {
    Some(json!({"db": db(word(record(got, "direct_out", 3)?, 1)?)}))
}

fn preamp(got: &Answers) -> Option<Value> {
    let r = got.get(&(OWN_SOCKET, FOUND)).filter(|r| r.len() >= 5)?;
    Some(json!({"gain": db(word(r, 1)?), "pad": flag(r, 3)?, "phantom": flag(r, 4)?}))
}

/// What the desk calls its buses, in the order its mixer keeps them.
#[derive(Default)]
pub struct Buses {
    /// Groups, then mono auxes, then each stereo aux twice (left, right). Only this order was seen, on a show without stereo groups.
    pub names: Vec<String>,
    /// How many of `names` are groups, which an input is assigned to rather than sent to.
    pub groups: usize,
    /// The desk's own numbers of those groups.
    pub grps: Vec<String>,
    pub dcas: Vec<String>,
}

struct Mix<'a> {
    got: &'a Answers,
    strip: Strip,
}

impl Mix<'_> {
    fn raw(&self, param: u16) -> Option<u16> {
        match self.got.get(&(OWN_MIXER, param))?.as_slice() {
            [one] => Some(u16::from(*one)),
            [high, low] => Some(u16::from_be_bytes([*high, *low])),
            _ => None,
        }
    }

    fn on(&self, param: u16) -> Option<bool> {
        self.raw(param).map(|v| v != 0)
    }

    fn level(&self, param: u16) -> Option<f64> {
        self.raw(param).map(mix_db)
    }

    /// Steps to the right of the middle; to the left is less than 0.
    fn pan(&self, param: u16) -> Option<i32> {
        self.raw(param).map(|v| i32::from(v) - PAN_MIDDLE)
    }

    /// `None` when the desk left a level out: "nothing is sent" would then be a guess.
    fn sends(&self, buses: &Buses) -> Option<Vec<Value>> {
        let mut out = Vec::new();
        for i in (0..BUSES).filter(|i| usize::from(*i) >= buses.groups) {
            let at = |base| self.strip.of(base, BUSES, i);
            let (name, level) = (buses.names.get(usize::from(i)), self.level(at(SEND_LEVEL))?);
            // A bus Relay cannot name is only worth a line when something goes to it.
            if name.is_none() && level <= crate::models::OFF_DB {
                continue;
            }
            let name = name.cloned().unwrap_or_else(|| format!("Bus {}", i + 1));
            out.push(json!({"name": name, "on": self.on(at(SEND_ON)), "pre": self.on(at(SEND_PRE)), "db": level, "pan": self.pan(at(SEND_PAN))}));
        }
        Some(out)
    }

    fn fx(&self) -> Option<Vec<Value>> {
        let mut out = Vec::new();
        for i in 0..FX_SENDS {
            let level = self.level(self.strip.of(FX_LEVEL, FX_SENDS, i))?;
            if level > crate::models::OFF_DB {
                out.push(json!({"n": i + 1, "db": level}));
            }
        }
        Some(out)
    }

    /// Those of `names` whose switch is on; `None` when there are no names to go by or the desk left a switch out.
    fn assigned(&self, base: u16, per: u16, names: &[String]) -> Option<Vec<String>> {
        if names.is_empty() {
            return None;
        }
        let mut out = Vec::new();
        for (i, name) in (0..per).zip(names) {
            if self.on(self.strip.of(base, per, i))? {
                out.push(name.clone());
            }
        }
        Some(out)
    }

    fn mute_groups(&self) -> Option<Vec<u16>> {
        let mut out = Vec::new();
        for i in DCAS..DCAS_AND_GROUPS {
            if self.on(self.strip.of(IN_DCA, DCAS_AND_GROUPS, i))? {
                out.push(i - DCAS + 1);
            }
        }
        Some(out)
    }
}

/// Everything read of input `n`, for the page. What the desk did not answer is `null`.
pub fn describe(n: u16, got: &Answers, buses: &Buses) -> Value {
    let mix = Mix { got, strip: Strip { ch: n.saturating_sub(1).min(95) } };
    let one = |base| mix.strip.one(base);
    let meter = got.get(&(OWN_METERS, METERS)).and_then(|m| word(m, usize::from(n.saturating_sub(1)) * METER_POINTS * 2)).and_then(db);
    let from = source(n, got).map(|(kind, i)| if kind == 0x11 { "Nothing".to_owned() } else { crate::showfile::avantis_source_label(kind, i) });
    json!({
        "channel": n,
        "source": from,
        "socket": control_socket(n, got),
        "preamp": preamp(got),
        "trim": trim(got),
        "model": preamp_model(got),
        "hpf": hpf(got),
        "lpf": lpf(got),
        "gate": gate(got, n),
        "insert_a": insert(got, "insert_a"),
        "peq": peq(got),
        "comp": comp(got, n),
        "insert_b": insert(got, "insert_b"),
        "delay": delay(got),
        "direct_out": direct_out(got),
        "level": {
            "fader": mix.level(one(FADER)), "muted": mix.on(one(MUTE)), "held": mix.on(one(HELD)), "pan": mix.pan(one(PAN)),
            "main": mix.on(one(MAIN)), "mono": mix.on(one(MONO)), "meter": meter,
        },
        "sends": mix.sends(buses),
        "fx": mix.fx(),
        "groups": mix.assigned(IN_GROUP, BUSES, buses.names.get(..buses.groups).unwrap_or_default()),
        "grps": mix.assigned(IN_GROUP, BUSES, &buses.grps).map(|on| on.iter().filter_map(|n| n.parse::<u32>().ok()).collect::<Vec<_>>()),
        "dcas": mix.assigned(IN_DCA, DCAS_AND_GROUPS, &buses.dcas),
        "mute_groups": mix.mute_groups(),
    })
}

//! Allen & Heath over MIDI on TCP 51325 (`ah.py`): Avantis, dLive, GLD and Qu share one codec, the SQ has its own.
//!
//! From Allen & Heath's published MIDI protocols and the Companion modules for Avantis, SQ and GLD (MIT):
//!
//! * **Avantis, dLive, GLD, Qu.** A mute is Note On with velocity 0x7F (muted) or 0x3F (unmuted), followed by the same note at velocity 0. A fader is NRPN:
//!   `BN 63 <ch> BN 62 17 BN 06 <level>`, where level 0x6B is 0 dB and each step is half a dB (0x00 is off). Names and colours are SysEx: header, MIDI
//!   channel, then `03 <ch> name` to set, `01 <ch>` to ask, `02 <ch> name` the answer, and `06`/`04`/`05` for colours. A scene is `BN 00 <bank> CN <program>`.
//!   Avantis and dLive spread strips over the base channel and the four after it; GLD and Qu use one channel.
//! * **SQ.** Everything is NRPN with a 14-bit value (`BN 63 MSB BN 62 LSB BN 06 VC BN 26 VF`), and `BN 60 7F` after an address asks the desk for its value.
//!   The level law is Allen & Heath's "linear taper". The SQ has no names or colours over MIDI.
//! * **AH-Net** (Avantis, port 51321): Allen & Heath's own, undocumented protocol, used only when the operator turns it on, to read every input fader and
//!   the scene names, which MIDI does not give. It may change with new firmware.

use std::collections::HashMap;

use crate::models::{round_to, Model, OFF_DB};

pub const SYSEX: [u8; 8] = [0xF0, 0x00, 0x00, 0x1A, 0x50, 0x10, 0x01, 0x00];
pub const SYSEX_QU: [u8; 8] = [0xF0, 0x00, 0x00, 0x1A, 0x50, 0x11, 0x01, 0x00];
pub const COLOURS: [&str; 8] = ["off", "red", "green", "yellow", "blue", "purple", "cyan", "white"];

// -- the MIDI byte stream -------------------------------------------------------------------------------------------------------
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Midi {
    Note { ch: u8, note: u8, vel: u8 },
    Cc { ch: u8, ctl: u8, val: u8 },
    Pc { ch: u8, program: u8 },
    Sysex(Vec<u8>),
}

/// Turns a TCP byte stream into events, keeping running status and partial messages across reads.
#[derive(Default)]
pub struct MidiParser {
    buf: Vec<u8>,
    status: u8,
}

impl MidiParser {
    pub const MAX_SYSEX: usize = 512;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, data: &[u8]) -> Vec<Midi> {
        self.buf.extend_from_slice(data);
        let b = &self.buf;
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            let x = b[i];
            if x == 0xF0 {
                let Some(end) = b[i + 1..].iter().position(|v| *v == 0xF7).map(|p| p + i + 1) else {
                    if b.len() - i > Self::MAX_SYSEX {
                        i = b.len(); // junk that never ends: drop it
                    }
                    break;
                };
                out.push(Midi::Sysex(b[i..=end].to_vec()));
                i = end + 1;
                continue;
            }
            if x >= 0xF0 {
                // Real-time and other system bytes: not ours.
                i += 1;
                continue;
            }
            let start = i;
            let st = if x & 0x80 != 0 {
                i += 1;
                x
            } else if self.status != 0 {
                self.status // running status
            } else {
                i += 1;
                continue;
            };
            self.status = st;
            let kind = st & 0xF0;
            let need = if kind == 0xC0 || kind == 0xD0 { 1 } else { 2 };
            if i + need > b.len() {
                i = start; // wait for the rest
                break;
            }
            let d = &b[i..i + need];
            if let Some(cut) = d.iter().position(|v| v & 0x80 != 0) {
                // Cut short by a new status byte: read that one next.
                i += cut;
                continue;
            }
            i += need;
            let ch = st & 0x0F;
            match kind {
                0x90 => out.push(Midi::Note { ch, note: d[0], vel: d[1] }),
                0xB0 => out.push(Midi::Cc { ch, ctl: d[0], val: d[1] }),
                0xC0 => out.push(Midi::Pc { ch, program: d[0] }),
                _ => {}
            }
        }
        self.buf.drain(..i);
        out
    }
}

/// dB to the 7-bit fader value of Avantis, dLive, GLD and Qu (0x6B is 0 dB, two steps a dB).
pub fn ah_level(db: f64) -> u8 {
    if db <= -54.0 {
        return 0;
    }
    (107.0 + 2.0 * db).round_ties_even().clamp(1.0, 127.0) as u8
}

pub fn ah_db(value: i64) -> f64 {
    if value <= 0 { OFF_DB } else { (value - 107) as f64 / 2.0 }
}

// -- Avantis, dLive, GLD, Qu ----------------------------------------------------------------------------------------------------
pub const PREAMP_MIN_DB: f64 = 5.0;
pub const PREAMP_MAX_DB: f64 = 60.0;

fn nrpn(a: Address, parameter: u8, value: u8) -> Vec<u8> {
    let cc = 0xB0 | a.channel;
    vec![cc, 0x63, a.number, cc, 0x62, parameter, cc, 0x06, value]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Address {
    /// MIDI channel (0-15), the base already added.
    pub channel: u8,
    /// The note / NRPN channel byte.
    pub number: u8,
}

pub enum Sysex {
    Name(String, String),
    Colour(String, String),
}

/// Encode and decode for one Avantis, dLive, GLD or Qu desk on base MIDI channel `base` (1-16).
pub struct Ah {
    pub model: &'static Model,
    pub base: u8,
    split: bool,
    header: [u8; 8],
    back: HashMap<(u8, u8), String>,
}

impl Ah {
    pub fn new(model: &'static Model, base: i64) -> Self {
        let mut ah = Self {
            model,
            base: (base - 1).clamp(0, 15) as u8,
            split: matches!(model.id, "avantis" | "dlive"),
            header: if model.id.starts_with("qu") { SYSEX_QU } else { SYSEX },
            back: HashMap::new(),
        };
        for kind in crate::models::KINDS {
            for n in 1..=model.count(kind) {
                if let Some(a) = ah.address(kind, n) {
                    ah.back.insert((a.channel, a.number), format!("{kind}{n}"));
                }
            }
        }
        ah
    }

    pub fn address(&self, kind: &str, n: u32) -> Option<Address> {
        let i = n.checked_sub(1)?;
        let (offset, number) = if self.split {
            match kind {
                "in" => (0, i),
                "mix" => (2, i),
                "main" => (4, 0x30 + i),
                "dca" => (4, 0x36 + i),
                "grp" => (1, i),
                "sgrp" => (1, 0x40 + i),
                "smix" => (2, 0x40 + i),
                "mtx" => (3, i),
                "smtx" => (3, 0x40 + i),
                "fxs" => (4, i),
                "sfxs" => (4, 0x10 + i),
                "fxr" => (4, 0x20 + i),
                "mgrp" => (4, 0x46 + i),
                _ => return None,
            }
        } else if self.model.id == "gld" {
            match kind {
                "in" => (0, 0x20 + i),
                "mix" => (0, 0x60 + i),
                "dca" => (0, 0x10 + i),
                _ => return None,
            }
        } else {
            match kind {
                "in" => (0, 0x20 + i),
                "mix" => (0, 0x60 + i),
                "main" => (0, 0x67),
                "dca" => (0, 0x10 + i),
                _ => return None,
            }
        };
        let number = u8::try_from(number).ok()?;
        (self.base + offset <= 15).then_some(Address { channel: self.base + offset, number })
    }

    pub fn strip_at(&self, channel: u8, number: u8) -> Option<&str> {
        self.back.get(&(channel, number)).map(String::as_str)
    }

    // commands
    pub fn mute(&self, a: Address, on: bool) -> Vec<u8> {
        let st = 0x90 | a.channel;
        vec![st, a.number, if on { 0x7F } else { 0x3F }, st, a.number, 0x00]
    }

    pub fn fader(&self, a: Address, db: f64) -> Vec<u8> {
        nrpn(a, 0x17, ah_level(db))
    }

    pub fn name(&self, a: Address, name: &str) -> Vec<u8> {
        let mut out = self.header.to_vec();
        out.extend_from_slice(&[a.channel, 0x03, a.number]);
        out.extend(name.bytes().filter(u8::is_ascii).take(8));
        out.push(0xF7);
        out
    }

    pub fn colour(&self, a: Address, colour: &str) -> Vec<u8> {
        let c = COLOURS.iter().position(|x| *x == colour).unwrap_or(0) as u8;
        let mut out = self.header.to_vec();
        out.extend_from_slice(&[a.channel, 0x06, a.number, c, 0xF7]);
        out
    }

    pub fn ask_name(&self, a: Address) -> Vec<u8> {
        let mut out = self.header.to_vec();
        out.extend_from_slice(&[a.channel, 0x01, a.number, 0xF7]);
        out
    }

    pub fn ask_colour(&self, a: Address) -> Vec<u8> {
        let mut out = self.header.to_vec();
        out.extend_from_slice(&[a.channel, 0x04, a.number, 0xF7]);
        out
    }

    pub fn scene(&self, number: i64) -> Vec<u8> {
        let s = number - 1;
        vec![0xB0 | self.base, 0x00, ((s >> 7) & 0x7F) as u8, 0xC0 | self.base, (s & 0x7F) as u8]
    }

    /// An input's send to a mix (`None`: off, as -inf). Avantis and dLive use SysEx 0D; GLD an NRPN; Qu has none here.
    pub fn send(&self, inp: u32, mix: u32, db: Option<f64>) -> Option<Vec<u8>> {
        let a = self.address("in", inp)?;
        if !(1..=self.model.count("mix")).contains(&mix) {
            return None;
        }
        let level = db.map_or(0, ah_level);
        if self.split {
            return Some(self.send_between(a, self.address("mix", mix)?, db));
        }
        if self.model.id == "gld" {
            let cc = 0xB0 | a.channel;
            return Some(vec![cc, 0x63, a.number, cc, 0x62, 0x20 + mix as u8 - 1, cc, 0x06, level]);
        }
        None
    }

    /// Avantis and dLive: one strip's send into an aux mix, FX send or matrix (`None`: off, as -inf).
    pub fn send_between(&self, from: Address, to: Address, db: Option<f64>) -> Vec<u8> {
        let mut out = self.header.to_vec();
        out.extend_from_slice(&[from.channel, 0x0D, from.number, to.channel, to.number, db.map_or(0, ah_level), 0xF7]);
        out
    }

    /// Put a strip on the main mix, or take it off (NRPN 0x18).
    pub fn main_assign(&self, a: Address, on: bool) -> Vec<u8> {
        nrpn(a, 0x18, if on { 0x7F } else { 0x3F })
    }

    /// Put a strip in DCA `n` (1-16), or take it out (NRPN 0x40).
    pub fn dca_assign(&self, a: Address, n: u8, on: bool) -> Vec<u8> {
        nrpn(a, 0x40, if on { 0x40 } else { 0x00 } + n.saturating_sub(1).min(15))
    }

    /// Put a strip in mute group `n` (1-8), or take it out (NRPN 0x40).
    pub fn mute_group_assign(&self, a: Address, n: u8, on: bool) -> Vec<u8> {
        nrpn(a, 0x40, if on { 0x50 } else { 0x10 } + n.saturating_sub(1).min(7))
    }

    /// Avantis preamps, by socket: 0-11 are the local XLRs, 64-127 the S-Link sockets. Gain is a pitch bend, `EN <socket> <level>`, where the
    /// level runs evenly from +5 dB (0) to +60 dB (127). Not in Allen & Heath's published protocol: the bytes are dlive-midi-tools' (MIT), checked
    /// against Director's state.
    pub fn preamp_gain(&self, socket: u8, db: f64) -> Vec<u8> {
        let level = ((db.clamp(PREAMP_MIN_DB, PREAMP_MAX_DB) - PREAMP_MIN_DB) * 127.0 / (PREAMP_MAX_DB - PREAMP_MIN_DB)).round_ties_even() as u8;
        vec![0xE0 | self.base, socket & 0x7F, level]
    }

    pub fn preamp_pad(&self, socket: u8, on: bool) -> Vec<u8> {
        self.preamp_switch(0x09, socket, on)
    }

    /// 48V phantom power.
    pub fn preamp_phantom(&self, socket: u8, on: bool) -> Vec<u8> {
        self.preamp_switch(0x0C, socket, on)
    }

    fn preamp_switch(&self, command: u8, socket: u8, on: bool) -> Vec<u8> {
        let mut out = self.header.to_vec();
        out.extend_from_slice(&[self.base, command, socket & 0x7F, if on { 0x7F } else { 0x00 }, 0xF7]);
        out
    }

    /// A name or colour answer; `None` for anything else.
    pub fn sysex(&self, frame: &[u8]) -> Option<Sysex> {
        let h = self.header.len();
        if frame.len() < h + 4 || frame[..h] != self.header || frame[frame.len() - 1] != 0xF7 {
            return None;
        }
        let (ch, cmd, num) = (frame[h], frame[h + 1], frame[h + 2]);
        let key = self.strip_at(ch, num)?.to_owned();
        let body = &frame[h + 3..frame.len() - 1];
        if cmd == 0x02 {
            let text: String = body.iter().map(|b| if b.is_ascii() { *b as char } else { '\u{FFFD}' }).collect();
            return Some(Sysex::Name(key, text.trim_end_matches(['\0', ' ']).to_owned()));
        }
        if cmd == 0x05 && body.len() == 1 && usize::from(body[0]) < COLOURS.len() {
            return Some(Sysex::Colour(key, COLOURS[usize::from(body[0])].to_owned()));
        }
        None
    }
}

// -- SQ -------------------------------------------------------------------------------------------------------------------------
pub const SQ_MIXES: u32 = 12;
pub const SQ_SEND_LEVEL: (u8, u8) = (0x40, 0x44);
pub const SQ_SEND_ASSIGN: (u8, u8) = (0x60, 0x44);

fn sq_mute_base(kind: &str) -> (u8, u8) {
    match kind {
        "in" => (0x00, 0x00),
        "main" => (0x00, 0x44),
        "mix" => (0x00, 0x45),
        _ => (0x02, 0x00),
    }
}

pub fn sq_level_base(kind: &str) -> (u8, u8) {
    match kind {
        "in" => (0x40, 0x00),
        "main" => (0x4F, 0x00),
        "mix" => (0x4F, 0x01),
        _ => (0x4F, 0x20),
    }
}

pub fn param(base: (u8, u8), offset: u32) -> (u8, u8) {
    let p = (u32::from(base.0) << 7 | u32::from(base.1)) + offset;
    (((p >> 7) & 0x7F) as u8, (p & 0x7F) as u8)
}

pub fn sq_level(db: f64) -> (u8, u8) {
    if db <= -89.9 {
        return (0, 0);
    }
    let v = (15196.0 + db.min(10.0) * 118.775) as i64;
    (((v >> 7) & 0x7F) as u8, (v & 0x7F) as u8)
}

pub fn sq_db(vc: u8, vf: u8) -> f64 {
    let v = (i64::from(vc) << 7) | i64::from(vf);
    let db = (v - 15196) as f64 / 118.775;
    if db < -89.0 { OFF_DB } else { round_to(db.min(10.0), 1) }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SqValue {
    Mute(String, bool),
    Level(String, f64),
    /// `in<n>`, mix, on, dB.
    Send(String, u32, Option<bool>, Option<f64>),
}

pub struct Sq {
    pub model: &'static Model,
    pub ch: u8,
    back: HashMap<(u8, u8), (bool, String)>,
    sends: HashMap<(u8, u8), (bool, u32, u32)>,
    order: Vec<(u8, u8)>,
    send_order: Vec<(u8, u8)>,
}

impl Sq {
    pub fn new(model: &'static Model, base: i64) -> Self {
        let mut sq = Self { model, ch: (base - 1).clamp(0, 15) as u8, back: HashMap::new(), sends: HashMap::new(), order: Vec::new(), send_order: Vec::new() };
        for kind in crate::models::KINDS {
            for n in 1..=model.count(kind) {
                sq.remember(param(sq_mute_base(kind), n - 1), (true, format!("{kind}{n}")));
                sq.remember(param(sq_level_base(kind), n - 1), (false, format!("{kind}{n}")));
            }
        }
        for i in 1..=model.count("in") {
            for m in 1..=model.count("mix") {
                let off = (i - 1) * SQ_MIXES + m - 1;
                for (base, is_level) in [(SQ_SEND_LEVEL, true), (SQ_SEND_ASSIGN, false)] {
                    let p = param(base, off);
                    if sq.sends.insert(p, (is_level, i, m)).is_none() {
                        sq.send_order.push(p);
                    }
                }
            }
        }
        sq
    }

    fn remember(&mut self, p: (u8, u8), v: (bool, String)) {
        if self.back.insert(p, v).is_none() {
            self.order.push(p);
        }
    }

    fn nrpn(&self, p: (u8, u8), vc: u8, vf: u8) -> Vec<u8> {
        let b = 0xB0 | self.ch;
        vec![b, 0x63, p.0, b, 0x62, p.1, b, 0x06, vc, b, 0x26, vf]
    }

    fn get(&self, p: (u8, u8)) -> Vec<u8> {
        let b = 0xB0 | self.ch;
        vec![b, 0x63, p.0, b, 0x62, p.1, b, 0x60, 0x7F]
    }

    pub fn mute(&self, kind: &str, n: u32, on: bool) -> Vec<u8> {
        self.nrpn(param(sq_mute_base(kind), n - 1), 0, u8::from(on))
    }

    pub fn fader(&self, kind: &str, n: u32, db: f64) -> Vec<u8> {
        let (vc, vf) = sq_level(db);
        self.nrpn(param(sq_level_base(kind), n - 1), vc, vf)
    }

    pub fn send(&self, inp: u32, mix: u32, db: Option<f64>) -> Vec<u8> {
        let off = (inp - 1) * SQ_MIXES + mix - 1;
        let mut out = self.nrpn(param(SQ_SEND_ASSIGN, off), 0, u8::from(db.is_some()));
        if let Some(d) = db {
            let (vc, vf) = sq_level(d);
            out.extend(self.nrpn(param(SQ_SEND_LEVEL, off), vc, vf));
        }
        out
    }

    pub fn scene(&self, number: i64) -> Vec<u8> {
        let s = number - 1;
        vec![0xB0 | self.ch, 0x00, ((s >> 7) & 0x0F) as u8, 0xC0 | self.ch, (s & 0x7F) as u8]
    }

    /// Get requests for every mute and level, and each input's sends: the SQ answers each with its value.
    pub fn ask_all(&self) -> Vec<u8> {
        self.order.iter().chain(&self.send_order).flat_map(|p| self.get(*p)).collect()
    }

    /// One NRPN the desk sent, as what it says.
    pub fn value(&self, msb: u8, lsb: u8, vc: u8, vf: u8) -> Option<SqValue> {
        if let Some((is_mute, key)) = self.back.get(&(msb, lsb)) {
            return Some(if *is_mute { SqValue::Mute(key.clone(), vf & 1 != 0) } else { SqValue::Level(key.clone(), sq_db(vc, vf)) });
        }
        let (is_level, i, m) = *self.sends.get(&(msb, lsb))?;
        let key = format!("in{i}");
        Some(if is_level { SqValue::Send(key, m, None, Some(sq_db(vc, vf))) } else { SqValue::Send(key, m, Some(vf & 1 != 0), None) })
    }
}

/// Collects one NRPN at a time per MIDI channel from CC 63 / 62 / 06 / 26.
#[derive(Default)]
pub struct NrpnState {
    msb: HashMap<u8, u8>,
    lsb: HashMap<u8, u8>,
    vc: HashMap<u8, u8>,
}

impl NrpnState {
    pub fn new() -> Self {
        Self::default()
    }

    /// `(msb, lsb, vc, vf)` when a value is complete. `fine`: the value ends with CC 26 (SQ); else CC 06 ends it.
    pub fn cc(&mut self, ch: u8, ctl: u8, val: u8, fine: bool) -> Option<(u8, u8, u8, u8)> {
        match ctl {
            0x63 => {
                self.msb.insert(ch, val);
            }
            0x62 => {
                self.lsb.insert(ch, val);
            }
            0x06 => {
                self.vc.insert(ch, val);
                if !fine {
                    return Some((*self.msb.get(&ch)?, *self.lsb.get(&ch)?, val, 0));
                }
            }
            0x26 if fine => return Some((*self.msb.get(&ch)?, *self.lsb.get(&ch)?, *self.vc.get(&ch)?, val)),
            _ => {}
        }
        None
    }
}

// -- AH-Net (Avantis only, optional) ----------------------------------------------------------------------------------------------
pub const AHNET_PORT: u16 = 51321;
/// The console closes a quiet session after about 30 s.
pub const AHNET_RENEW_S: f64 = 24.0;
const FADER_HANDLE: u32 = 0x2000;
const SCENE_DIR: u32 = 0x000A;

/// Open the control session and identify as a surface, as Allen & Heath's Director does.
pub fn ahnet_hello() -> Vec<u8> {
    let mut out = vec![0xE0, 0x00, 0x04, 0x01, 0x03, 0x52, 0x4C, 0xE7];
    out.extend_from_slice(&[0xf0, 0x00, 0x01, 0x00, 0x00, 0x00, 0x08, 0x00, 0x04, 0x00, 0x17, 0x53, 0x75, 0x72, 0x66, 0x61, 0x63, 0x65, 0x20, 0x49, 0x64, 0x65, 0x6e, 0x74, 0x69, 0x66, 0x69, 0x63, 0x61, 0x74, 0x69, 0x6f, 0x6e, 0x00, 0xf7]);
    out
}

pub fn ahnet_hello_ok(frame: &[u8]) -> bool {
    frame.len() == 8 && frame[..5] == [0xE0, 0x00, 0x04, 0x02, 0x03] && frame[7] == 0xE7
}

pub fn ahnet_fader_subscribe(inp: u32) -> Vec<u8> {
    let h = FADER_HANDLE + inp - 1;
    vec![0xF0, 0x00, 0x01, 0x00, 0x28, 0x00, 0x03, 0x00, 0x06, 0x00, 0x0A, 0x00, 0x00, ((h >> 8) & 0xFF) as u8, (h & 0xFF) as u8, 0x10, 0x00, 0x2B, (inp - 1) as u8, 0x00, 0xFF, 0xF7]
}

/// `(input number, dB)` for a subscribed input fader's value.
pub fn ahnet_fader(frame: &[u8]) -> Option<(u32, f64)> {
    if frame.len() != 14 || frame[0] != 0xF0 || frame[1] != 0x00 || !(1..=5).contains(&frame[2]) || frame[5..11] != [0x00, 0x28, 0x10, 0x00, 0x00, 0x02] || frame[13] != 0xF7 {
        return None;
    }
    let inp = ((u32::from(frame[3]) << 8) | u32::from(frame[4])).checked_sub(FADER_HANDLE)? + 1;
    if !(1..=128).contains(&inp) {
        return None;
    }
    let db = ((i64::from(frame[11]) << 8 | i64::from(frame[12])) - 0x8000) as f64 / 256.0;
    Some((inp, if db <= OFF_DB { OFF_DB } else { round_to(db, 2) }))
}

pub fn ahnet_scene_ask(index: u32) -> Vec<u8> {
    vec![0xF0, 0x00, 0x01, 0x00, 0x0C, ((SCENE_DIR >> 8) & 0xFF) as u8, (SCENE_DIR & 0xFF) as u8, 0x01, 0x04, 0x00, 0x02, ((index >> 8) & 0xFF) as u8, (index & 0xFF) as u8, 0xF7]
}

pub fn ahnet_scene_name(frame: &[u8]) -> Option<String> {
    if frame.len() < 13 || frame[0] != 0xF0 || frame[1] != 0x00 || !(1..=5).contains(&frame[2]) || frame[3..11] != [0x00, 0x0a, 0x00, 0x0c, 0x00, 0x02, 0x01, 0x48] || frame[frame.len() - 1] != 0xF7 {
        return None;
    }
    let mut end = 11;
    while end < frame.len() - 1 && frame[end] != 0x00 && frame[end] != 0xFF {
        end += 1;
    }
    Some(String::from_utf8_lossy(&frame[11..end]).trim().to_owned())
}

/// The next session (0xE0, 8 bytes) or object (0xF0 ... 0xF7) frame out of the AH-Net stream, taken off `buf`; `None` when more bytes are needed.
pub fn ahnet_next(buf: &mut Vec<u8>) -> Option<Vec<u8>> {
    let starts: Vec<usize> = [0xE0u8, 0xF0].iter().filter_map(|m| buf.iter().position(|b| b == m)).collect();
    let Some(first) = starts.into_iter().min() else {
        buf.clear();
        return None;
    };
    buf.drain(..first);
    if buf[0] == 0xE0 {
        if buf.len() < 8 {
            return None;
        }
        return Some(buf.drain(..8).collect());
    }
    let Some(end) = buf[1..].iter().position(|b| *b == 0xF7).map(|p| p + 1) else {
        if buf.len() > 4096 {
            buf.clear();
        }
        return None;
    };
    Some(buf.drain(..=end).collect())
}

pub fn ahnet_frames(buf: &mut Vec<u8>) -> Vec<Vec<u8>> {
    std::iter::from_fn(|| ahnet_next(buf)).collect()
}

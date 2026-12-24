//! Level meters of a Behringer WING. The desk has none over OSC: they are asked for on its native protocol (TCP 2222) and come back over UDP.
//!
//! The request and the packet are ported from libwing (<https://github.com/dannyfiresnake/libwing>, `src/console.rs`, commit 36d713e; see
//! `THIRD-PARTY-NOTICES.md`), without its sockets. The word order, the five-second lifetime and the escaping of `0xDF` in data, which libwing leaves
//! out, were checked against the Companion module for WING (MIT) and its emulator.
//!
//! Everything asked here goes on the native protocol's meter channel. `D3 <port>` names the UDP port to send to, `D4 <id>` a report, which it also
//! keeps alive, and `DC (<type> <index>)* DE` what the report carries. A report is sent about twenty times a second and stops five seconds after it
//! was last named. Its packet is the id, then eight 16-bit words for each strip asked for, in 1/256 dB: input left and right, output left and right,
//! gate key and gain, dynamics key and gain.

use crate::models::{strip_key, Model};

/// The native protocol's port on the desk.
pub const PORT: u16 = 2222;

/// What Relay calls its report; a packet with another id is not for it.
const REPORT: [u8; 4] = *b"RLAY";
const ESCAPE: u8 = 0xDF;
/// After [`ESCAPE`], an [`ESCAPE`] that is data.
const ESCAPED: u8 = 0xDE;
const METER_CHANNEL: [u8; 2] = [ESCAPE, 0xD3];
/// Where the connection is left between messages, as libwing leaves it.
const ENGINE_CHANNEL: [u8; 2] = [ESCAPE, 0xD1];
/// Eight words of two bytes.
const STRIP_BYTES: usize = 16;

/// `(kind, the desk's type for it, where in its words the shown level starts)`. An input shows what comes in, so it moves with its fader down; a bus
/// shows what goes out.
const SHOWN: [(&str, u8, usize); 2] = [("in", 0xA0, 0), ("mix", 0xA2, 4)];

fn message(data: &[u8]) -> Vec<u8> {
    let mut out = METER_CHANNEL.to_vec();
    for b in data {
        out.push(*b);
        if *b == ESCAPE {
            out.push(ESCAPED);
        }
    }
    out.extend(ENGINE_CHANNEL);
    out
}

/// Keeps the report coming; the desk ends it five seconds after the last of these.
pub fn renew() -> Vec<u8> {
    message(&[&[0xD4], REPORT.as_slice()].concat())
}

/// The strips Relay meters, in the order they are asked for and answered.
pub struct Meters {
    /// Each strip's key, and where its shown level starts in a packet.
    strips: Vec<(String, usize)>,
    wanted: Vec<u8>,
}

impl Meters {
    pub fn new(model: &Model) -> Self {
        let (mut strips, mut wanted) = (Vec::new(), Vec::new());
        for (kind, token, level) in SHOWN {
            for (n, index) in (1..=model.count(kind)).zip(0u8..=0x7F) {
                strips.push((strip_key(kind, n), REPORT.len() + strips.len() * STRIP_BYTES + level));
                wanted.extend([token, index]);
            }
        }
        Self { strips, wanted }
    }

    /// Asks for every strip's meters, sent to UDP `port` of whoever is connected.
    pub fn subscribe(&self, port: u16) -> Vec<u8> {
        message(&[&[0xD3], port.to_be_bytes().as_slice(), &[0xD4], &REPORT, &[0xDC], &self.wanted, &[0xDE]].concat())
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.strips.iter().map(|(key, _)| key.as_str())
    }

    /// Each strip's level in dBFS, the louder of its two sides. `None` for a packet that is not Relay's report or is too short to hold every strip.
    pub fn read<'a>(&'a self, packet: &'a [u8]) -> Option<impl Iterator<Item = (&'a str, f64)>> {
        if !packet.starts_with(&REPORT) || packet.len() < REPORT.len() + self.strips.len() * STRIP_BYTES {
            return None;
        }
        Some(self.strips.iter().filter_map(|(key, at)| {
            let [a, b, c, d] = *packet.get(*at..)?.first_chunk::<4>()?;
            Some((key.as_str(), f64::from(i16::from_be_bytes([a, b]).max(i16::from_be_bytes([c, d]))) / 256.0))
        }))
    }
}

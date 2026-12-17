//! The two wire formats: Art-Net 4 `ArtDmx` and sACN (ANSI E1.31) data packets. Every byte comes from the network, so nothing is indexed unchecked.

use std::net::Ipv4Addr;

pub const SLOTS: usize = 512;
pub const ARTNET_PORT: u16 = 6454;
pub const SACN_PORT: u16 = 5568;
/// The largest packet either protocol sends (an sACN data packet with 512 slots).
pub const MAX_PACKET: usize = 638;
pub const ARTNET_MAX: u16 = 32767;
pub const SACN_MAX: u16 = 63999;

const ARTNET_ID: &[u8] = b"Art-Net\0";
const ACN_ID: &[u8] = b"ASC-E1.17\0\0\0";
const PREVIEW: u8 = 0x80;
const TERMINATED: u8 = 0x40;

/// One universe's levels from one source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub universe: u16,
    pub levels: Box<[u8; SLOTS]>,
    /// sACN's priority; Art-Net has none, so 100 (sACN's default).
    pub priority: u8,
    /// The sACN source name; empty for Art-Net.
    pub name: String,
    /// The sACN component id; zeros for Art-Net.
    pub cid: [u8; 16],
    /// sACN says this source has stopped sending the universe.
    pub terminated: bool,
}

fn be16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn levels(slots: &[u8]) -> Box<[u8; SLOTS]> {
    let mut out = Box::new([0u8; SLOTS]);
    for (to, from) in out.iter_mut().zip(slots) {
        *to = *from;
    }
    out
}

/// An `ArtDmx` packet; anything else (a poll, a reply, junk) is `None`.
pub fn parse_artnet(data: &[u8]) -> Option<Frame> {
    if data.get(..8)? != ARTNET_ID || data.get(8..10)? != [0x00, 0x50] {
        return None;
    }
    let universe = u16::from_le_bytes(data.get(14..16)?.try_into().ok()?);
    let length = usize::from(be16(data, 16)?);
    if universe > ARTNET_MAX || length == 0 || length > SLOTS {
        return None;
    }
    let slots = data.get(18..18 + length)?;
    Some(Frame { universe, levels: levels(slots), priority: 100, name: String::new(), cid: [0; 16], terminated: false })
}

/// An E1.31 data packet of dimmer levels (start code 0). Preview data, sync and discovery packets are `None`.
pub fn parse_sacn(data: &[u8]) -> Option<Frame> {
    if be16(data, 0)? != 0x0010 || data.get(4..16)? != ACN_ID {
        return None;
    }
    // Root vector 4 (data), framing vector 2 (DMP), DMP vector 2 (set property).
    if data.get(18..22)? != [0, 0, 0, 4] || data.get(40..44)? != [0, 0, 0, 2] || *data.get(117)? != 0x02 {
        return None;
    }
    let options = *data.get(112)?;
    let universe = be16(data, 113)?;
    let count = usize::from(be16(data, 123)?);
    if options & PREVIEW != 0 || !(1..=SACN_MAX).contains(&universe) || count == 0 || count > SLOTS + 1 || *data.get(125)? != 0 {
        return None;
    }
    let slots = data.get(126..125 + count)?;
    let name = data.get(44..108)?.split(|b| *b == 0).next().unwrap_or_default();
    Some(Frame {
        universe,
        levels: levels(slots),
        priority: (*data.get(108)?).min(200),
        name: String::from_utf8_lossy(name).chars().filter(|c| !c.is_control()).collect(),
        cid: data.get(22..38)?.try_into().ok()?,
        terminated: options & TERMINATED != 0,
    })
}

pub fn artnet(universe: u16, sequence: u8, levels: &[u8; SLOTS]) -> Vec<u8> {
    let mut out = Vec::with_capacity(18 + SLOTS);
    out.extend_from_slice(ARTNET_ID);
    out.extend_from_slice(&[0x00, 0x50, 0, 14, sequence, 0]);
    out.extend_from_slice(&universe.to_le_bytes());
    out.extend_from_slice(&[0x02, 0x00]);
    out.extend_from_slice(levels);
    out
}

/// A layer's flags and length: 0x7 in the top nibble, then the length from `from` to the end of the packet.
fn flags(from: usize) -> [u8; 2] {
    let length = u16::try_from(MAX_PACKET.saturating_sub(from)).unwrap_or(0) & 0x0fff;
    (0x7000 | length).to_be_bytes()
}

/// Who an sACN packet says it is from.
pub struct Sender<'a> {
    pub cid: &'a [u8; 16],
    pub name: &'a str,
    pub priority: u8,
}

pub fn sacn(from: &Sender<'_>, universe: u16, sequence: u8, levels: &[u8; SLOTS], terminated: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(MAX_PACKET);
    out.extend_from_slice(&[0x00, 0x10, 0x00, 0x00]);
    out.extend_from_slice(ACN_ID);
    out.extend_from_slice(&flags(16));
    out.extend_from_slice(&[0, 0, 0, 4]);
    out.extend_from_slice(from.cid);
    out.extend_from_slice(&flags(38));
    out.extend_from_slice(&[0, 0, 0, 2]);
    let mut name = [0u8; 64];
    for (to, b) in name.iter_mut().take(63).zip(from.name.bytes()) {
        *to = b;
    }
    out.extend_from_slice(&name);
    out.extend_from_slice(&[from.priority.min(200), 0, 0, sequence, if terminated { TERMINATED } else { 0 }]);
    out.extend_from_slice(&universe.to_be_bytes());
    out.extend_from_slice(&flags(115));
    out.extend_from_slice(&[0x02, 0xa1, 0x00, 0x00, 0x00, 0x01, 0x02, 0x01, 0x00]);
    out.extend_from_slice(levels);
    out
}

/// An `ArtPoll`: asks every Art-Net node that hears it to describe itself with an `ArtPollReply`.
pub fn art_poll() -> Vec<u8> {
    let mut out = ARTNET_ID.to_vec();
    out.extend_from_slice(&[0x00, 0x20, 0, 14, 0, 0]);
    out
}

/// What an Art-Net node says about itself in an `ArtPollReply`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub ip: Ipv4Addr,
    pub name: String,
    pub long_name: String,
    pub mac: [u8; 6],
    /// The firmware version, high byte then low byte.
    pub firmware: u16,
    /// The Art-Net universes its ports send out as DMX.
    pub outputs: Vec<u16>,
    /// The Art-Net universes its ports take in from DMX.
    pub inputs: Vec<u16>,
}

/// A name a node sent: up to the first zero byte, no control characters, at most 64 characters.
fn node_text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    let text: String = String::from_utf8_lossy(bytes.get(..end).unwrap_or_default()).chars().filter(|c| !c.is_control()).take(64).collect();
    text.trim().to_owned()
}

/// An `ArtPollReply`; anything else (`ArtDmx`, a poll, junk) is `None`. A node has up to four ports, and a port's universe is its 15-bit address.
pub fn parse_poll_reply(data: &[u8]) -> Option<Node> {
    if data.get(..8)? != ARTNET_ID || data.get(8..10)? != [0x00, 0x21] {
        return None;
    }
    let ip = Ipv4Addr::from(<[u8; 4]>::try_from(data.get(10..14)?).ok()?);
    let (net, sub) = (*data.get(18)?, *data.get(19)?);
    let universe = |switch: u8| (u16::from(net & 0x7f) << 8) | (u16::from(sub & 0x0f) << 4) | u16::from(switch & 0x0f);
    let mut node = Node {
        ip,
        name: node_text(data.get(26..44)?),
        long_name: node_text(data.get(44..108)?),
        mac: <[u8; 6]>::try_from(data.get(201..207)?).ok()?,
        firmware: be16(data, 16)?,
        outputs: Vec::new(),
        inputs: Vec::new(),
    };
    for port in 0..usize::from(be16(data, 172)?).min(4) {
        let kind = *data.get(174 + port)?;
        if kind & 0x80 != 0 {
            node.outputs.push(universe(*data.get(190 + port)?));
        }
        if kind & 0x40 != 0 {
            node.inputs.push(universe(*data.get(186 + port)?));
        }
    }
    Some(node)
}

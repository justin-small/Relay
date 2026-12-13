//! The bytes: OSC 1.0 messages, MIDI channel messages, and the `AppleMIDI` (rtpMIDI) session and data packets. Pure, so tests read them.

use crate::key::Key;

fn osc_string(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(s);
    out.resize(out.len() + 4 - s.len() % 4, 0);
}

/// `/key <name> <pc>`.
pub fn osc_key(key: &Key) -> Vec<u8> {
    let mut out = Vec::new();
    osc_string(&mut out, b"/key");
    osc_string(&mut out, b",si");
    osc_string(&mut out, key.name.as_bytes());
    out.extend_from_slice(&i32::from(key.pc).to_be_bytes());
    out
}

/// `/key/pc <pc>`.
pub fn osc_pc(key: &Key) -> Vec<u8> {
    let mut out = Vec::new();
    osc_string(&mut out, b"/key/pc");
    osc_string(&mut out, b",i");
    out.extend_from_slice(&i32::from(key.pc).to_be_bytes());
    out
}

/// The MIDI messages for a key: Program Change `pc` and, when a controller is set, that Control Change with value `pc`.
/// `channel` is 1 to 16.
pub fn midi(channel: u8, cc: Option<u8>, pc: u8) -> Vec<Vec<u8>> {
    let ch = channel.clamp(1, 16) - 1;
    let mut out = vec![vec![0xC0 | ch, pc & 0x7f]];
    if let Some(cc) = cc {
        out.push(vec![0xB0 | ch, cc & 0x7f, pc & 0x7f]);
    }
    out
}

// ------------------------------------------------------------------ AppleMIDI

/// What an `AppleMIDI` session packet says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    Accepted { token: u32 },
    Refused { token: u32 },
    Bye,
    /// Clock sync: which step, and the three timestamps (100 µs units).
    Clock { count: u8, times: [u64; 3] },
}

fn be32(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at.checked_add(4)?)?.try_into().ok().map(u32::from_be_bytes)
}

fn be64(data: &[u8], at: usize) -> Option<u64> {
    data.get(at..at.checked_add(8)?)?.try_into().ok().map(u64::from_be_bytes)
}

/// Read a session packet; anything else (receiver feedback, MIDI from the peer, junk) is `None`.
pub fn session(data: &[u8]) -> Option<Session> {
    let rest = data.strip_prefix(&[0xff, 0xff])?;
    match rest.get(..2)? {
        b"OK" => Some(Session::Accepted { token: be32(data, 8)? }),
        b"NO" => Some(Session::Refused { token: be32(data, 8)? }),
        b"BY" => Some(Session::Bye),
        b"CK" => Some(Session::Clock { count: *data.get(8)?, times: [be64(data, 12)?, be64(data, 20)?, be64(data, 28)?] }),
        _ => None,
    }
}

fn command(name: [u8; 2]) -> Vec<u8> {
    vec![0xff, 0xff, name[0], name[1]]
}

/// An invitation (`IN`), acceptance (`OK`) or goodbye (`BY`), protocol version 2.
pub fn invite(name: [u8; 2], token: u32, ssrc: u32, label: &str) -> Vec<u8> {
    let mut out = command(name);
    for n in [2, token, ssrc] {
        out.extend_from_slice(&n.to_be_bytes());
    }
    out.extend_from_slice(label.as_bytes());
    out.push(0);
    out
}

pub fn clock(ssrc: u32, count: u8, times: [u64; 3]) -> Vec<u8> {
    let mut out = command(*b"CK");
    out.extend_from_slice(&ssrc.to_be_bytes());
    out.extend_from_slice(&[count, 0, 0, 0]);
    for t in times {
        out.extend_from_slice(&t.to_be_bytes());
    }
    out
}

/// One RTP-MIDI packet with the messages in one command list (no journal). Past 15 bytes of commands, the later ones are left out.
pub fn rtp(seq: u16, time: u32, ssrc: u32, messages: &[Vec<u8>]) -> Vec<u8> {
    let mut list = Vec::new();
    for m in messages {
        let delta = usize::from(!list.is_empty());
        if list.len() + delta + m.len() > 15 {
            break;
        }
        if delta == 1 {
            list.push(0);
        }
        list.extend_from_slice(m);
    }
    let mut out = vec![0x80, 0x61];
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(&time.to_be_bytes());
    out.extend_from_slice(&ssrc.to_be_bytes());
    out.push(u8::try_from(list.len()).unwrap_or(0));
    out.extend_from_slice(&list);
    out
}

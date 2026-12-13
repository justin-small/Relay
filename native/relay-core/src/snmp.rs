//! The little of SNMP v2c Relay speaks (#709, #710): read-only `get` and `getnext` over a routed UDP socket. A module
//! asks `Host::net()` for the socket and hands it here; nothing in Relay writes to a device.
//!
//! Every byte that arrives is untrusted: lengths are checked, values and lists are capped, and anything unexpected is
//! simply not an answer.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use tokio::net::UdpSocket;

/// The largest datagram read.
pub const DATAGRAM_MAX: usize = 8192;
/// The most variables taken from one answer.
pub const BINDS_MAX: usize = 64;
/// The longest object identifier taken, in arcs.
pub const ARCS_MAX: usize = 32;
/// The longest text value kept, in bytes.
pub const TEXT_MAX: usize = 512;

const INTEGER: u8 = 0x02;
const OCTETS: u8 = 0x04;
const NULL: u8 = 0x05;
const OID: u8 = 0x06;
const SEQUENCE: u8 = 0x30;
const COUNTER32: u8 = 0x41;
const GAUGE32: u8 = 0x42;
const TIMETICKS: u8 = 0x43;
const COUNTER64: u8 = 0x46;
const GET: u8 = 0xA0;
const GETNEXT: u8 = 0xA1;
const RESPONSE: u8 = 0xA2;
const V2C: i64 = 1;

pub type Oid = Vec<u32>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Int(i64),
    /// Counters, gauges and time ticks (hundredths of a second).
    Count(u64),
    Bytes(Vec<u8>),
    Id(Oid),
    /// Null, or the device has no such variable.
    Missing,
}

impl Value {
    pub fn number(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            Self::Count(n) => i64::try_from(*n).ok(),
            _ => None,
        }
    }

    /// The value as one line of printable text.
    pub fn text(&self) -> String {
        match self {
            Self::Bytes(b) => String::from_utf8_lossy(b).chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_owned(),
            _ => String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub id: i64,
    /// The protocol's error status; 0 is success.
    pub error: i64,
    pub binds: Vec<(Oid, Value)>,
}

fn put(out: &mut Vec<u8>, tag: u8, body: &[u8]) {
    out.push(tag);
    let len = body.len();
    if len < 128 {
        out.push(u8::try_from(len).unwrap_or(0));
    } else {
        let bytes: Vec<u8> = len.to_be_bytes().into_iter().skip_while(|b| *b == 0).collect();
        out.push(0x80 | u8::try_from(bytes.len()).unwrap_or(0));
        out.extend(bytes);
    }
    out.extend_from_slice(body);
}

fn int_body(n: i64) -> Vec<u8> {
    let all = n.to_be_bytes();
    let mut skip = 0;
    for pair in all.windows(2) {
        let [a, b] = pair else { break };
        if (*a == 0 && b & 0x80 == 0) || (*a == 0xFF && b & 0x80 != 0) {
            skip += 1;
        } else {
            break;
        }
    }
    all.into_iter().skip(skip).collect()
}

fn oid_body(oid: &[u32]) -> Vec<u8> {
    let mut arcs = oid.iter();
    let first = arcs.next().copied().unwrap_or(0).min(2);
    let second = arcs.next().copied().unwrap_or(0);
    let mut out = Vec::new();
    for arc in std::iter::once(first.saturating_mul(40).saturating_add(second)).chain(arcs.copied()) {
        let mut groups = vec![u8::try_from(arc & 0x7F).unwrap_or(0)];
        let mut rest = arc >> 7;
        while rest > 0 {
            groups.push(0x80 | u8::try_from(rest & 0x7F).unwrap_or(0));
            rest >>= 7;
        }
        out.extend(groups.into_iter().rev());
    }
    out
}

/// One tag-length-value from the front of `data`, and what follows it.
fn take(data: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = data.split_first()?;
    let (&first, mut rest) = rest.split_first()?;
    let len = if first & 0x80 == 0 {
        usize::from(first)
    } else {
        let count = usize::from(first & 0x7F);
        if count == 0 || count > 3 {
            return None;
        }
        let mut len = 0usize;
        for _ in 0..count {
            let (&b, more) = rest.split_first()?;
            len = len << 8 | usize::from(b);
            rest = more;
        }
        len
    };
    let (body, after) = rest.split_at_checked(len)?;
    Some((tag, body, after))
}

fn expect(data: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (found, body, after) = take(data)?;
    (found == tag).then_some((body, after))
}

fn int(body: &[u8]) -> Option<i64> {
    if body.is_empty() || body.len() > 8 {
        return None;
    }
    let start = if body.first().is_some_and(|b| b & 0x80 != 0) { -1 } else { 0 };
    Some(body.iter().fold(start, |n, b| n << 8 | i64::from(*b)))
}

fn unsigned(body: &[u8]) -> Option<u64> {
    // A leading zero keeps a large counter positive.
    let body = match body.split_first() {
        Some((0, rest)) => rest,
        _ => body,
    };
    (body.len() <= 8).then(|| body.iter().fold(0, |n, b| n << 8 | u64::from(*b)))
}

fn oid(body: &[u8]) -> Option<Oid> {
    let mut out: Oid = Vec::new();
    let mut arc = 0u32;
    let mut open = false;
    for &b in body {
        arc = arc.checked_mul(128)?.checked_add(u32::from(b & 0x7F))?;
        open = b & 0x80 != 0;
        if !open {
            if out.is_empty() {
                let first = (arc / 40).min(2);
                out.push(first);
                out.push(arc - first * 40);
            } else {
                out.push(arc);
            }
            if out.len() > ARCS_MAX {
                return None;
            }
            arc = 0;
        }
    }
    (!open && !out.is_empty()).then_some(out)
}

fn message(pdu: u8, community: &[u8], id: i64, error: i64, binds: &[(&[u32], &Value)]) -> Vec<u8> {
    let mut list = Vec::new();
    for (name, value) in binds {
        let mut one = Vec::new();
        put(&mut one, OID, &oid_body(name));
        match value {
            Value::Int(n) => put(&mut one, INTEGER, &int_body(*n)),
            Value::Count(n) => {
                let mut body = vec![0];
                body.extend(n.to_be_bytes().into_iter().skip_while(|b| *b == 0));
                put(&mut one, GAUGE32, &body);
            }
            Value::Bytes(b) => put(&mut one, OCTETS, b),
            Value::Id(o) => put(&mut one, OID, &oid_body(o)),
            Value::Missing => put(&mut one, NULL, &[]),
        }
        put(&mut list, SEQUENCE, &one);
    }
    let mut body = Vec::new();
    put(&mut body, INTEGER, &int_body(id));
    put(&mut body, INTEGER, &int_body(error));
    put(&mut body, INTEGER, &int_body(0));
    put(&mut body, SEQUENCE, &list);
    let mut whole = Vec::new();
    put(&mut whole, INTEGER, &int_body(V2C));
    put(&mut whole, OCTETS, community);
    put(&mut whole, pdu, &body);
    let mut out = Vec::new();
    put(&mut out, SEQUENCE, &whole);
    out
}

/// A request for `oids`; `next` asks for whatever follows each instead.
pub fn request(next: bool, community: &str, id: i64, oids: &[&[u32]]) -> Vec<u8> {
    let binds: Vec<(&[u32], &Value)> = oids.iter().map(|o| (*o, &Value::Missing)).collect();
    message(if next { GETNEXT } else { GET }, community.as_bytes(), id, 0, &binds)
}

/// An answer, as a device would send it (the tests' fake devices use this).
pub fn response(community: &str, id: i64, binds: &[(&[u32], &Value)]) -> Vec<u8> {
    message(RESPONSE, community.as_bytes(), id, 0, binds)
}

/// What a request asks, for a fake device: `(next, community, id, oids)`.
pub fn read_request(data: &[u8]) -> Option<(bool, String, i64, Vec<Oid>)> {
    let (pdu, community, reply) = open(data)?;
    matches!(pdu, GET | GETNEXT).then(|| (pdu == GETNEXT, String::from_utf8_lossy(community).into_owned(), reply.id, reply.binds.into_iter().map(|(o, _)| o).collect()))
}

/// A device's answer; `None` for anything that is not a well-formed v2c response.
pub fn parse(data: &[u8]) -> Option<Reply> {
    let (pdu, _, reply) = open(data)?;
    (pdu == RESPONSE).then_some(reply)
}

fn open(data: &[u8]) -> Option<(u8, &[u8], Reply)> {
    let (whole, _) = expect(data, SEQUENCE)?;
    let (version, rest) = expect(whole, INTEGER)?;
    if int(version)? != V2C {
        return None;
    }
    let (community, rest) = expect(rest, OCTETS)?;
    let (pdu, body, _) = take(rest)?;
    let (id, rest) = expect(body, INTEGER)?;
    let (error, rest) = expect(rest, INTEGER)?;
    let (_, rest) = expect(rest, INTEGER)?;
    let (mut list, _) = expect(rest, SEQUENCE)?;
    let mut binds = Vec::new();
    while !list.is_empty() && binds.len() < BINDS_MAX {
        let (one, after) = expect(list, SEQUENCE)?;
        list = after;
        let (name, value) = expect(one, OID)?;
        let (tag, body, _) = take(value)?;
        let value = match tag {
            INTEGER => Value::Int(int(body)?),
            COUNTER32 | GAUGE32 | TIMETICKS | COUNTER64 => Value::Count(unsigned(body)?),
            OCTETS => Value::Bytes(body.iter().take(TEXT_MAX).copied().collect()),
            OID => Value::Id(oid(body)?),
            _ => Value::Missing,
        };
        binds.push((oid(name)?, value));
    }
    Some((pdu, community, Reply { id: int(id)?, error: int(error)?, binds }))
}

/// A request number no other request from this process has.
pub fn next_id() -> i64 {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    i64::from(NEXT.fetch_add(1, Ordering::Relaxed) & 0x7FFF_FFFF)
}

/// Ask one device, waiting `wait` for each of two tries. `None` when it does not answer.
pub async fn ask(socket: &UdpSocket, device: SocketAddr, community: &str, next: bool, oids: &[&[u32]], wait: Duration) -> Option<Reply> {
    let id = next_id();
    let packet = request(next, community, id, oids);
    let mut buffer = vec![0; DATAGRAM_MAX];
    for _ in 0..2 {
        socket.send_to(&packet, device).await.ok()?;
        let answer = tokio::time::timeout(wait, async {
            loop {
                // An error here is usually an ICMP refusal for an earlier send; it is not this device's answer.
                let Ok((len, from)) = socket.recv_from(&mut buffer).await else { return None };
                if from.ip() != device.ip() {
                    continue;
                }
                if let Some(reply) = buffer.get(..len).and_then(parse).filter(|r| r.id == id) {
                    return Some(reply);
                }
            }
        })
        .await;
        if let Ok(Some(reply)) = answer {
            return (reply.error == 0).then_some(reply);
        }
    }
    None
}

/// Every variable under `base`, at most `most` of them.
pub async fn walk(socket: &UdpSocket, device: SocketAddr, community: &str, base: &[u32], most: usize, wait: Duration) -> Vec<(Oid, Value)> {
    let mut out: Vec<(Oid, Value)> = Vec::new();
    let mut at = base.to_vec();
    while out.len() < most {
        let Some(reply) = ask(socket, device, community, true, &[&at], wait).await else { break };
        let Some((name, value)) = reply.binds.into_iter().next() else { break };
        // A device that does not move forward would walk for ever.
        if !name.starts_with(base) || name <= at || value == Value::Missing {
            break;
        }
        at.clone_from(&name);
        out.push((name, value));
    }
    out
}

//! A small mDNS listener for the network map (`app/mdns.py`, #437): which devices on Relay's networks announce NDI or Dante. It
//! only asks "who offers this service?" and reads the answers. Queries leave from an ordinary port, so devices answer straight
//! back and nothing joins the multicast group. The reply's source address is never taken as the device's: behind an mDNS proxy
//! it is the gateway's. `parse` and `build_query` are plain functions over bytes.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::sync::mpsc;

const GROUP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(224, 0, 0, 251), 5353);
pub const TYPE_A: u16 = 1;
pub const TYPE_PTR: u16 = 12;
pub const TYPE_TXT: u16 = 16;
pub const TYPE_AAAA: u16 = 28;
pub const TYPE_SRV: u16 = 33;
/// What the map looks for: NDI sources and the four Dante announcements.
pub const SERVICES: [&str; 5] = ["_ndi._tcp.local", "_netaudio-arc._udp.local", "_netaudio-cmc._udp.local", "_netaudio-dbc._udp.local", "_netaudio-chan._udp.local"];
const MAX_NAME: usize = 253;
const MAX_PACKETS: usize = 2000;

#[derive(Debug, PartialEq, Eq)]
pub enum Value {
    Ptr(String),
    Srv(u16, String),
    Address(String),
    Txt(BTreeMap<String, String>),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub value: Value,
}

/// One announced service instance, with whatever the replies told about its host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub service: String,
    pub instance: String,
    pub host: String,
    pub port: Option<u16>,
    pub ips: Vec<String>,
}

impl Found {
    /// The instance's own name without the service on the end.
    pub fn label(&self) -> &str {
        self.instance.strip_suffix(&format!(".{}", self.service)).unwrap_or(&self.instance)
    }
}

/// A DNS name at `pos` (labels, or a compression pointer). Returns it and the position after it; `None` for anything malformed
/// or a pointer loop.
fn name(raw: &[u8], mut pos: usize) -> Option<(String, usize)> {
    let mut labels: Vec<String> = Vec::new();
    let (mut end, mut jumps, mut length) = (None, 0, 0);
    loop {
        let n = usize::from(*raw.get(pos)?);
        if n == 0 {
            pos += 1;
            break;
        }
        if n & 0xC0 == 0xC0 {
            let low = usize::from(*raw.get(pos + 1)?);
            end.get_or_insert(pos + 2);
            pos = ((n & 0x3F) << 8) | low;
            jumps += 1;
            if jumps > 20 {
                return None;
            }
            continue;
        }
        if n & 0xC0 != 0 {
            return None;
        }
        let label = String::from_utf8_lossy(raw.get(pos + 1..pos + 1 + n)?).into_owned();
        length += label.chars().count() + 1;
        if length > MAX_NAME {
            return None;
        }
        labels.push(label);
        pos += 1 + n;
    }
    Some((labels.join("."), end.unwrap_or(pos)))
}

fn txt(data: &[u8]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut i = 0;
    while i < data.len() {
        let n = usize::from(data[i]);
        let chunk = &data[(i + 1).min(data.len())..(i + 1 + n).min(data.len())];
        i += 1 + n;
        if chunk.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(chunk);
        let (key, val) = text.split_once('=').unwrap_or((&text, ""));
        if !key.is_empty() && out.len() < 24 {
            out.insert(key.to_lowercase().chars().take(40).collect(), val.chars().take(120).collect());
        }
    }
    out
}

fn records(raw: &[u8]) -> Option<Vec<Record>> {
    let word = |at: usize| Some(u16::from_be_bytes([*raw.get(at)?, *raw.get(at + 1)?]));
    let (qd, an, ns, ar) = (word(4)?, word(6)?, word(8)?, word(10)?);
    let mut pos = 12;
    for _ in 0..qd {
        pos = name(raw, pos)?.1 + 4;
    }
    let mut out = Vec::new();
    for _ in 0..(usize::from(an) + usize::from(ns) + usize::from(ar)).min(200) {
        let (owner, at) = name(raw, pos)?;
        if at + 10 > raw.len() {
            break;
        }
        let (rtype, rdlen) = (word(at)?, usize::from(word(at + 8)?));
        pos = at + 10;
        let Some(data) = raw.get(pos..pos + rdlen) else { break };
        let value = match rtype {
            TYPE_PTR => Some(Value::Ptr(name(raw, pos)?.0)),
            TYPE_SRV if rdlen >= 6 => Some(Value::Srv(u16::from_be_bytes([data[4], data[5]]), name(raw, pos + 6)?.0)),
            TYPE_A => <[u8; 4]>::try_from(data).ok().map(|a| Value::Address(Ipv4Addr::from(a).to_string())),
            TYPE_AAAA => <[u8; 16]>::try_from(data).ok().map(|a| Value::Address(Ipv6Addr::from(a).to_string())),
            TYPE_TXT => Some(Value::Txt(txt(data))),
            _ => None,
        };
        pos += rdlen;
        if let Some(value) = value {
            let owner = if matches!(rtype, TYPE_A | TYPE_AAAA) { owner.to_lowercase() } else { owner };
            out.push(Record { name: owner, value });
        }
    }
    Some(out)
}

/// Every answer, authority and additional record in one mDNS packet. A packet that cannot be read gives none.
pub fn parse(raw: &[u8]) -> Vec<Record> {
    records(raw).unwrap_or_default()
}

/// A query packet for (name, type) pairs, with the unicast-response bit set.
pub fn build_query(questions: &[(&str, u16)]) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 0];
    out.extend((questions.len() as u16).to_be_bytes());
    out.extend([0; 6]);
    for (name, rtype) in questions {
        for label in name.trim_end_matches('.').split('.') {
            let b = &label.as_bytes()[..label.len().min(63)];
            out.push(b.len() as u8);
            out.extend(b);
        }
        out.push(0);
        out.extend(rtype.to_be_bytes());
        out.extend(0x8001u16.to_be_bytes());
    }
    out
}

/// Fold the records of the packets into `found` (instance to [`Found`]), in whatever order they arrive.
pub fn collect(packets: &[Vec<u8>], found: &mut BTreeMap<String, Found>) {
    let records: Vec<Record> = packets.iter().flat_map(|p| parse(p)).collect();
    for r in &records {
        if let Value::Ptr(instance) = &r.value {
            let service = r.name.to_lowercase();
            if SERVICES.contains(&service.as_str()) {
                found.entry(instance.clone()).or_insert_with(|| Found { service, instance: instance.clone(), ..Found::default() });
            }
        }
    }
    let mut hosts: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
    for r in &records {
        if let Value::Address(ip) = &r.value {
            hosts.entry(&r.name).or_default().push(ip);
        }
    }
    for r in &records {
        if let (Some(f), Value::Srv(port, target)) = (found.get_mut(&r.name), &r.value) {
            (f.port, f.host) = (Some(*port), target.to_lowercase());
        }
    }
    for f in found.values_mut() {
        for ip in hosts.get(f.host.as_str()).into_iter().flatten() {
            if !f.ips.contains(ip) {
                f.ips.push((*ip).clone());
            }
        }
    }
}

pub(crate) fn socket_on(ip: Ipv4Addr) -> Option<UdpSocket> {
    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, None).ok()?;
    socket.set_multicast_ttl_v4(255).ok()?;
    socket.set_multicast_if_v4(&ip).ok()?;
    socket.bind(&SocketAddr::new(IpAddr::V4(ip), 0).into()).ok()?;
    socket.set_nonblocking(true).ok()?;
    UdpSocket::from_std(socket.into()).ok()
}

async fn listen(heard: &mut mpsc::Receiver<Vec<u8>>, packets: &mut Vec<Vec<u8>>, time: Duration) {
    let until = tokio::time::Instant::now() + time;
    while let Ok(Some(packet)) = tokio::time::timeout_at(until, heard.recv()).await {
        if packets.len() < MAX_PACKETS {
            packets.push(packet);
        }
    }
}

pub(crate) async fn ask(sockets: &[Arc<UdpSocket>], questions: &[(&str, u16)]) {
    for chunk in questions.chunks(8) {
        for s in sockets {
            let _ = s.send_to(&build_query(chunk), GROUP).await; // an interface that will not send is skipped
        }
    }
}

/// Ask on every given local address and return what answered. Takes about twice `time`.
pub async fn scan(local_ips: &[String], time: Duration) -> Vec<Found> {
    let sockets: Vec<Arc<UdpSocket>> = local_ips.iter().filter_map(|ip| socket_on(ip.parse().ok()?)).map(Arc::new).collect();
    if sockets.is_empty() {
        return Vec::new();
    }
    let (send, mut heard) = mpsc::channel(256);
    let mut readers = tokio::task::JoinSet::new();
    for s in &sockets {
        let (s, send) = (Arc::clone(s), send.clone());
        readers.spawn(async move {
            let mut buf = vec![0u8; 9000];
            while let Ok((n, _)) = s.recv_from(&mut buf).await {
                if send.send(buf[..n].to_vec()).await.is_err() {
                    break;
                }
            }
        });
    }
    let mut found = BTreeMap::new();
    let mut packets = Vec::new();
    ask(&sockets, &SERVICES.map(|s| (s, TYPE_PTR))).await;
    listen(&mut heard, &mut packets, time).await;
    collect(&packets, &mut found);
    // Second round: an instance with no host or port asks for its SRV and TXT; then a host with no address, its A.
    let missing: Vec<String> = found.values().filter(|f| f.host.is_empty() || f.port.is_none()).map(|f| f.instance.clone()).collect();
    if !missing.is_empty() {
        ask(&sockets, &missing.iter().flat_map(|i| [(i.as_str(), TYPE_SRV), (i.as_str(), TYPE_TXT)]).collect::<Vec<_>>()).await;
        listen(&mut heard, &mut packets, time / 2).await;
        collect(&packets, &mut found);
    }
    let hosts: Vec<String> = found.values().filter(|f| !f.host.is_empty() && f.ips.is_empty()).map(|f| f.host.clone()).collect();
    if !hosts.is_empty() {
        ask(&sockets, &hosts.iter().map(|h| (h.as_str(), TYPE_A)).collect::<Vec<_>>()).await;
        listen(&mut heard, &mut packets, time / 2).await;
        collect(&packets, &mut found);
    }
    let mut out: Vec<Found> = found.into_values().collect();
    out.sort_by_key(|f| f.instance.to_lowercase());
    out
}

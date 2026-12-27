//! What this computer sees of its networks without asking any one device (`relay_core::finds::Look`): the networks it is on, every
//! service announced over mDNS, and the system's table of which hardware answers at which address.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::time::Duration;

use relay_core::finds::{Look, Neighbour, Network, Service};
use relay_core::future::BoxFuture;
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

use super::mdnsscan::{ask, parse, socket_on, Record, Value, TYPE_A, TYPE_PTR, TYPE_SRV, TYPE_TXT};
use super::netinfo;

const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const PORT: u16 = 5353;
/// Answers with every service type a device offers.
const EVERYTHING: &str = "_services._dns-sd._udp.local";
const MOST_RECORDS: usize = 20_000;
const MOST_KINDS: usize = 96;
const MOST_SERVICES: usize = 1000;
const ROUND: Duration = Duration::from_millis(900);

pub struct Around(pub relay_core::Net);

/// The networks of the routed port, else of every real port.
fn networks(routed: Option<IpAddr>) -> Vec<Network> {
    let gateway = netdev::get_default_gateway().ok().and_then(|g| g.ipv4.first().copied());
    let mut out: Vec<Network> = Vec::new();
    for port in netinfo::interfaces().into_iter().filter(|p| !p.vpn && !p.loopback) {
        for text in &port.ipv4 {
            let Some((address, prefix)) = text.split_once('/').and_then(|(a, p)| Some((a.parse::<Ipv4Addr>().ok()?, p.parse::<u8>().ok()?))) else { continue };
            // A virtual port is left out, unless the operator routed the search to it.
            let wanted = routed.map_or(!port.virtual_, |r| r == IpAddr::V4(address));
            if wanted && netinfo::usable(&address.to_string()) && !out.iter().any(|n| n.address == address) {
                let mask = u32::MAX.checked_shl(32 - u32::from(prefix.min(32))).unwrap_or(0);
                out.push(Network { address, prefix, gateway: gateway.filter(|g| u32::from(*g) & mask == u32::from(address) & mask) });
            }
        }
    }
    out
}

/// A second ear on the shared mDNS port: some senders answer only the whole group.
fn group_ear(ip: Ipv4Addr) -> Option<UdpSocket> {
    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, None).ok()?;
    socket.set_reuse_address(true).ok()?;
    #[cfg(unix)]
    let _ = socket.set_reuse_port(true);
    let bound = if cfg!(windows) { ip } else { GROUP };
    socket.bind(&SocketAddr::V4(SocketAddrV4::new(bound, PORT)).into()).ok()?;
    socket.join_multicast_v4(&GROUP, &ip).ok()?;
    socket.set_nonblocking(true).ok()?;
    UdpSocket::from_std(socket.into()).ok()
}

/// The service type at the end of an instance's full name: `Booth._ndi._tcp.local` gives (`Booth`, `_ndi._tcp`).
fn split_kind<'a>(full: &'a str, kinds: &BTreeSet<String>) -> Option<(&'a str, String)> {
    let lower = full.to_lowercase();
    let kind = kinds.iter().find(|k| lower.ends_with(&format!(".{k}.local")))?;
    let name = full.get(..full.len().checked_sub(kind.len() + ".local".len() + 1)?)?;
    Some((name, kind.clone()))
}

/// Put the records together, whatever order they came in: one [`Service`] per announced instance.
pub fn services(records: &[Record], kinds: &BTreeSet<String>) -> Vec<Service> {
    let mut found: BTreeMap<String, Service> = BTreeMap::new();
    for r in records {
        let Value::Ptr(full) = &r.value else { continue };
        let Some((name, kind)) = split_kind(full, kinds) else { continue };
        if found.len() < MOST_SERVICES && r.name.to_lowercase() == format!("{kind}.local") {
            found.entry(full.to_lowercase()).or_insert_with(|| Service { kind, name: name.to_owned(), ..Service::default() });
        }
    }
    let mut hosts: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
    for r in records {
        match &r.value {
            Value::Address(ip) if ip.contains('.') => hosts.entry(&r.name).or_default().push(ip),
            Value::Srv(port, target) => {
                if let Some(s) = found.get_mut(&r.name.to_lowercase()) {
                    (s.port, s.host) = (*port, target.to_lowercase());
                }
            }
            Value::Txt(text) => {
                if let Some(s) = found.get_mut(&r.name.to_lowercase()) {
                    s.text.extend(text.clone());
                }
            }
            _ => {}
        }
    }
    for s in found.values_mut() {
        for ip in hosts.get(s.host.as_str()).into_iter().flatten() {
            if !s.ips.contains(ip) {
                s.ips.push((*ip).clone());
            }
        }
    }
    found.into_values().collect()
}

/// Service types named in the answers to [`EVERYTHING`].
fn kinds_offered(records: &[Record]) -> impl Iterator<Item = String> + '_ {
    records.iter().filter(|r| r.name.eq_ignore_ascii_case(EVERYTHING)).filter_map(|r| match &r.value {
        Value::Ptr(kind) => kind.to_lowercase().strip_suffix(".local").filter(|k| k.starts_with('_') && k.len() < 80).map(str::to_owned),
        _ => None,
    })
}

async fn announced(ips: &[Ipv4Addr], first: Vec<&'static str>, time: Duration) -> Vec<Service> {
    let askers: Vec<Arc<UdpSocket>> = ips.iter().filter_map(|ip| socket_on(*ip)).map(Arc::new).collect();
    if askers.is_empty() {
        return Vec::new();
    }
    let ears = ips.iter().filter_map(|ip| group_ear(*ip)).map(Arc::new);
    let (send, mut heard) = mpsc::channel::<Vec<Record>>(256);
    let mut readers = tokio::task::JoinSet::new();
    for s in askers.iter().cloned().chain(ears) {
        let send = send.clone();
        readers.spawn(async move {
            let mut buffer = vec![0u8; 9000];
            while let Ok((n, _)) = s.recv_from(&mut buffer).await {
                if send.send(buffer.get(..n).map_or_default(parse)).await.is_err() {
                    break;
                }
            }
        });
    }
    let mut kinds: BTreeSet<String> = first.into_iter().map(str::to_owned).collect();
    let mut records: Vec<Record> = Vec::new();
    let mut asked: BTreeSet<(String, u16)> = BTreeSet::new();
    let end = tokio::time::Instant::now() + time;
    let mut round = 0;
    while tokio::time::Instant::now() < end {
        for kind in kinds_offered(&records) {
            if kinds.len() < MOST_KINDS {
                kinds.insert(kind);
            }
        }
        let mut wanted: Vec<(String, u16)> = kinds.iter().map(|k| (format!("{k}.local"), TYPE_PTR)).collect();
        for s in services(&records, &kinds) {
            let full = format!("{}.{}.local", s.name, s.kind);
            if s.host.is_empty() {
                wanted.push((full.clone(), TYPE_SRV));
            } else if s.ips.is_empty() {
                wanted.push((s.host.clone(), TYPE_A));
            }
            if s.text.is_empty() {
                wanted.push((full, TYPE_TXT));
            }
        }
        // The types are asked for twice, for a lost packet; everything else once.
        wanted.retain(|w| (round < 2 && w.1 == TYPE_PTR) || !asked.contains(w));
        if round < 2 {
            wanted.push((EVERYTHING.to_owned(), TYPE_PTR));
        }
        let questions: Vec<(&str, u16)> = wanted.iter().map(|(n, t)| (n.as_str(), *t)).collect();
        ask(&askers, &questions).await;
        asked.extend(wanted);
        round += 1;
        let until = end.min(tokio::time::Instant::now() + ROUND);
        while let Ok(Some(more)) = tokio::time::timeout_at(until, heard.recv()).await {
            if records.len() < MOST_RECORDS {
                records.extend(more);
            }
        }
    }
    services(&records, &kinds)
}

/// The hardware address in one word of the table, as `aa:bb:cc:dd:ee:ff`: macOS leaves out leading zeros, Windows uses dashes.
fn mac(word: &str) -> Option<String> {
    let octets: Vec<u8> = word.split([':', '-']).map(|p| (1..=2).contains(&p.len()).then(|| u8::from_str_radix(p, 16).ok()).flatten()).collect::<Option<_>>()?;
    // Not a device: nothing answered (all zero), or a broadcast or multicast address.
    let real = octets.len() == 6 && octets.iter().any(|o| *o != 0) && octets.first().is_some_and(|o| o & 1 == 0);
    real.then(|| octets.iter().map(|o| format!("{o:02x}")).collect::<Vec<_>>().join(":"))
}

/// Each address with its hardware address, from `arp -an`, `arp -a` or `/proc/net/arp`.
pub fn address_table(text: &str) -> Vec<Neighbour> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace().map(|w| w.trim_matches(['(', ')']));
            let ip = words.find_map(|w| w.parse::<Ipv4Addr>().ok())?;
            Some(Neighbour { ip: ip.to_string(), mac: words.find_map(mac)? })
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn table() -> String {
    std::fs::read_to_string("/proc/net/arp").unwrap_or_default()
}

#[cfg(not(target_os = "linux"))]
fn table() -> String {
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_owned());
        let mut c = std::process::Command::new(format!("{root}\\System32\\arp.exe"));
        c.arg("-a").creation_flags(NO_WINDOW);
        c
    };
    #[cfg(not(windows))]
    let mut command = {
        let mut c = std::process::Command::new("/usr/sbin/arp");
        c.arg("-an");
        c
    };
    command.stdin(std::process::Stdio::null()).output().map_or_default(|o| String::from_utf8_lossy(&o.stdout).into_owned())
}

impl Look for Around {
    fn networks(&self, class: &'static str) -> BoxFuture<'_, Vec<Network>> {
        let routed = self.0.routed_address(class);
        Box::pin(async move { tokio::task::spawn_blocking(move || networks(routed)).await.unwrap_or_default() })
    }

    fn announced(&self, class: &'static str, kinds: Vec<&'static str>, time: Duration) -> BoxFuture<'_, Vec<Service>> {
        Box::pin(async move {
            let ips: Vec<Ipv4Addr> = self.networks(class).await.into_iter().map(|n| n.address).collect();
            announced(&ips, kinds, time).await
        })
    }

    fn neighbours(&self) -> BoxFuture<'_, Vec<Neighbour>> {
        Box::pin(async { tokio::task::spawn_blocking(|| address_table(&table())).await.unwrap_or_default() })
    }
}

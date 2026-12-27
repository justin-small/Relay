//! Asking devices: whether a port is open, a module's question over TCP or UDP, a web page's title, and who a device says it is
//! over SNMP. Each only reads, waits a short time, and keeps a bounded amount of what comes back.

use std::collections::BTreeSet;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use relay_core::finds::{Answer, Probe, Way, NEVER};
use relay_core::net::{Net, UdpOptions};
use relay_core::snmp;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::task::JoinSet;
use tokio::time::{timeout, timeout_at, Instant};

use crate::KEY;

const CONNECT: Duration = Duration::from_millis(900);
const ANSWER: Duration = Duration::from_millis(1800);
/// How long UDP answers are waited for after the last question.
const LISTEN: Duration = Duration::from_millis(1500);
/// Connections open at once: a desktop system gives a program few to begin with, and Relay is also showing captions.
const AT_ONCE: usize = 96;
const ANSWER_MAX: usize = 16 * 1024;
const PAGE_MAX: usize = 48 * 1024;

/// Run `work` over `items`, at most `most` at once.
pub async fn each<T, R, F>(items: Vec<T>, most: usize, work: impl Fn(T) -> F) -> Vec<R>
where
    F: Future<Output = R> + Send + 'static,
    R: Send + 'static,
{
    let mut waiting = items.into_iter();
    let (mut set, mut out) = (JoinSet::new(), Vec::new());
    loop {
        while set.len() < most {
            let Some(item) = waiting.next() else { break };
            set.spawn(work(item));
        }
        let Some(done) = set.join_next().await else { break };
        out.extend(done.ok());
    }
    out
}

/// Which of `ports` accept a connection, on each address.
pub async fn knock(net: &Net, addresses: &[Ipv4Addr], ports: &BTreeSet<u16>) -> Vec<(Ipv4Addr, u16)> {
    // Port by port, so no one device is asked everything in the same instant.
    let mut doors: Vec<(Ipv4Addr, u16)> = Vec::new();
    for port in ports.iter().filter(|p| !NEVER.contains(p)) {
        doors.extend(addresses.iter().map(|a| (*a, *port)));
    }
    let open = each(doors, AT_ONCE, |(address, port)| {
        let net = net.clone();
        async move { net.connect_tcp(KEY, &address.to_string(), port, CONNECT).await.is_ok().then_some((address, port)) }
    })
    .await;
    open.into_iter().flatten().collect()
}

/// Connect, say `question`, and hand everything read so far to `enough` until it is satisfied, the time is up or the device stops.
async fn exchange<T>(net: &Net, address: Ipv4Addr, port: u16, question: &[u8], most: usize, enough: impl Fn(&[u8], bool) -> Option<T>) -> Option<T> {
    if NEVER.contains(&port) {
        return None;
    }
    let mut stream = net.connect_tcp(KEY, &address.to_string(), port, CONNECT).await.ok()?;
    let end = Instant::now() + ANSWER;
    if !question.is_empty() {
        timeout_at(end, stream.write_all(question)).await.ok()?.ok()?;
    }
    let mut got = Vec::new();
    let mut buffer = vec![0u8; 4096];
    loop {
        let read = timeout_at(end, stream.read(&mut buffer)).await;
        let n = match read {
            Ok(Ok(n)) => n,
            _ => 0,
        };
        got.extend_from_slice(buffer.get(..n)?);
        let last = n == 0 || got.len() >= most;
        if let Some(found) = enough(&got, last) {
            return Some(found);
        }
        if last {
            return None;
        }
    }
}

pub async fn tcp(net: &Net, address: Ipv4Addr, port: u16, probe: &Probe) -> Option<Answer> {
    // An answer the module is not sure of may be the first half of a better one.
    exchange(net, address, port, &(probe.ask)(), ANSWER_MAX, |got, last| (probe.reads)(got).filter(|a| last || a.sure >= 90)).await
}

/// One module's question to every address, over UDP.
pub async fn udp(net: &Net, addresses: &[Ipv4Addr], probe: &Probe) -> Vec<(Ipv4Addr, Answer)> {
    let (port, group, own) = match probe.way {
        Way::Udp(port) => (port, None, 0),
        Way::Group(port, group) => (port, Some(Ipv4Addr::from(group)), 0),
        Way::Same(port) => (port, None, port),
        Way::Tcp(_) | Way::Snmp(_) => return Vec::new(),
    };
    let Ok(socket) = net.udp(KEY, &UdpOptions { port: own, reuse: own != 0, broadcast: own != 0, ..UdpOptions::default() }) else { return Vec::new() };
    let question = (probe.ask)();
    let mut found: Vec<(Ipv4Addr, Answer)> = Vec::new();
    let mut buffer = vec![0u8; ANSWER_MAX];
    // Twice, for a lost datagram; the second time only those that have not answered.
    for _ in 0..2 {
        if let Some(group) = group {
            let _ = socket.send_to(&question, (group, port)).await;
        }
        let mut chunks = addresses.chunks(32).peekable();
        while let Some(chunk) = chunks.next() {
            for address in chunk.iter().filter(|a| !found.iter().any(|(f, _)| f == *a)) {
                let _ = socket.send_to(&question, (*address, port)).await;
            }
            let end = Instant::now() + if chunks.peek().is_some() { Duration::from_millis(20) } else { LISTEN };
            // An error is a refusal to an earlier question.
            while let Ok(got) = timeout_at(end, socket.recv_from(&mut buffer)).await {
                let Ok((n, from)) = got else { continue };
                let IpAddr::V4(ip) = from.ip() else { continue };
                if !addresses.contains(&ip) || found.iter().any(|(f, _)| *f == ip) {
                    continue;
                }
                if let Some(answer) = buffer.get(..n).and_then(probe.reads) {
                    found.push((ip, answer));
                }
            }
        }
    }
    found
}

/// One SNMP value, as text.
pub async fn snmp_text(net: &Net, address: Ipv4Addr, community: &str, oid: &[u32]) -> Option<String> {
    let socket = net.udp(KEY, &UdpOptions::default()).ok()?;
    let reply = snmp::ask(&socket, SocketAddr::new(IpAddr::V4(address), 161), community, false, &[oid], Duration::from_millis(800)).await?;
    reply.binds.into_iter().next().map(|(_, v)| v.text()).filter(|t| !t.is_empty())
}

/// Who a device says it is: `(sysDescr, sysObjectID, sysName)`. Asking every address also makes this computer's system look up
/// each one's hardware address, which is how a device that answers nothing at all is still seen.
pub async fn snmp_names(net: &Net, addresses: &[Ipv4Addr], community: &str) -> Vec<(Ipv4Addr, [String; 3])> {
    const DESCR: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 1, 0];
    const ID: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 2, 0];
    const NAME: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 5, 0];
    let Ok(socket) = net.udp(KEY, &UdpOptions::default()) else { return Vec::new() };
    let id = snmp::next_id();
    let question = snmp::request(false, community, id, &[DESCR, ID, NAME]);
    let mut found: Vec<(Ipv4Addr, [String; 3])> = Vec::new();
    let mut buffer = vec![0u8; snmp::DATAGRAM_MAX];
    for _ in 0..2 {
        let mut chunks = addresses.chunks(32).peekable();
        while let Some(chunk) = chunks.next() {
            for address in chunk.iter().filter(|a| !found.iter().any(|(f, _)| f == *a)) {
                let _ = socket.send_to(&question, (*address, 161)).await;
            }
            let end = Instant::now() + if chunks.peek().is_some() { Duration::from_millis(40) } else { LISTEN };
            while let Ok(got) = timeout_at(end, socket.recv_from(&mut buffer)).await {
                let Ok((n, from)) = got else { continue };
                let IpAddr::V4(ip) = from.ip() else { continue };
                let Some(reply) = buffer.get(..n).and_then(snmp::parse).filter(|r| r.id == id && r.error == 0) else { continue };
                if !addresses.contains(&ip) || found.iter().any(|(f, _)| *f == ip) {
                    continue;
                }
                let get = |oid: &[u32]| {
                    reply.binds.iter().find(|(o, _)| o == oid).map_or_default(|(_, v)| match v {
                        snmp::Value::Id(arcs) => arcs.iter().map(u32::to_string).collect::<Vec<_>>().join("."),
                        v => v.text().chars().take(160).collect(),
                    })
                };
                found.push((ip, [get(DESCR), get(ID), get(NAME)]));
            }
        }
    }
    found
}

/// The parts of a web answer that name a product: its title, its `Server`, where it sends a browser on to, and its sign-in name.
pub fn page_words(answer: &[u8]) -> String {
    let text = String::from_utf8_lossy(answer);
    if !text.starts_with("HTTP/") {
        return String::new();
    }
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut words: Vec<&str> = Vec::new();
    for line in head.lines().skip(1).take(60) {
        if let Some((name, value)) = line.split_once(':') {
            if ["server", "location", "www-authenticate", "x-powered-by"].iter().any(|n| name.trim().eq_ignore_ascii_case(n)) {
                words.push(value.trim());
            }
        }
    }
    // Only ASCII is folded, so places in the folded copy are places in the original.
    let folded = body.to_ascii_lowercase();
    let title = folded.find("<title").and_then(|at| {
        let from = at + folded.get(at..)?.find('>')? + 1;
        let to = from + folded.get(from..)?.find("</title")?;
        body.get(from..to)
    });
    words.extend(title.map(str::trim));
    words.join(" ").chars().filter(|c| !c.is_control()).take(300).collect()
}

/// The front page on `port`, as [`page_words`].
pub async fn page(net: &Net, address: Ipv4Addr, port: u16) -> String {
    let question = format!("GET / HTTP/1.1\r\nHost: {address}\r\nUser-Agent: Relay\r\nAccept: text/html\r\nConnection: close\r\n\r\n");
    exchange(net, address, port, question.as_bytes(), PAGE_MAX, |got, last| {
        let titled = got.windows(8).any(|w| w.eq_ignore_ascii_case(b"</title>"));
        (last || titled).then(|| page_words(got))
    })
    .await
    .unwrap_or_default()
}

/// Whether `work` ended within `most`.
pub async fn within(most: Duration, work: impl Future<Output = ()>) -> bool {
    timeout(most, work).await.is_ok()
}

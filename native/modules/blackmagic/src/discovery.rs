//! Finding Blackmagic gear on the LAN (#386): multicast DNS, and a probe of the subnet for ATEMs that mDNS misses.
//!
//! [`discover`] asks the LAN over mDNS for the service types Blackmagic products announce, and for the list of every service type, following any that look
//! like Blackmagic's. It lists the whole range (switchers, HyperDecks, Videohubs, Teranex, cameras, Web Presenters, Cloud Store, ...) so the operator sees
//! what is there; ATEMs, HyperDecks and Videohubs can be added (`addable`), the others are only listed.
//!
//! Checked on real hardware (2026-11-16): an ATEM Television Studio HD III (8.1.1) announces `_blackmagic._tcp` on 9910 with TXT `name`, `class=AtemSwitcher`,
//! `release version` and `unique id`. An ATEM 2 M/E Constellation HD (9.6.2) does not: it announces `_switcher_ctrl._udp` on 9910 (TXT: only `unique id`) and
//! `_videohub._tcp` on 9990 (its router, no TXT), and `_http._tcp` on 80 under the same instance name, whose TXT carries `device name`, `release version` and
//! `unique id` (uppercase). The control service's TXT has only a lowercase `unique id`, so every instance fills the keys its own TXT lacks from its
//! `_http._tcp` twin, and ids are compared lowercase. `_hyperdeck_ctrl._tcp` is asked for too, and the service-type list catches anything else with a
//! Blackmagic word in its name. A product is told apart by the words in its service type, its TXT `class` and `name`, and its instance name.
//!
//! [`probe`] is the fallback where mDNS is blocked or the switcher is on a VLAN that does not pass it: it sends the ATEM's "hello" to every address in this
//! computer's /24 and lists the ones that answer. A switcher holds a session open for a few seconds for each hello it answers, so the probe runs only when
//! the operator asks for it. Both go out through the module's traffic class, so they use the network port the operator chose for it.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use relay_core::caps::LocalPort;
use relay_core::net::{Net, UdpOptions};
use serde_json::{json, Value};

use crate::atem::{self, HELLO};
use crate::TRAFFIC;

const MDNS_GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const MDNS_PORT: u16 = 5353;
const META: &str = "_services._dns-sd._udp.local";
pub const SERVICES: [&str; 4] = ["_blackmagic._tcp.local", "_switcher_ctrl._udp.local", "_hyperdeck_ctrl._tcp.local", "_videohub._tcp.local"];
/// Where a Constellation keeps the TXT its other services leave out.
const HTTP: &str = "_http._tcp.local";
const BMD_WORDS: [&str; 7] = ["blackmagic", "bmd", "atem", "hyperdeck", "videohub", "teranex", "ultimatte"];
const MAX_FOUND: usize = 200;
const MAX_PROBE_NETS: usize = 2;

const PTR: u16 = 12;
const TXT: u16 = 16;
const SRV: u16 = 33;
const A: u16 = 1;

const ADDABLE: [&str; 3] = ["atem", "hyperdeck", "videohub"];
/// (family, label, words that mark it), checked in order.
const FAMILIES: [(&str, &str, &[&str]); 9] = [
    ("atem", "ATEM switcher", &["atem", "switcher_ctrl"]),
    ("hyperdeck", "HyperDeck recorder", &["hyperdeck"]),
    ("videohub", "Videohub router", &["videohub"]),
    ("teranex", "Teranex converter", &["teranex"]),
    ("ultimatte", "Ultimatte keyer", &["ultimatte"]),
    ("streaming", "Web Presenter / Streaming", &["web presenter", "webpresenter", "streaming"]),
    ("storage", "Cloud Store", &["cloud store", "cloudstore", "cloud pod"]),
    ("monitor", "SmartView / SmartScope", &["smartview", "smartscope"]),
    ("camera", "Camera", &["ursa", "pocket", "studio camera", "camera"]),
];
const UID_KEYS: [&str; 5] = ["unique id", "uniqueid", "unique_id", "serial", "serial number"];

/// A DNS message that does not parse.
#[derive(Debug, PartialEq, Eq)]
pub struct BadMessage;

/// One resource record: (name, type, rdata, the name a PTR or SRV points at).
pub type Record = (String, u16, Vec<u8>, String);

// ------------------------------------------------------------------------------------------------------------------------- wire format
fn name_bytes(labels: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for l in labels.split('.').filter(|l| !l.is_empty()) {
        out.push(u8::try_from(l.len()).unwrap_or(63));
        out.extend_from_slice(l.as_bytes());
    }
    out.push(0);
    out
}

/// A question for `name` of type `rtype` (class IN).
pub fn question(name: &str, rtype: u16) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    out.extend(name_bytes(name.trim_end_matches('.')));
    out.extend_from_slice(&rtype.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out
}

fn read_name(data: &[u8], mut pos: usize) -> Result<(String, usize), BadMessage> {
    let (mut labels, mut end, mut jumped, mut hops) = (Vec::new(), pos, false, 0);
    loop {
        if pos >= data.len() || hops > 20 {
            return Err(BadMessage);
        }
        let n = usize::from(data[pos]);
        if n == 0 {
            pos += 1;
            break;
        }
        if n & 0xC0 == 0xC0 {
            if pos + 1 >= data.len() {
                return Err(BadMessage);
            }
            let ptr = ((n & 0x3F) << 8) | usize::from(data[pos + 1]);
            if !jumped {
                end = pos + 2;
            }
            pos = ptr;
            jumped = true;
            hops += 1;
            continue;
        }
        let label = data.get(pos + 1..pos + 1 + n).unwrap_or(&data[(pos + 1).min(data.len())..]);
        labels.push(String::from_utf8_lossy(label).into_owned());
        pos += 1 + n;
    }
    Ok((labels.join("."), if jumped { end } else { pos }))
}

/// Every resource record in a DNS message.
pub fn parse_records(data: &[u8]) -> Result<Vec<Record>, BadMessage> {
    if data.len() < 12 {
        return Err(BadMessage);
    }
    let count = |i: usize| usize::from(u16::from_be_bytes([data[i], data[i + 1]]));
    let (qd, an, ns, ar) = (count(4), count(6), count(8), count(10));
    let mut pos = 12;
    for _ in 0..qd {
        let (_, p) = read_name(data, pos)?;
        pos = p + 4;
    }
    let mut out = Vec::new();
    for _ in 0..an + ns + ar {
        let (name, p) = read_name(data, pos)?;
        pos = p;
        let head = data.get(pos..pos + 10).ok_or(BadMessage)?;
        let rtype = u16::from_be_bytes([head[0], head[1]]);
        let rdlen = usize::from(u16::from_be_bytes([head[8], head[9]]));
        pos += 10;
        let rdata = data.get(pos..pos + rdlen).ok_or(BadMessage)?.to_vec();
        let target = if rtype == PTR {
            read_name(data, pos)?.0
        } else if rtype == SRV && rdlen >= 7 {
            read_name(data, pos + 6)?.0
        } else {
            String::new()
        };
        out.push((name, rtype, rdata, target));
        pos += rdlen;
    }
    Ok(out)
}

/// A TXT record's `key=value` items, keys lowercase, the first of a key kept.
pub fn parse_txt(rdata: &[u8]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut pos = 0;
    while pos < rdata.len() {
        let n = usize::from(rdata[pos]);
        let item = String::from_utf8_lossy(rdata.get(pos + 1..(pos + 1 + n).min(rdata.len())).unwrap_or(&[])).into_owned();
        pos += 1 + n;
        let (key, value) = item.split_once('=').unwrap_or((item.as_str(), ""));
        if !key.is_empty() && !out.iter().any(|(k, _)| *k == key.to_lowercase()) {
            out.push((key.to_lowercase(), value.trim().chars().take(100).collect()));
        }
    }
    out
}

fn get<'a>(t: &'a [(String, String)], key: &str) -> &'a str {
    t.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v.as_str())
}

// ------------------------------------------------------------------------------------------------------------------------ what was found
/// The family a product is in and its label, from the words in these texts.
pub fn family(texts: &[&str]) -> (&'static str, &'static str) {
    let hay = texts.iter().filter(|t| !t.is_empty()).map(|t| t.to_lowercase()).collect::<Vec<_>>().join(" ");
    FAMILIES.iter().find(|(_, _, words)| words.iter().any(|w| hay.contains(w))).map_or(("other", "Blackmagic device"), |(f, l, _)| (f, l))
}

fn looks_blackmagic(service: &str) -> bool {
    let s = service.to_lowercase();
    BMD_WORDS.iter().any(|w| s.contains(w))
}

fn uid_of(txt: &[(String, String)], instance: &str) -> String {
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, ':' | '.' | '_' | '-');
    for key in UID_KEYS.iter().chain(["id"].iter()) {
        let v = get(txt, key);
        if !v.is_empty() {
            // A Constellation sends its id in both cases.
            return v.chars().filter(|c| ok(*c)).take(64).collect::<String>().to_lowercase();
        }
    }
    if instance.is_empty() {
        String::new()
    } else {
        format!("n:{}", instance.chars().map(|c| if ok(c) { c } else { '-' }).collect::<String>()).chars().take(64).collect()
    }
}

/// Devices in a set of records: one per instance of a Blackmagic service type, with its address when known.
pub fn collect(records: &[Record], services: &BTreeSet<String>) -> Vec<Value> {
    let lower = |s: &str| s.to_lowercase();
    let srv: Vec<(String, (u16, String))> = records.iter().filter(|(_, t, d, _)| *t == SRV && d.len() >= 7).map(|(n, _, d, t)| (lower(n), (u16::from_be_bytes([d[4], d[5]]), t.clone()))).collect();
    let txt: Vec<(String, Vec<(String, String)>)> = records.iter().filter(|(_, t, _, _)| *t == TXT).map(|(n, _, d, _)| (lower(n), parse_txt(d))).collect();
    let addr: Vec<(String, String)> = records.iter().filter(|(_, t, d, _)| *t == A && d.len() == 4).map(|(n, _, d, _)| (lower(n).trim_end_matches('.').to_owned(), Ipv4Addr::new(d[0], d[1], d[2], d[3]).to_string())).collect();
    let find_txt = |name: &str| txt.iter().find(|(n, _)| n == name).map(|(_, t)| t.clone()).unwrap_or_default();
    let mut found: Vec<(String, Value)> = Vec::new();
    for (n, ty, _, full) in records {
        let service = lower(n);
        if *ty != PTR || !services.contains(&service) || full.is_empty() || found.iter().any(|(k, _)| *k == lower(full)) {
            continue;
        }
        let suffix = format!(".{service}");
        let instance = if lower(full).ends_with(&suffix) { full.get(..full.len().saturating_sub(suffix.len())).unwrap_or(full).to_owned() } else { full.clone() };
        let (port, host) = srv.iter().find(|(k, _)| *k == lower(full)).map(|(_, v)| v.clone()).unwrap_or((0, String::new()));
        let t: Vec<(String, String)> = if service == HTTP {
            find_txt(&lower(full))
        } else {
            let mut t = find_txt(&lower(full));
            for kv in find_txt(&lower(&format!("{instance}.{HTTP}"))) {
                if !t.iter().any(|(k, _)| *k == kv.0) {
                    t.push(kv);
                }
            }
            t
        };
        let model = [get(&t, "name"), get(&t, "model"), get(&t, "device name"), instance.as_str()].into_iter().find(|s| !s.is_empty()).unwrap_or("");
        let (fid, label) = family(&[&service, get(&t, "class"), get(&t, "name"), &instance]);
        let address = addr.iter().find(|(k, _)| *k == lower(&host).trim_end_matches('.')).map(|(_, v)| v.clone()).unwrap_or_default();
        let firmware = [get(&t, "release version"), get(&t, "internal version"), get(&t, "version")].into_iter().find(|s| !s.is_empty()).unwrap_or("");
        found.push((
            lower(full),
            json!({
                "name": instance.chars().take(60).collect::<String>(), "model": model.chars().take(60).collect::<String>(), "family": fid, "kind": label,
                "atem": fid == "atem", "addable": ADDABLE.contains(&fid), "service": service.strip_suffix(".local").unwrap_or(&service),
                "host": host.trim_end_matches('.'), "address": address, "port": port, "uid": uid_of(&t, &instance),
                "firmware": firmware.chars().take(40).collect::<String>(),
            }),
        ));
        if found.len() >= MAX_FOUND {
            break;
        }
    }
    // One device may announce several service types: keep one entry per unique id. An ATEM entry beats any other, then the one on the switcher's control
    // port (a Constellation's router also says ATEM), then one with an address; an address the kept entry lacks is taken from the one dropped.
    let rank = |f: &Value| (f["atem"] == json!(true), f["atem"] == json!(true) && f["port"] == json!(atem::PORT), !f["address"].as_str().unwrap_or("").is_empty());
    let mut out: Vec<(String, Value)> = Vec::new();
    for (_, f) in found {
        let key = [f["uid"].as_str().unwrap_or(""), f["address"].as_str().unwrap_or(""), f["name"].as_str().unwrap_or("")].into_iter().find(|s| !s.is_empty()).unwrap_or("").to_owned();
        match out.iter().position(|(k, _)| *k == key) {
            None => out.push((key, f)),
            Some(i) => {
                let have = out[i].1.clone();
                let (mut keep, drop) = if rank(&f) > rank(&have) { (f, have) } else { (have, f) };
                let host_ok = drop["host"] == json!("") || drop["host"] == keep["host"];
                if keep["address"] == json!("") && drop["address"] != json!("") && host_ok {
                    keep["address"] = drop["address"].clone();
                }
                out[i].1 = keep;
            }
        }
    }
    let mut list: Vec<Value> = out.into_iter().map(|(_, v)| v).collect();
    list.sort_by_key(|f| (f["atem"] != json!(true), f["kind"].as_str().unwrap_or("").to_owned(), f["name"].as_str().unwrap_or("").to_lowercase()));
    list
}

/// Ask the LAN for Blackmagic products over mDNS and return what answers within `seconds`.
pub async fn discover(net: &Net, seconds: f64) -> Vec<Value> {
    let mut services: BTreeSet<String> = SERVICES.iter().map(|s| (*s).to_owned()).collect();
    let mut records: Vec<Record> = Vec::new();
    let mut asked: BTreeSet<(u16, String)> = BTreeSet::new();
    let Ok(sock) = net.udp(TRAFFIC, &UdpOptions::default()) else {
        tracing::info!("Blackmagic mDNS search not possible: the network port is not available");
        return Vec::new();
    };
    let _ = sock.set_multicast_ttl_v4(255);
    let group = SocketAddr::new(IpAddr::V4(MDNS_GROUP), MDNS_PORT);
    let mut first: Vec<Vec<u8>> = SERVICES.iter().map(|s| question(s, PTR)).collect();
    first.push(question(META, PTR));
    let end = tokio::time::Instant::now() + Duration::from_secs_f64(seconds);
    let mut sent: Option<tokio::time::Instant> = None;
    let mut buf = vec![0u8; 9000];
    while tokio::time::Instant::now() < end {
        if sent.is_none_or(|t| t.elapsed() > Duration::from_millis(900)) {
            for q in &first {
                let _ = sock.send_to(q, group).await;
            }
            sent = Some(tokio::time::Instant::now());
        }
        let Ok(Ok((n, _))) = tokio::time::timeout(Duration::from_millis(200), sock.recv_from(&mut buf)).await else { continue };
        let Ok(more) = parse_records(&buf[..n]) else { continue };
        records.extend(more);
        if records.len() > 4000 {
            records.drain(..records.len() - 4000);
        }
        for (n, ty, _, t) in records.clone() {
            let n = n.to_lowercase();
            if ty == PTR && n == META && !t.is_empty() && looks_blackmagic(&t) && !services.contains(&t.to_lowercase()) {
                services.insert(t.to_lowercase());
                let q = question(&t, PTR);
                let _ = sock.send_to(&q, group).await;
                first.push(q);
            }
            // A responder that answered with less than all of it: ask for the rest by name.
            let mut wants: Vec<(u16, String)> = Vec::new();
            if ty == PTR && services.contains(&n) && !t.is_empty() {
                wants = vec![(SRV, t.clone()), (TXT, t.clone())];
                if n != HTTP && t.to_lowercase().ends_with(&format!(".{n}")) {
                    wants.push((TXT, format!("{}.{HTTP}", &t[..t.len() - n.len() - 1])));
                }
            } else if ty == SRV && !t.is_empty() {
                wants = vec![(A, t.clone())];
            }
            for w in wants {
                if asked.insert(w.clone()) {
                    let _ = sock.send_to(&question(&w.1, w.0), group).await;
                }
            }
        }
    }
    collect(&records, &services)
}

// ------------------------------------------------------------------------------------------------------------------------ subnet probe
/// Every other address in the /24 of each of this computer's addresses (at most two networks), or of the address the traffic class goes out of.
pub fn probe_targets(net: &Net, ports: &[LocalPort]) -> Vec<String> {
    let mut mine: Vec<Ipv4Addr> = Vec::new();
    if let Some(IpAddr::V4(a)) = net.routed_address(TRAFFIC) {
        mine.push(a);
    } else {
        for p in ports.iter().filter(|p| !p.virtual_) {
            mine.extend(p.addresses.iter().filter_map(|a| a.parse::<Ipv4Addr>().ok()).filter(|a| !a.is_loopback() && !a.is_link_local()));
        }
    }
    targets_for(&mine)
}

/// The hosts of each address's /24, without the addresses themselves.
pub fn targets_for(mine: &[Ipv4Addr]) -> Vec<String> {
    let mut nets: Vec<[u8; 3]> = Vec::new();
    for a in mine {
        let o = a.octets();
        if !nets.contains(&[o[0], o[1], o[2]]) {
            nets.push([o[0], o[1], o[2]]);
        }
    }
    let mut out = Vec::new();
    for n in nets.iter().take(MAX_PROBE_NETS) {
        for h in 1..=254u8 {
            let a = Ipv4Addr::new(n[0], n[1], n[2], h);
            if !mine.contains(&a) {
                out.push(a.to_string());
            }
        }
    }
    out
}

/// Send the ATEM hello to each address and list those that answer as a switcher would.
pub async fn probe(net: &Net, targets: &[String], port: u16, seconds: f64) -> Vec<Value> {
    if targets.is_empty() {
        return Vec::new();
    }
    let Ok(sock) = net.udp(TRAFFIC, &UdpOptions::default()) else {
        tracing::info!("Blackmagic probe not possible: the network port is not available");
        return Vec::new();
    };
    let _ = sock.writable().await;
    for host in targets {
        if let Ok(ip) = host.parse::<IpAddr>() {
            let _ = sock.send_to(&HELLO, SocketAddr::new(ip, port)).await;
        }
    }
    let mut found: Vec<(Ipv4Addr, Value)> = Vec::new();
    let end = tokio::time::Instant::now() + Duration::from_secs_f64(seconds);
    let mut buf = vec![0u8; 2048];
    while tokio::time::Instant::now() < end {
        let Ok(Ok((n, from))) = tokio::time::timeout(Duration::from_millis(100), sock.recv_from(&mut buf)).await else { continue };
        let IpAddr::V4(ip) = from.ip() else { continue };
        let Ok(head) = atem::parse_header(&buf[..n]) else { continue };
        if head.flags & atem::NEW_SESSION != 0 && targets.contains(&ip.to_string()) && !found.iter().any(|(a, _)| *a == ip) {
            found.push((ip, json!({"name": format!("ATEM at {ip}"), "model": "", "family": "atem", "kind": "ATEM switcher", "atem": true, "addable": true, "service": "probe", "host": "", "address": ip.to_string(), "port": port, "uid": "", "firmware": ""})));
        }
    }
    found.sort_by_key(|(a, _)| *a);
    found.into_iter().map(|(_, v)| v).collect()
}

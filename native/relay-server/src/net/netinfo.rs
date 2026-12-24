//! This computer's network ports (`app/netinfo.py`): one record per usable adapter, with a stable id, its addresses and
//! whether the link is up. The Rust form reads them with `netdev` instead of `ifaddr`, `ifconfig` and `/sys/class/net`.
//!
//! The ids match Python's, because a route saved in `config.json` names a port by id (`mac:<mac>` for hardware with a MAC,
//! `name:<name>` for a bridge, a VPN or an adapter with no MAC), and the Python server may read the same file.

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A list this young is used as it is.
const FRESH: Duration = Duration::from_secs(2);
/// One older than this is not used at all; in between it is used while a blocking thread reads a new one.
const STALE: Duration = Duration::from_secs(10);

struct Held {
    read: Instant,
    reading: bool,
    ports: Arc<[Port]>,
}

static HELD: Mutex<Option<Held>> = Mutex::new(None);

fn held() -> std::sync::MutexGuard<'static, Option<Held>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

fn read_now() -> Arc<[Port]> {
    let ports: Arc<[Port]> = interfaces().into();
    *held() = Some(Held { read: Instant::now(), reading: false, ports: Arc::clone(&ports) });
    ports
}

/// The ports, read on a blocking thread: for async code that wants them as they are now.
pub async fn listed() -> Vec<Port> {
    tokio::task::spawn_blocking(|| read_now().to_vec()).await.unwrap_or_default()
}

/// The ports as read in the last few seconds, for code that cannot wait and asks often (every routed socket does).
pub fn recent() -> Arc<[Port]> {
    let mut cache = held();
    if let Some(h) = cache.as_mut() {
        let age = h.read.elapsed();
        if age < FRESH {
            return Arc::clone(&h.ports);
        }
        if let Some(runtime) = tokio::runtime::Handle::try_current().ok().filter(|_| age < STALE) {
            if !h.reading {
                h.reading = true;
                runtime.spawn_blocking(read_now);
            }
            return Arc::clone(&h.ports);
        }
    }
    drop(cache);
    read_now()
}

/// The address Relay holds for itself while it is in charge (`spare/address.rs`).
static SHARED: Mutex<Option<Ipv4Addr>> = Mutex::new(None);

/// Say which address is the shared one, so that links, codes and modules use it before the computer's own.
pub fn set_shared(ip: Option<Ipv4Addr>) {
    *SHARED.lock().unwrap_or_else(PoisonError::into_inner) = ip;
}

/// Put the shared address first on its port, with the network of the port's own address: the system has it with a mask of one
/// address, which would read as a network of its own.
pub fn shared_first(ports: &mut [Port], ip: Ipv4Addr) {
    let read = |a: &str| a.split_once('/').and_then(|(ip, p)| Some((ip.parse::<Ipv4Addr>().ok()?, p.parse::<u32>().ok()?)));
    for p in ports {
        let Some(at) = p.ipv4.iter().position(|a| read(a).is_some_and(|(a, _)| a == ip)) else { continue };
        let held = p.ipv4.remove(at);
        let on = p.ipv4.iter().filter_map(|a| read(a)).find(|(own, prefix)| {
            (1..32).contains(prefix) && u32::from(*own) >> (32 - prefix) == u32::from(ip) >> (32 - prefix)
        });
        p.ipv4.insert(0, on.map_or(held, |(_, prefix)| format!("{ip}/{prefix}")));
    }
}

/// One network port as the machine shows it now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub id: String,
    pub name: String,
    pub friendly_name: String,
    pub mac: Option<String>,
    /// Interface notation, `192.168.1.20/24`.
    pub ipv4: Vec<String>,
    pub default_route: bool,
    /// `None` when the OS does not say.
    pub up: Option<bool>,
    pub virtual_: bool,
    pub vpn: bool,
    pub loopback: bool,
    pub link_local_only: bool,
}

impl Port {
    /// What sort of port it is, from what the OS calls it (`netinfo.KINDS`).
    pub fn kind(&self) -> &'static str {
        let name = self.name.to_ascii_lowercase();
        let friendly = self.friendly_name.to_ascii_lowercase();
        if self.loopback {
            "loopback"
        } else if self.vpn {
            "vpn"
        } else if name.starts_with("bridge") || name.starts_with("br-") {
            "bridge"
        } else if self.virtual_ {
            "virtual"
        } else if name.starts_with("wl") || friendly.contains("wi-fi") || friendly.contains("wireless") || friendly.contains("wlan") {
            "wifi"
        } else if name.starts_with("en") || name.starts_with("eth") || friendly.contains("ethernet") || friendly.contains("lan") {
            "ethernet"
        } else {
            "other"
        }
    }

    pub fn addresses(&self) -> Vec<String> {
        self.ipv4.iter().map(|a| a.split('/').next().unwrap_or(a).to_owned()).collect()
    }
}

/// An address Relay may hand out: not loopback, link-local, unspecified or multicast.
pub fn usable(ip: &str) -> bool {
    match ip.parse::<Ipv4Addr>() {
        Ok(a) => !(a.is_loopback() || a.is_link_local() || a.is_unspecified() || a.is_multicast()),
        Err(_) => false,
    }
}

fn starts_with_any(name: &str, prefixes: &[&str]) -> bool {
    let lower = name.to_ascii_lowercase();
    prefixes.iter().any(|p| lower.starts_with(p))
}

fn is_vpn_name(name: &str) -> bool {
    starts_with_any(name, &["utun", "ipsec", "ppp", "tun", "tap", "wg", "tailscale", "zt", "nordlynx", "vpn"])
}

fn is_virtual_name(name: &str) -> bool {
    starts_with_any(
        name,
        &["bridge", "br-", "docker", "veth", "vmnet", "vboxnet", "virbr", "vnic", "lxc", "lxd", "cni", "flannel", "podman"],
    )
}

/// The OS's own plumbing (Apple Wireless Direct, the hotspot, IPv6 tunnels, container veths): `awdl0`, `llw0`, `ap1`...
fn is_noise_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("veth") {
        return true;
    }
    for stem in ["awdl", "llw", "anpi", "ap", "gif", "stf", "xhc", "p2p"] {
        if let Some(rest) = lower.strip_prefix(stem) {
            if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

fn mac_text(octets: [u8; 6]) -> Option<String> {
    if octets == [0; 6] {
        return None;
    }
    Some(octets.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":"))
}

/// Give each port its stable id, as `_with_ids` does: `mac:<mac>` for hardware with a MAC, `name:<name>` otherwise, and the
/// name added when two hardware ports share a MAC.
pub fn with_ids(mut ports: Vec<Port>) -> Vec<Port> {
    let base: Vec<String> = ports
        .iter()
        .map(|p| match (&p.mac, p.virtual_) {
            (Some(mac), false) => format!("mac:{mac}"),
            _ => format!("name:{}", p.name),
        })
        .collect();
    for (i, p) in ports.iter_mut().enumerate() {
        let shared = base[i].starts_with("mac:") && base.iter().filter(|b| **b == base[i]).count() > 1;
        p.id = if shared { format!("{}/{}", base[i], p.name) } else { base[i].clone() };
    }
    ports
}

/// Ports left out of the list: loopback and the OS's own plumbing, unless one carries a LAN address.
pub fn hidden(p: &Port) -> bool {
    if p.loopback {
        return true;
    }
    if p.addresses().iter().any(|a| usable(a)) {
        return false;
    }
    if is_noise_name(&p.name) {
        return true;
    }
    p.virtual_ && p.ipv4.is_empty()
}

/// One record per usable port, in the order the OS lists them. Unplugged hardware is listed, marked down.
pub fn interfaces() -> Vec<Port> {
    let ports: Vec<Port> = netdev::get_interfaces()
        .into_iter()
        .map(|i| {
            let ipv4: Vec<String> = i.ipv4.iter().map(|n| format!("{}/{}", n.addr(), n.prefix_len())).collect();
            let loopback = i.is_loopback() || i.ipv4.iter().any(|n| n.addr().is_loopback());
            let vpn = !loopback && (is_vpn_name(&i.name) || i.is_tun());
            let virtual_ = loopback
                || vpn
                || is_virtual_name(&i.name)
                || matches!(i.if_type, netdev::interface::InterfaceType::Tunnel);
            let link_local_only = !i.ipv4.is_empty() && i.ipv4.iter().all(|n| n.addr().is_link_local());
            let friendly = i.friendly_name.clone().or_else(|| i.description.clone()).unwrap_or_else(|| i.name.clone());
            Port {
                id: String::new(),
                name: i.name.clone(),
                friendly_name: friendly,
                mac: i.mac_addr.and_then(|m| mac_text(m.octets())),
                ipv4,
                default_route: i.default,
                up: Some(i.is_running() || i.is_up() && !i.ipv4.is_empty()),
                virtual_,
                vpn,
                loopback,
                link_local_only,
            }
        })
        .collect();
    let mut ports: Vec<Port> = with_ids(ports).into_iter().filter(|p| !hidden(p)).collect();
    let shared = *SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(ip) = shared {
        shared_first(&mut ports, ip);
    }
    ports
}

/// LAN addresses, the default route's first, then the operator's extras (`RELAY_ADMIN_IPS`). Empty with no network.
pub fn lan_ips(ports: &[Port]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for p in ports.iter().filter(|p| !p.loopback) {
        for a in p.addresses() {
            if usable(&a) && !found.contains(&a) {
                found.push(a);
            }
        }
    }
    if let Some(first) = ports.iter().filter(|p| p.default_route && !p.loopback).flat_map(Port::addresses).find(|a| usable(a)) {
        found.retain(|a| *a != first);
        found.insert(0, first);
    }
    for extra in extra_ips() {
        if !found.contains(&extra) {
            found.push(extra);
        }
    }
    found
}

/// `RELAY_ADMIN_IPS`, parsed; entries that are not IP addresses are ignored.
pub fn extra_ips() -> Vec<String> {
    let raw = std::env::var("RELAY_ADMIN_IPS").unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for item in raw.replace(';', ",").split(',') {
        let item = item.trim();
        if item.parse::<std::net::IpAddr>().is_ok() && !out.iter().any(|o| o == item) {
            out.push(item.to_owned());
        }
    }
    out
}

/// Link speed in Mbit/s by interface name, for the ports whose speed the OS tells. Asked only by the Network page: macOS answers
/// through `ifconfig`, which is kept for a while.
#[cfg(target_os = "macos")]
pub fn speeds() -> std::collections::HashMap<String, u64> {
    use std::sync::{Mutex, PoisonError};
    use std::time::{Duration, Instant};
    type Kept = Option<(Instant, std::collections::HashMap<String, u64>)>;
    static KEPT: Mutex<Kept> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, speeds)) = kept.as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(30)) {
        return speeds.clone();
    }
    let said = std::process::Command::new("/sbin/ifconfig").args(["-a", "-v"]).output().map_or_default(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let speeds = ifconfig_speeds(&said);
    *kept = Some((Instant::now(), speeds.clone()));
    speeds
}

#[cfg(not(target_os = "macos"))]
pub fn speeds() -> std::collections::HashMap<String, u64> {
    netdev::get_interfaces().into_iter().filter_map(|i| Some((i.name, mbps(i.transmit_speed?)?))).collect()
}

/// Mbit/s from bits per second; `None` for the values an OS gives when it does not know.
pub fn mbps(bits: u64) -> Option<u64> {
    (bits < 1 << 63).then_some(bits / 1_000_000).filter(|m| *m > 0)
}

/// Each interface's speed in `ifconfig -a -v` output, from its media line (`_speed_from_media`).
pub fn ifconfig_speeds(text: &str) -> std::collections::HashMap<String, u64> {
    let mut out = std::collections::HashMap::new();
    let mut current = "";
    for line in text.lines() {
        if let Some((name, _)) = line.split_once(": flags=").filter(|_| !line.starts_with(char::is_whitespace)) {
            current = name;
        } else if let Some(media) = line.trim_start().strip_prefix("media:") {
            if let Some(speed) = media_speed(media) {
                out.entry(current.to_owned()).or_insert(speed);
            }
        }
    }
    out
}

/// "autoselect (1000baseT <full-duplex>)" is 1000, "10Gbase-T" is 10000.
fn media_speed(media: &str) -> Option<u64> {
    let lower = media.to_ascii_lowercase();
    lower.match_indices("base").find_map(|(at, _)| {
        let head = lower[..at].trim_end();
        let (head, scale) = match head.strip_suffix('g') {
            Some(h) => (h, 1000.0),
            None => (head, 1.0),
        };
        let digits = &head[head.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').len()..];
        digits.parse::<f64>().ok().map(|n| (n * scale) as u64)
    })
}

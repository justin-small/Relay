//! The shared address: an address that belongs to Relay and not to either computer. Only the active one holds it, so whatever
//! was told that address (a browser, a printed code, a mixer, a button box) reaches whichever computer is in charge.
//!
//! It is added to the network port that is on the same network, with a mask of one address, and never saved in the system's
//! own settings. Changing a port's addresses needs the system's leave: Windows gives it to an elevated Relay, the Linux
//! service has it (`tools/relay.service`), and a Mac or a Linux desktop needs [`permit`]'s one command, once.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::process::{Command, Stdio};

/// The mask an address is added with, which tells it from one the system's own settings gave the port.
const ALONE: u8 = 32;
const SUDO: &str = "/usr/bin/sudo";

/// An IPv4 address two computers on a network may take turns with.
pub fn read(text: &str) -> Option<Ipv4Addr> {
    let ip: Ipv4Addr = text.trim().parse().ok()?;
    let usable = !(ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast());
    usable.then_some(ip)
}

/// A port as this needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nic {
    pub name: String,
    pub ipv4: Vec<(Ipv4Addr, u8)>,
}

fn bits(ip: Ipv4Addr, prefix: u8) -> u32 {
    u32::from(ip).checked_shr(32 - u32::from(prefix.min(32))).unwrap_or(0)
}

/// Where the address stands on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// Relay holds it, on this port.
    Held(String),
    /// The system's own settings give it to this computer, so the two could never take turns.
    Own,
    /// It would go on this port.
    Free(String),
    /// No port is on its network.
    Nowhere,
}

pub fn place(nics: &[Nic], ip: Ipv4Addr) -> Place {
    for nic in nics {
        match nic.ipv4.iter().find(|(a, _)| *a == ip) {
            Some((_, ALONE)) => return Place::Held(nic.name.clone()),
            Some(_) => return Place::Own,
            None => {}
        }
    }
    let on = |(a, prefix): &(Ipv4Addr, u8)| (1..ALONE).contains(prefix) && bits(*a, *prefix) == bits(ip, *prefix);
    nics.iter().find(|n| n.ipv4.iter().any(on)).map_or(Place::Nowhere, |n| Place::Free(n.name.clone()))
}

/// This computer's ports, the ones that are loopback or a VPN left out. Blocks.
pub fn nics() -> Vec<Nic> {
    let named = |i: &netdev::Interface| if cfg!(windows) { i.friendly_name.clone().unwrap_or_else(|| i.name.clone()) } else { i.name.clone() };
    netdev::get_interfaces()
        .iter()
        .filter(|i| !i.is_loopback() && !i.is_tun())
        .map(|i| Nic { name: named(i), ipv4: i.ipv4.iter().map(|n| (n.addr(), n.prefix_len())).collect() })
        .collect()
}

/// The program and arguments that add the address to a port, or take it off.
pub fn command(os: &str, nic: &str, ip: Ipv4Addr, add: bool) -> Vec<String> {
    let ip = ip.to_string();
    let words: Vec<&str> = match (os, add) {
        ("macos", true) => vec!["/sbin/ifconfig", nic, "alias", &ip, "255.255.255.255"],
        ("macos", false) => vec!["/sbin/ifconfig", nic, "-alias", &ip],
        ("windows", true) => vec!["netsh", "interface", "ipv4", "add", "address", nic, &ip, "255.255.255.255"],
        ("windows", false) => vec!["netsh", "interface", "ipv4", "delete", "address", nic, &ip],
        (_, add) => {
            let one = format!("{ip}/{ALONE}");
            return [ip_program(), "addr", if add { "add" } else { "del" }, &one, "dev", nic].map(str::to_owned).to_vec();
        }
    };
    words.into_iter().map(str::to_owned).collect()
}

fn ip_program() -> &'static str {
    ["/usr/sbin/ip", "/sbin/ip", "/usr/bin/ip"].into_iter().find(|p| std::path::Path::new(p).exists()).unwrap_or("/usr/sbin/ip")
}

/// A port or user name that means itself, and nothing more, inside a sudo rule and a shell line.
fn plain(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && !name.starts_with('-') && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// The one command an administrator runs once so that Relay may move this address on this port, and nothing else.
pub fn permit(os: &str, user: &str, nic: &str, ip: Ipv4Addr) -> Option<String> {
    if os == "windows" || !plain(user) || !plain(nic) {
        return None;
    }
    let rules = [true, false].map(|add| command(os, nic, ip, add).join(" ")).join(", ");
    Some(format!(
        "f=$(mktemp) && echo '{user} ALL=(root) NOPASSWD: {rules}' > \"$f\" && sudo visudo -cf \"$f\" && sudo install -m 440 -o root \"$f\" /etc/sudoers.d/relay-spare; rm -f \"$f\""
    ))
}

fn run(words: &[String]) -> bool {
    let Some((program, args)) = words.split_first() else { return false };
    let done = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    done.is_ok_and(|s| s.success())
}

/// `words` as this user, then through `sudo` where that is allowed without a password.
fn run_allowed(words: &[String]) -> bool {
    if run(words) {
        return true;
    }
    cfg!(unix) && run(&[SUDO, "-n"].into_iter().map(str::to_owned).chain(words.iter().cloned()).collect::<Vec<_>>())
}

fn user() -> String {
    std::env::var("USER").or_else(|_| std::env::var("LOGNAME")).unwrap_or_default()
}

/// Whether this computer could take the address now. Blocks.
fn allowed(nic: &str, ip: Ipv4Addr) -> bool {
    #[cfg(unix)]
    {
        if rustix::process::geteuid().is_root() || net_admin() {
            return true;
        }
        let ask = [SUDO, "-n", "-l"].into_iter().map(str::to_owned).chain(command(std::env::consts::OS, nic, ip, true)).collect::<Vec<_>>();
        run(&ask)
    }
    #[cfg(not(unix))]
    {
        let _ = (nic, ip);
        // Answers only to an elevated program.
        run(&["net".to_owned(), "session".to_owned()])
    }
}

/// The service's leave to change addresses (`CAP_NET_ADMIN`, bit 12), which the programs it starts get too.
#[cfg(unix)]
fn net_admin() -> bool {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let held = status.lines().find_map(|l| l.strip_prefix("CapAmb:")).and_then(|v| u64::from_str_radix(v.trim(), 16).ok());
    held.is_some_and(|bits| bits & (1 << 12) != 0)
}

/// What stands in the way of this computer holding the address, and the command that clears it. Blocks.
pub fn check(ip: Ipv4Addr) -> (Option<String>, String) {
    let nic = match place(&nics(), ip) {
        Place::Held(_) => return (None, String::new()),
        Place::Own => return (Some(format!("{ip} is still this computer's own address. Give the computer another one in its network settings, so that {ip} can move.")), String::new()),
        Place::Nowhere => return (Some(format!("No network port here is on the same network as the shared address {ip}.")), String::new()),
        Place::Free(nic) => nic,
    };
    if allowed(&nic, ip) {
        return (None, String::new());
    }
    match permit(std::env::consts::OS, &user(), &nic, ip) {
        Some(command) => (Some(format!("Relay may not use the shared address {ip} here yet. Run the command below once on this computer.")), command),
        None => (Some(format!("Relay may not use the shared address {ip} here. Start Relay as an administrator.")), String::new()),
    }
}

/// Hold the address, and tell the network where it is now. Blocks.
pub fn take(ip: Ipv4Addr) -> Result<(), String> {
    match place(&nics(), ip) {
        Place::Held(_) => return Ok(()),
        Place::Free(nic) => {
            if !run_allowed(&command(std::env::consts::OS, &nic, ip, true)) {
                return Err(check(ip).0.unwrap_or_else(|| format!("The shared address {ip} could not be added to {nic}.")));
            }
        }
        Place::Own | Place::Nowhere => return Err(check(ip).0.unwrap_or_default()),
    }
    call_out(ip);
    Ok(())
}

/// Let go of the address if Relay holds it. One the system's own settings gave is never touched. Blocks.
pub fn release(ip: Ipv4Addr) {
    if let Place::Held(nic) = place(&nics(), ip) {
        if !run_allowed(&command(std::env::consts::OS, &nic, ip, false)) {
            tracing::error!("the shared address {ip} could not be taken off {nic}");
        }
    }
}

/// Everyone on the network remembers which computer an address was at, for minutes. A packet from the address to neighbours
/// this computer has not spoken to makes it ask for them by broadcast, and that question carries the address's new place.
pub fn call_out(ip: Ipv4Addr) {
    let Ok(sock) = UdpSocket::bind(SocketAddr::from((ip, 0))) else { return };
    let base = u32::from(ip) & 0xffff_ff00;
    for _ in 0..8 {
        let host = base | u32::from(rand::random::<u8>().clamp(1, 254));
        if host != u32::from(ip) {
            // The discard port: whoever is there throws it away.
            let _ = sock.send_to(&[0], SocketAddr::from((Ipv4Addr::from(host), 9)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nic(name: &str, ipv4: &[(&str, u8)]) -> Nic {
        Nic { name: name.into(), ipv4: ipv4.iter().map(|(a, p)| (a.parse().unwrap(), *p)).collect() }
    }

    #[test]
    fn the_address_goes_on_the_port_of_its_network_and_one_of_the_systems_own_is_left_alone() {
        let ip = read(" 192.168.1.10 ").unwrap();
        let ports = [nic("en1", &[("10.0.0.5", 8)]), nic("en0", &[("192.168.1.20", 24)])];
        assert_eq!(place(&ports, ip), Place::Free("en0".into()));
        assert_eq!(place(&[nic("en0", &[("192.168.1.20", 24), ("192.168.1.10", 32)])], ip), Place::Held("en0".into()));
        assert_eq!(place(&[nic("en0", &[("192.168.1.10", 24)])], ip), Place::Own);
        assert_eq!(place(&[nic("en0", &[("192.168.2.20", 24)]), nic("en5", &[])], ip), Place::Nowhere);
        for bad in ["", "127.0.0.1", "169.254.1.1", "0.0.0.0", "224.0.0.1", "255.255.255.255", "relay.local", "192.168.1.10/24"] {
            assert_eq!(read(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_permission_names_these_two_commands_only() {
        let ip = Ipv4Addr::new(192, 168, 1, 10);
        let line = permit("macos", "booth", "en0", ip).unwrap();
        assert!(line.contains("'booth ALL=(root) NOPASSWD: /sbin/ifconfig en0 alias 192.168.1.10 255.255.255.255, /sbin/ifconfig en0 -alias 192.168.1.10'"), "{line}");
        assert!(permit("linux", "booth", "eth0", ip).unwrap().contains("ip addr add 192.168.1.10/32 dev eth0, "));
        for (user, nic) in [("booth'; rm -rf /", "en0"), ("booth", "en0 up"), ("", "en0"), ("-u", "en0"), ("ALL", "")] {
            assert_eq!(permit("macos", user, nic, ip), None, "{user} {nic}");
        }
    }
}

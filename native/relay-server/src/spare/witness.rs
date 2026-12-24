//! Whether this computer is still on the network, asked of something that is neither computer: the router, and any address the
//! operator added. Any answer will do, "nothing listens there" included. With no router and nothing added (two computers and a
//! switch on their own), the link light of the port towards the other computer stands in.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use tokio::net::TcpStream;

/// How long a question may take.
const ASK: Duration = Duration::from_millis(900);
/// What a router usually answers or refuses at.
const PORTS: [u16; 3] = [53, 80, 443];
/// How long the router's address is used before it is looked up again.
const LOOK: Duration = Duration::from_secs(30);
pub const MAX: usize = 4;

/// An address the operator added: `192.168.1.1`, or `192.168.1.5:80`.
pub fn read(text: &str) -> Option<(IpAddr, Option<u16>)> {
    let text = text.trim();
    text.parse::<SocketAddr>().map(|a| (a.ip(), Some(a.port()))).or_else(|_| text.parse::<IpAddr>().map(|ip| (ip, None))).ok()
}

#[derive(Default)]
pub struct Witness {
    router: Option<Ipv4Addr>,
    looked: Option<Instant>,
}

async fn connects(ip: IpAddr, port: u16) -> bool {
    match tokio::time::timeout(ASK, TcpStream::connect((ip, port))).await {
        Ok(Ok(_)) => true,
        Ok(Err(e)) => matches!(e.kind(), std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::ConnectionReset),
        Err(_) => false,
    }
}

/// The system's own `ping`, for a router that drops every connection.
async fn pings(ip: IpAddr) -> bool {
    let ip = ip.to_string();
    let asked = tokio::task::spawn_blocking(move || {
        let args: [&str; 5] = if cfg!(windows) {
            ["-n", "1", "-w", "900", &ip]
        } else if cfg!(target_os = "macos") {
            ["-c", "1", "-t", "1", &ip]
        } else {
            ["-c", "1", "-W", "1", &ip]
        };
        let program = if cfg!(target_os = "macos") { "/sbin/ping" } else { "ping" };
        std::process::Command::new(program).args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status()
    });
    asked.await.is_ok_and(|done| done.is_ok_and(|s| s.success()))
}

async fn answers(ip: IpAddr, port: Option<u16>) -> bool {
    let ports: &[u16] = match &port {
        Some(p) => std::slice::from_ref(p),
        None => &PORTS,
    };
    let mut asked = tokio::task::JoinSet::new();
    for p in ports.iter().copied() {
        asked.spawn(connects(ip, p));
    }
    if port.is_none() {
        asked.spawn(pings(ip));
    }
    while let Some(said) = asked.join_next().await {
        if said.unwrap_or(false) {
            return true;
        }
    }
    false
}

/// Whether the port towards `peers` has a link. Blocks.
fn linked(peers: &[IpAddr]) -> bool {
    if peers.iter().any(IpAddr::is_loopback) {
        return true;
    }
    netdev::get_interfaces().iter().any(|i| {
        !i.is_loopback() && i.is_up() && i.is_running() && peers.iter().any(|p| matches!(p, IpAddr::V4(p) if i.ipv4.iter().any(|n| n.contains(p))))
    })
}

impl Witness {
    /// Whether anything answers now. `peers` is where the other computer is reached.
    pub async fn ask(&mut self, added: &[(IpAddr, Option<u16>)], peers: &[IpAddr]) -> bool {
        if self.looked.is_none_or(|at| at.elapsed() >= LOOK) {
            self.looked = Some(Instant::now());
            let found = tokio::task::spawn_blocking(|| netdev::get_default_gateway().ok().and_then(|g| g.ipv4.first().copied()));
            // One that is gone because the cable is out goes on being asked, and does not answer.
            if let Some(ip) = found.await.ok().flatten() {
                self.router = Some(ip);
            }
        }
        let mut asked = tokio::task::JoinSet::new();
        for (ip, port) in added.iter().take(MAX).copied().chain(self.router.map(|ip| (IpAddr::V4(ip), None))) {
            // The other computer cannot vouch for itself.
            if port.is_some() || !peers.contains(&ip) {
                asked.spawn(answers(ip, port));
            }
        }
        if asked.is_empty() {
            let peers = peers.to_vec();
            return tokio::task::spawn_blocking(move || linked(&peers)).await.unwrap_or(false);
        }
        while let Some(said) = asked.join_next().await {
            if said.unwrap_or(false) {
                return true;
            }
        }
        false
    }
}

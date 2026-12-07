//! Sockets that really leave through the network port a traffic class is routed to (`app/netsock.py`, #345), for modules.
//!
//! Binding a socket to a port's address picks only the source address: the route table still picks the interface by
//! destination, so traffic for another network could leave by the default port anyway. A routed socket is therefore also
//! pinned to the interface: SO_BINDTODEVICE on Linux, IP_BOUND_IF on macOS, IP_UNICAST_IF on Windows. A class with no route,
//! or one that fell back to the default network, gets an ordinary socket, exactly as before routes existed.
//!
//! Linux kernels before 5.7 refuse the pin without CAP_NET_RAW; the socket then keeps the source address only, which is
//! right whenever the device is on that port's own network. Every error is a fixed sentence (`RouteError`), never the OS's
//! text, because it reaches the admin page.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use relay_core::future::BoxFuture;
use relay_core::{Config, RouteError, Router, UdpOptions};
use serde_json::Value;
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use tokio::net::{TcpSocket, TcpStream, UdpSocket};

use crate::netinfo::{self, Port};
use crate::netroute::{self, Policy, Resolved};

/// The router `relay-server` gives modules (`Host::with_net`): reads the saved routes on every call, so a route changed on
/// the Network page applies to the next connection.
pub struct RoutedNet {
    config: Arc<Config>,
    /// Classes a module declared, id -> (label, default policy), beside core's. Filled once the modules are registered.
    classes: std::sync::OnceLock<BTreeMap<String, (String, Policy)>>,
}

impl RoutedNet {
    pub fn new(config: Arc<Config>, module_classes: BTreeMap<String, (String, Policy)>) -> Self {
        let classes = std::sync::OnceLock::new();
        if !module_classes.is_empty() {
            let _ = classes.set(module_classes);
        }
        Self { config, classes }
    }

    /// The registered modules' classes: the router is made before the registry, so they arrive after.
    pub fn set_classes(&self, module_classes: BTreeMap<String, (String, Policy)>) {
        let _ = self.classes.set(module_classes);
    }

    fn resolve(&self, class: &str) -> (Resolved, Option<Port>) {
        let network = self.config.get("network").unwrap_or(Value::Null);
        let ports = netinfo::interfaces();
        let (label, policy) = match self.classes.get().and_then(|c| c.get(class)) {
            Some((l, p)) => (l.clone(), *p),
            None => match netroute::core_classes().get(class) {
                Some((l, p)) => ((*l).to_owned(), *p),
                None => (class.to_owned(), Policy::Fallback),
            },
        };
        let r = netroute::resolve(class, &label, policy, &network, &ports);
        let port = r.port_id.as_ref().and_then(|id| ports.into_iter().find(|p| &p.id == id));
        (r, port)
    }
}

fn name_of(r: &Resolved, port: Option<&Port>) -> String {
    match port {
        Some(p) if !p.friendly_name.is_empty() => p.friendly_name.clone(),
        Some(p) => p.name.clone(),
        None => r.port_id.clone().map_or_else(|| "the chosen network port".to_owned(), |_| "the chosen network port".to_owned()),
    }
}

fn require(r: &Resolved) -> Result<(), RouteError> {
    if r.available {
        Ok(())
    } else if r.reason.is_empty() {
        Err(RouteError::new("The chosen network port cannot be used right now."))
    } else {
        Err(RouteError::new(r.reason.clone()))
    }
}

/// A route that needs a pinned socket: routed to a port that is there, not fallen back.
fn pinned(r: &Resolved) -> bool {
    r.routed() && !r.fallback && r.address.is_some()
}

/// The OS's index for an interface name, which macOS and Windows pin by.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn index_of(name: &str) -> Option<u32> {
    netdev::get_interfaces().into_iter().find(|i| i.name == name).map(|i| i.index).filter(|i| *i != 0)
}

/// Pin `sock` to the route's interface before it connects or binds. `Ok(false)` for an unrouted class or a refused pin.
fn pin(sock: &Socket, r: &Resolved, port: Option<&Port>) -> Result<bool, RouteError> {
    if !pinned(r) {
        return Ok(false);
    }
    let Some(port) = port else { return Ok(false) };
    let could_not = || RouteError::new(format!("Relay could not send through {}.", name_of(r, Some(port))));
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        match sock.bind_device(Some(port.name.as_bytes())) {
            Ok(()) => return Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                tracing::warn!("Could not pin traffic to {} without CAP_NET_RAW; sending from its address only", port.name);
                return Ok(false);
            }
            Err(_) => return Err(could_not()),
        }
    }
    #[cfg(target_os = "macos")]
    {
        let Some(index) = index_of(&port.name).and_then(std::num::NonZeroU32::new) else {
            return Err(RouteError::new(format!("Relay could not find {} to send through.", name_of(r, Some(port)))));
        };
        return sock.bind_device_by_index_v4(Some(index)).map(|()| true).map_err(|_| could_not());
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{setsockopt, IPPROTO_IP, IP_UNICAST_IF};
        let Some(index) = index_of(&port.name) else {
            return Err(RouteError::new(format!("Relay could not find {} to send through.", name_of(r, Some(port)))));
        };
        // IP_UNICAST_IF takes the index in network byte order.
        let value = index.to_be();
        // SAFETY: `sock` is open for this call, and the option is the 4 bytes of `value`, which outlives it.
        let rc = unsafe {
            setsockopt(sock.as_raw_socket() as usize, IPPROTO_IP, IP_UNICAST_IF, std::ptr::from_ref(&value).cast::<u8>(), 4)
        };
        return if rc == 0 { Ok(true) } else { Err(could_not()) };
    }
    #[allow(unreachable_code, reason = "the Windows branch above returns, so this is reached only on other systems")]
    {
        let _ = (sock, could_not, port);
        Ok(false)
    }
}

/// Windows reports an ICMP "port unreachable" as an error on the next receive; turn that off for every UDP socket.
#[cfg(windows)]
fn no_connreset(sock: &Socket) {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{WSAIoctl, SIO_UDP_CONNRESET};
    let off: u32 = 0;
    let mut returned: u32 = 0;
    // SAFETY: `sock` is open for this call; `off` and `returned` outlive it, and no overlapped I/O is used.
    unsafe {
        WSAIoctl(
            sock.as_raw_socket() as usize,
            SIO_UDP_CONNRESET,
            std::ptr::from_ref(&off).cast(),
            4,
            std::ptr::null_mut(),
            0,
            &raw mut returned,
            std::ptr::null_mut(),
            None,
        );
    }
}

#[cfg(not(windows))]
fn no_connreset(_sock: &Socket) {}

impl Router for RoutedNet {
    fn routed_address(&self, class: &str) -> Option<IpAddr> {
        let (r, _) = self.resolve(class);
        if r.routed() && !r.fallback && r.available { r.address.as_deref()?.parse().ok() } else { None }
    }

    fn lan_address(&self) -> Option<IpAddr> {
        netinfo::lan_ips(&netinfo::interfaces()).first()?.parse().ok()
    }

    fn problem(&self, class: &str) -> String {
        let (r, _) = self.resolve(class);
        let wrong = r.routed() && ((r.policy == Policy::Strict && !r.available) || r.fallback);
        if wrong { r.reason } else { String::new() }
    }

    fn connect_tcp<'a>(
        &'a self,
        class: &'a str,
        host: &'a str,
        port: u16,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<TcpStream, RouteError>> {
        Box::pin(async move {
            let (r, p) = self.resolve(class);
            let addr = relay_core::net::resolve_v4(host, port).await?;
            // Traffic to this computer never leaves a network port, so it is neither refused for a port that is down nor pinned to one
            // (a socket bound to the LAN address cannot reach 127.0.0.1): a module's own media server is reached this way.
            let local = addr.ip().is_loopback();
            if !local {
                require(&r)?;
            }
            let refused = || RouteError::new(format!("The connection through {} could not be made.", name_of(&r, p.as_ref())));
            let sock = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP)).map_err(|_| refused())?;
            if pinned(&r) && !local {
                pin(&sock, &r, p.as_ref())?;
                let local: Ipv4Addr = r.address.as_deref().and_then(|a| a.parse().ok()).ok_or_else(refused)?;
                sock.bind(&SockAddr::from(SocketAddr::new(IpAddr::V4(local), 0))).map_err(|_| refused())?;
            }
            sock.set_nonblocking(true).map_err(|_| refused())?;
            let std: std::net::TcpStream = sock.into();
            let tcp = TcpSocket::from_std_stream(std);
            match tokio::time::timeout(timeout, tcp.connect(addr)).await {
                Ok(Ok(s)) => Ok(s),
                _ => Err(refused()),
            }
        })
    }

    fn udp(&self, class: &str, o: &UdpOptions) -> Result<UdpSocket, RouteError> {
        let (r, p) = self.resolve(class);
        require(&r)?;
        let name = name_of(&r, p.as_ref());
        let in_use = || RouteError::new(format!("UDP port {} on {name} is already in use or cannot be opened.", o.port));
        let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).map_err(|_| in_use())?;
        no_connreset(&sock);
        if o.reuse {
            let _ = sock.set_reuse_address(true);
            #[cfg(all(unix, not(target_os = "solaris"), not(target_os = "illumos")))]
            let _ = sock.set_reuse_port(true);
        }
        if o.broadcast {
            sock.set_broadcast(true).map_err(|_| in_use())?;
        }
        if o.recv_buffer > 0 {
            let _ = sock.set_recv_buffer_size(o.recv_buffer);
        }
        // An unrouted UDP socket is always bound (an unbound one has no address on Windows).
        let local = if pinned(&r) {
            pin(&sock, &r, p.as_ref())?;
            r.address.as_deref().and_then(|a| a.parse().ok()).ok_or_else(in_use)?
        } else {
            match o.host {
                Some(IpAddr::V4(a)) => a,
                _ => Ipv4Addr::UNSPECIFIED,
            }
        };
        // A group is bound by its own address (a socket bound to the port's unicast address never sees a group's packets on Linux or macOS); Windows cannot
        // bind a group, so there the interface's address receives what was joined on it.
        let bound = match o.group {
            Some(group) if !cfg!(windows) => group,
            _ => local,
        };
        sock.bind(&SockAddr::from(SocketAddr::new(IpAddr::V4(bound), o.port))).map_err(|_| in_use())?;
        if let Some(group) = o.group {
            sock.join_multicast_v4(&group, &local).map_err(|_| RouteError::new(format!("UDP port {} for {group} on {name} is already in use or cannot be opened.", o.port)))?;
        }
        sock.set_nonblocking(true).map_err(|_| in_use())?;
        UdpSocket::from_std(sock.into()).map_err(|_| in_use())
    }
}

/// What the Network page's warnings say about how well a routed class can be steered: reverse-path filtering and a shared subnet.
pub fn notes(r: &Resolved, ports: &[Port]) -> Vec<String> {
    if !pinned(r) {
        return Vec::new();
    }
    let Some(at) = ports.iter().position(|p| Some(&p.id) == r.port_id.as_ref()) else { return Vec::new() };
    let port = &ports[at];
    let mut out = Vec::new();
    if cfg!(target_os = "linux") && rp_filter(&port.name) == Some(1) {
        out.push(format!("Strict reverse-path filtering on {0} can drop replies that arrive on another port. Set net.ipv4.conf.{0}.rp_filter=2 if replies go missing.", port.name));
    }
    let called = |p: &Port| if p.friendly_name.is_empty() { p.name.clone() } else { p.friendly_name.clone() };
    for (a, b, network) in netroute::overlapping(ports) {
        let other = match (a == at, b == at) {
            (true, _) => b,
            (_, true) => a,
            _ => continue,
        };
        out.push(format!("{} and {} are both on {network}: this computer cannot reliably choose between them. Put them on different networks.", called(port), called(&ports[other])));
    }
    out
}

/// Linux reverse-path filtering for an interface: the larger of its own and "all".
fn rp_filter(name: &str) -> Option<u8> {
    ["all", name].iter().filter_map(|which| std::fs::read_to_string(format!("/proc/sys/net/ipv4/conf/{which}/rp_filter")).ok()?.trim().parse().ok()).max()
}

/// The Test button (#347): where a class's traffic would leave from now, without sending anything. A pinned UDP socket
/// connected to an address on the port's own network (or a documentation address for an unrouted class) makes the OS choose its
/// route and source address.
pub async fn probe(net: &relay_core::Net, r: &Resolved, ports: &[Port]) -> serde_json::Value {
    let answer = |ok: bool, detail: String, source: Option<String>, was_pinned: bool, notes: Vec<String>| {
        serde_json::json!({"ok": ok, "detail": detail, "source": source, "pinned": was_pinned, "notes": notes})
    };
    if !r.available {
        let why = if r.reason.is_empty() { "The chosen network port cannot be used right now.".to_owned() } else { r.reason.clone() };
        return answer(false, why, None, false, Vec::new());
    }
    let port = ports.iter().find(|p| Some(&p.id) == r.port_id.as_ref());
    let called = if pinned(r) {
        port.map_or_else(|| "the chosen network port".to_owned(), |p| if p.friendly_name.is_empty() { p.name.clone() } else { p.friendly_name.clone() })
    } else {
        "the system's default network".to_owned()
    };
    let target = port
        .filter(|_| pinned(r))
        .and_then(|p| neighbour(p.ipv4.first()?, r.address.as_deref()?))
        .unwrap_or_else(|| "192.0.2.1".to_owned()); // TEST-NET-1: any routed destination makes the OS pick the default route
    let Ok(sock) = net.udp(&r.traffic, &UdpOptions::default()) else {
        return answer(false, format!("Relay could not open a socket on {called} at {}.", r.address.as_deref().unwrap_or("")), None, false, Vec::new());
    };
    let source = match sock.connect((target.as_str(), 9)).await {
        Ok(()) => sock.local_addr().map(|a| a.ip().to_string()),
        Err(e) => Err(e),
    };
    let Ok(source) = source else { return answer(false, format!("This computer has no route out through {called}."), None, false, notes(r, ports)) };
    let expected = r.address.clone().filter(|_| pinned(r));
    let ok = expected.as_ref().is_none_or(|e| *e == source);
    let detail = match &expected {
        Some(e) if !ok => format!("Left from {source}, not {e}: the OS sent it another way."),
        _ => format!("Leaves from {source} on {called}."),
    };
    answer(ok, detail, Some(source), pinned(r), notes(r, ports))
}

/// An address next to ours on the port's network, for the probe.
fn neighbour(cidr: &str, own: &str) -> Option<String> {
    let (addr, bits) = cidr.split_once('/')?;
    let addr: Ipv4Addr = addr.parse().ok()?;
    let bits: u32 = bits.parse().ok().filter(|b| *b < 31)?;
    let network = u32::from(addr) & u32::MAX.checked_shl(32 - bits).unwrap_or(0);
    [1, 2].iter().map(|n| Ipv4Addr::from(network + n).to_string()).find(|h| h != own)
}

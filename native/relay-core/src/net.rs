//! Outbound network traffic for modules (#662): a module never opens its own socket. It asks `Host::net()` for a TCP
//! connection or a UDP socket **for a traffic class**, and the server's router sends it out the network port the operator
//! assigned that class (`app/netsock.py`, #345). The sockets are tokio's; the routing is built around them.
//!
//! Core defines the interface and a plain, unrouted fallback (what the tests use); `relay-server` supplies the real router,
//! which reads the saved routes and pins each socket to its port's interface. `tests/test_rust_modules.py` fails a module
//! source that names `tokio::net` or `std::net` sockets directly.

use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::{TcpStream, UdpSocket};

use crate::future::BoxFuture;
use crate::http::Pool;

/// A routed socket could not be made. `message` is a fixed sentence fit for the admin page, never the OS's error text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteError {
    pub message: String,
}

impl RouteError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }
}

impl fmt::Display for RouteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RouteError {}

impl From<RouteError> for io::Error {
    fn from(e: RouteError) -> Self {
        io::Error::other(e)
    }
}

/// How to open a UDP socket.
#[derive(Clone, Debug, Default)]
pub struct UdpOptions {
    /// The local port; 0 lets the OS choose.
    pub port: u16,
    /// A local address to bind when the class is not routed (a receiver names one). A routed class binds its port's address.
    pub host: Option<IpAddr>,
    pub broadcast: bool,
    pub reuse: bool,
    /// The receive buffer to ask for, in bytes; 0 leaves the system's (REAPER's refresh is a burst of about 3,000 messages). The router applies it; the
    /// unrouted fallback keeps the system's.
    pub recv_buffer: usize,
    /// A multicast group to receive (`netsock.multicast_socket`): the socket joins it on the class's network port (or on `host`, or the system's choice when
    /// neither is set) and hears what is sent to it on `port`. Not bound to a unicast address, which on Linux and macOS never sees a group's packets.
    pub group: Option<Ipv4Addr>,
}

pub trait Router: Send + Sync + 'static {
    /// Connect to `host:port` (a name or an address) through the class's network port, giving up after `timeout`.
    fn connect_tcp<'a>(
        &'a self,
        class: &'a str,
        host: &'a str,
        port: u16,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<TcpStream, RouteError>>;

    /// A UDP socket bound and pinned for the class.
    fn udp(&self, class: &str, options: &UdpOptions) -> Result<UdpSocket, RouteError>;

    /// The address of the network port the class is routed to, when it is routed, available and not fallen back: for a program
    /// that opens its own connections and can only be told a source address (cloudflared's `--edge-bind-address`).
    fn routed_address(&self, _class: &str) -> Option<IpAddr> {
        None
    }

    /// This computer's first LAN address, for a program that must advertise one to phones (LiveKit's `node_ip`).
    fn lan_address(&self) -> Option<IpAddr> {
        None
    }

    /// A sentence while the class is routed to a network port it cannot use (strict and missing, or fallen back to the default network),
    /// else empty (`netroute.health_problem`).
    fn problem(&self, _class: &str) -> String {
        String::new()
    }
}

/// What a module holds: cheap to clone, the same router everywhere.
#[derive(Clone)]
pub struct Net(Arc<dyn Router>, Arc<Pool>);

impl Net {
    pub fn new(router: Arc<dyn Router>) -> Self {
        Self(router, Arc::default())
    }

    /// Drop the kept HTTP connections, so the next call connects again the way the network is now.
    pub fn flush(&self) {
        self.1.flush();
    }

    pub(crate) fn pool(&self) -> &Pool {
        &self.1
    }

    /// No routing: every class follows the system's default network. The default for `Host::new`, and what tests use.
    pub fn unrouted() -> Self {
        Self::new(Arc::new(Unrouted))
    }

    pub async fn connect_tcp(&self, class: &str, host: &str, port: u16, timeout: Duration) -> Result<TcpStream, RouteError> {
        self.0.connect_tcp(class, host, port, timeout).await
    }

    pub fn udp(&self, class: &str, options: &UdpOptions) -> Result<UdpSocket, RouteError> {
        self.0.udp(class, options)
    }

    /// See [`Router::routed_address`].
    pub fn routed_address(&self, class: &str) -> Option<IpAddr> {
        self.0.routed_address(class)
    }

    /// See [`Router::lan_address`].
    pub fn lan_address(&self) -> Option<IpAddr> {
        self.0.lan_address()
    }

    /// See [`Router::problem`].
    pub fn problem(&self, class: &str) -> String {
        self.0.problem(class)
    }
}

/// Have the OS probe a quiet connection and fail it after about half a minute of no answer, so a peer that lost power or its cable
/// is noticed even when this side only listens. Best effort: a system that refuses leaves the connection as it was.
pub fn keep_alive(stream: &TcpStream) {
    let probes = socket2::TcpKeepalive::new().with_time(Duration::from_secs(10)).with_interval(Duration::from_secs(5));
    #[cfg(not(windows))]
    let probes = probes.with_retries(3);
    let _ = socket2::SockRef::from(stream).set_tcp_keepalive(&probes);
}

/// The IPv4 address a name resolves to first (Relay's networks are IPv4), or a fixed sentence.
pub async fn resolve_v4(host: &str, port: u16) -> Result<SocketAddr, RouteError> {
    let found = tokio::net::lookup_host((host, port)).await.map_err(|_| RouteError::new("The address could not be found."))?;
    found.into_iter().find(SocketAddr::is_ipv4).ok_or_else(|| RouteError::new("The address could not be found."))
}

/// Every address a name resolves to, for a module that must see all of them before it connects to any (signage_web's check that a
/// saved address is a public one). Modules open no socket of their own, so the lookup lives here.
pub async fn resolve_all(host: &str, port: u16) -> Result<Vec<std::net::IpAddr>, RouteError> {
    let found = tokio::net::lookup_host((host, port)).await.map_err(|_| RouteError::new("The address could not be found."))?;
    Ok(found.map(|a| a.ip()).collect())
}

struct Unrouted;

impl Router for Unrouted {
    fn connect_tcp<'a>(
        &'a self,
        _class: &'a str,
        host: &'a str,
        port: u16,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<TcpStream, RouteError>> {
        Box::pin(async move {
            let addr = resolve_v4(host, port).await?;
            match tokio::time::timeout(timeout, TcpStream::connect(addr)).await {
                Ok(Ok(s)) => Ok(s),
                _ => Err(RouteError::new("The connection could not be made.")),
            }
        })
    }

    fn udp(&self, _class: &str, o: &UdpOptions) -> Result<UdpSocket, RouteError> {
        let local = o.host.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        let addr = match o.group {
            Some(group) if !cfg!(windows) => SocketAddr::new(IpAddr::V4(group), o.port),
            _ => SocketAddr::new(local, o.port),
        };
        let in_use = || RouteError::new(format!("UDP port {} is already in use or cannot be opened.", o.port));
        let sock = Socket::new(Domain::for_address(addr), Type::DGRAM, Some(Protocol::UDP)).map_err(|_| in_use())?;
        // As the server's router does, so a listener can be opened again before its old socket has closed.
        if o.reuse {
            let _ = sock.set_reuse_address(true);
            #[cfg(all(unix, not(target_os = "solaris"), not(target_os = "illumos")))]
            let _ = sock.set_reuse_port(true);
        }
        sock.bind(&addr.into()).map_err(|_| in_use())?;
        let std = std::net::UdpSocket::from(sock);
        if o.broadcast {
            let _ = std.set_broadcast(true);
        }
        if let Some(group) = o.group {
            let iface = match local {
                IpAddr::V4(a) => a,
                IpAddr::V6(_) => Ipv4Addr::UNSPECIFIED,
            };
            std.join_multicast_v4(&group, &iface).map_err(|_| RouteError::new(format!("UDP port {} for {group} is already in use or cannot be opened.", o.port)))?;
        }
        std.set_nonblocking(true).map_err(|_| RouteError::new("The socket could not be set up."))?;
        UdpSocket::from_std(std).map_err(|_| RouteError::new("The socket could not be set up."))
    }
}

//! The port the link between the two computers answers on, and which of this computer's networks it is open to.
//!
//! The link is traffic of its own ("spare" on the Network page). Kept to one network port, a fault on that port alone would look
//! to each computer like the other one stopping, with both still in reach of the witness. So a link that goes quiet is opened on
//! every port again, well before the spare would take over.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{lock, peer, state, Spare, FACTS, LOOK};
use crate::listen;
use crate::netroute::{self, Policy};

/// The kind of traffic, as `netroute` lists it.
pub const TRAFFIC: &str = "spare";
pub const EVERYWHERE: &str = "0.0.0.0";

/// The other one silent this long, and the link is opened everywhere: under `rules::LOST`, so nothing has been decided yet.
pub const QUIET: Duration = Duration::from_secs(2);
/// How long it stays open everywhere once the other one is heard again, and at most, when the chosen port keeps failing.
pub const FIRST: Duration = Duration::from_secs(60);
pub const LONGEST: Duration = Duration::from_secs(3600);

/// The address the link keeps to, or `None` for every port: no port is chosen, or the chosen one is not there.
pub fn route(network: &serde_json::Value, ports: &[crate::netinfo::Port]) -> Option<String> {
    let label = netroute::core_classes().get(TRAFFIC).map_or(TRAFFIC, |c| c.0);
    let found = netroute::resolve(TRAFFIC, label, Policy::Fallback, network, ports);
    found.address.filter(|_| found.port_id.is_some() && found.available && !found.fallback)
}

/// Whether the link keeps to its port now.
#[derive(Debug, Default)]
pub struct Keeping {
    wide: bool,
    until: Option<Instant>,
    hold: Duration,
    narrowed: Option<Instant>,
}

impl Keeping {
    /// The addresses to listen on. `silent` is how long nothing was heard of the other one.
    pub fn hosts(&mut self, route: Option<&str>, silent: Duration, now: Instant) -> Vec<String> {
        let everywhere = || vec![EVERYWHERE.to_owned()];
        let Some(route) = route else {
            *self = Self::default();
            return everywhere();
        };
        if silent >= QUIET {
            if !self.wide {
                let again = self.narrowed.is_some_and(|at| now.saturating_duration_since(at) < FIRST);
                self.hold = if again { self.hold.saturating_mul(2).clamp(FIRST, LONGEST) } else { FIRST };
                self.wide = true;
            }
            self.until = now.checked_add(self.hold);
        } else if self.wide && self.until.is_none_or(|until| now >= until) {
            self.wide = false;
            self.narrowed = Some(now);
        }
        if self.wide {
            everywhere()
        } else if route == listen::LOOPBACK {
            vec![route.to_owned()]
        } else {
            vec![route.to_owned(), listen::LOOPBACK.to_owned()]
        }
    }
}

/// The link's sockets on `saved`, else on the usual port, else on any. The first host decides the port.
pub fn open(hosts: &[String], saved: u16) -> Result<(Vec<std::net::TcpListener>, u16), String> {
    let Some((first, others)) = hosts.split_first() else { return Err("there is no address to open it on".to_owned()) };
    let ports = [saved, state::PORT, 0];
    let mut last = String::new();
    for port in ports.into_iter().skip(usize::from(saved == 0)) {
        match listen::bind(first, port).and_then(|l| l.local_addr().map(|a| (l, a.port()))) {
            Ok((listener, port)) => {
                let mut all = vec![listener];
                for host in others {
                    match listen::bind(host, port) {
                        Ok(l) => all.push(l),
                        Err(e) => tracing::warn!("the link to the other Relay is not open on {host}: {}", listen::why(&e)),
                    }
                }
                return Ok((all, port));
            }
            Err(e) => listen::why(&e).clone_into(&mut last),
        }
    }
    Err(last)
}

impl Spare {
    fn link_hosts(&self, keeping: &mut Keeping) -> Vec<String> {
        let route = lock(&self.inner).mine.route.clone();
        keeping.hosts(route.as_deref(), self.silent(), Instant::now())
    }

    /// Serve the link where it belongs, and move it when that changes. Runs until its task ends, and closes its sockets with it.
    pub(super) async fn serve_link(self: Arc<Self>) {
        let mut keeping = Keeping::default();
        loop {
            let hosts = self.link_hosts(&mut keeping);
            match self.sockets(&hosts).await {
                Ok(sockets) => {
                    let serving = futures_util::future::join_all(sockets.into_iter().map(|l| peer::serve(Arc::clone(&self), l)));
                    let moved = async {
                        while self.link_hosts(&mut keeping) == hosts {
                            tokio::time::sleep(LOOK).await;
                        }
                    };
                    tokio::select! {
                        // Ends by itself only without a certificate.
                        _ = serving => {}
                        () = moved => continue,
                    }
                }
                // The other one still answers this one's beats, which is enough for both to know.
                Err(e) => tracing::error!("the link to the other Relay could not be opened: {e}"),
            }
            tokio::time::sleep(FACTS).await;
        }
    }

    /// The link's sockets: the one pairing opened, else new ones on the saved port.
    async fn sockets(self: &Arc<Self>, hosts: &[String]) -> Result<Vec<tokio::net::TcpListener>, String> {
        // One opened everywhere is closed first when the link keeps to a port.
        let kept = lock(&self.bound).take().filter(|_| hosts.first().is_some_and(|h| h == EVERYWHERE));
        let saved = lock(&self.inner).saved.as_ref().map_or(0, |s| s.port);
        let (sockets, port) = match kept {
            Some(l) => {
                let port = l.local_addr().map_err(|e| e.to_string())?.port();
                (vec![l], port)
            }
            None => open(hosts, saved)?,
        };
        if port != saved {
            if let Some(s) = lock(&self.inner).saved.as_mut() {
                s.port = port;
            }
            self.persist_soon().await;
        }
        sockets.into_iter().map(|l| tokio::net::TcpListener::from_std(l).map_err(|e| e.to_string())).collect()
    }
}

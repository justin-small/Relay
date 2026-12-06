//! Connection caps (#691): how many connections one address may hold, and how many all addresses together hold. A permit is taken
//! when a socket is accepted (before any TLS handshake) and given back when the connection ends, however it ends.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Conns {
    total: AtomicUsize,
    peers: Mutex<HashMap<IpAddr, usize>>,
}

pub struct Permit {
    conns: Arc<Conns>,
    ip: IpAddr,
}

impl Conns {
    /// A permit, or `None` when this address or the server as a whole is at its cap.
    pub fn admit(self: &Arc<Self>, ip: IpAddr, per_peer: usize, total: usize) -> Option<Permit> {
        let mut peers = self.peers.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.total.load(Ordering::Relaxed) >= total || peers.get(&ip).copied().unwrap_or(0) >= per_peer {
            return None;
        }
        *peers.entry(ip).or_insert(0) += 1;
        self.total.fetch_add(1, Ordering::Relaxed);
        Some(Permit { conns: Arc::clone(self), ip })
    }

    pub fn open(&self) -> usize {
        self.total.load(Ordering::Relaxed)
    }

    pub fn open_for(&self, ip: IpAddr) -> usize {
        self.peers.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&ip).copied().unwrap_or(0)
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut peers = self.conns.peers.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(n) = peers.get_mut(&self.ip) {
            *n -= 1;
            if *n == 0 {
                peers.remove(&self.ip);
            }
        }
        self.conns.total.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permits_are_capped_per_peer_and_in_total_and_come_back_on_drop() {
        let conns = Arc::new(Conns::default());
        let (a, b): (IpAddr, IpAddr) = ("10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap());
        let p1 = conns.admit(a, 2, 3).unwrap();
        let _p2 = conns.admit(a, 2, 3).unwrap();
        assert!(conns.admit(a, 2, 3).is_none(), "per-peer cap");
        let _p3 = conns.admit(b, 2, 3).unwrap();
        assert!(conns.admit(b, 2, 3).is_none(), "total cap");
        drop(p1);
        assert_eq!(conns.open_for(a), 1);
        assert!(conns.admit(b, 2, 3).is_some());
    }
}

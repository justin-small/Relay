//! A fixed port in front of a fake that listens on a random one, with a switch that makes the device unreachable.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::broadcast;

pub struct Link {
    /// The port Relay is told to use.
    pub port: u16,
    online: AtomicBool,
    cut: broadcast::Sender<()>,
    /// Connections (TCP) or datagrams (UDP) let through: whether anything is talking to this fake.
    heard: AtomicU64,
}

impl Link {
    fn new(port: u16) -> Arc<Self> {
        Arc::new(Self { port, online: AtomicBool::new(true), cut: broadcast::channel(4).0, heard: AtomicU64::new(0) })
    }

    pub fn heard(&self) -> u64 {
        self.heard.load(Ordering::SeqCst)
    }

    pub fn online(&self) -> bool {
        self.online.load(Ordering::SeqCst)
    }

    /// Offline drops every connection, and nothing gets through until it is online again.
    pub fn set_online(&self, on: bool) {
        self.online.store(on, Ordering::SeqCst);
        if !on {
            let _ = self.cut.send(());
        }
    }

    /// Listen on `port` (0: any) and pass each connection to `target` on loopback.
    pub async fn tcp(port: u16, target: u16) -> Result<Arc<Self>, String> {
        let listener = TcpListener::bind(("127.0.0.1", port)).await.map_err(|e| format!("TCP port {port} is not free: {e}"))?;
        let link = Self::new(listener.local_addr().map_err(|e| e.to_string())?.port());
        let me = Arc::clone(&link);
        tokio::spawn(async move {
            while let Ok((mut near, _)) = listener.accept().await {
                if !me.online() {
                    continue;
                }
                me.heard.fetch_add(1, Ordering::SeqCst);
                let mut cut = me.cut.subscribe();
                tokio::spawn(async move {
                    let Ok(mut far) = TcpStream::connect(("127.0.0.1", target)).await else { return };
                    tokio::select! {
                        _ = copy_bidirectional(&mut near, &mut far) => {}
                        _ = cut.recv() => {}
                    }
                });
            }
        });
        Ok(link)
    }

    /// `port`, or any other when this computer refuses it: Windows keeps blocks of high ports for its virtual networks, and no
    /// program holds those, so nothing can be closed to free one.
    pub async fn tcp_near(port: u16, target: u16) -> Result<Arc<Self>, String> {
        match Self::tcp(port, target).await {
            Ok(link) => Ok(link),
            Err(_) => Self::tcp(0, target).await,
        }
    }

    /// A fake that only answers datagrams, on `port` itself. Nothing is kept per sender: an SNMP manager asks from a new
    /// port every time, which would leave `udp` with a socket for each poll.
    pub async fn answering(port: u16, answer: impl Fn(&[u8]) -> Option<Vec<u8>> + Send + 'static) -> Result<Arc<Self>, String> {
        let sock = UdpSocket::bind(("127.0.0.1", port)).await.map_err(|e| format!("UDP port {port} is not free: {e}"))?;
        let link = Self::new(sock.local_addr().map_err(|e| e.to_string())?.port());
        let me = Arc::clone(&link);
        tokio::spawn(async move {
            let mut buf = vec![0u8; 65536];
            loop {
                let Ok((n, from)) = sock.recv_from(&mut buf).await else { continue };
                if !me.online() {
                    continue;
                }
                me.heard.fetch_add(1, Ordering::SeqCst);
                let out = buf.get(..n).and_then(&answer);
                if let Some(out) = out {
                    let _ = sock.send_to(&out, from).await;
                }
            }
        });
        Ok(link)
    }

    /// The same for datagrams: each sender gets its own socket to the fake, so answers and pushes find their way back.
    pub async fn udp(port: u16, target: u16) -> Result<Arc<Self>, String> {
        let near = Arc::new(UdpSocket::bind(("127.0.0.1", port)).await.map_err(|e| format!("UDP port {port} is not free: {e}"))?);
        let link = Self::new(near.local_addr().map_err(|e| e.to_string())?.port());
        let me = Arc::clone(&link);
        tokio::spawn(async move {
            let peers: Mutex<HashMap<SocketAddr, Arc<UdpSocket>>> = Mutex::default();
            let mut buf = vec![0u8; 65536];
            loop {
                let Ok((n, from)) = near.recv_from(&mut buf).await else { continue };
                if !me.online() {
                    continue;
                }
                let known = peers.lock().unwrap_or_else(PoisonError::into_inner).get(&from).cloned();
                let far = if let Some(far) = known { far } else {
                    let Ok(far) = UdpSocket::bind("127.0.0.1:0").await else { continue };
                    if far.connect(("127.0.0.1", target)).await.is_err() {
                        continue;
                    }
                    let far = Arc::new(far);
                    peers.lock().unwrap_or_else(PoisonError::into_inner).insert(from, Arc::clone(&far));
                    let (back, near, me) = (Arc::clone(&far), Arc::clone(&near), Arc::clone(&me));
                    tokio::spawn(async move {
                        let mut buf = vec![0u8; 65536];
                        loop {
                            let Ok(n) = back.recv(&mut buf).await else { continue };
                            if me.online() {
                                let _ = near.send_to(&buf[..n], from).await;
                            }
                        }
                    });
                    far
                };
                me.heard.fetch_add(1, Ordering::SeqCst);
                let _ = far.send(&buf[..n]).await;
            }
        });
        Ok(link)
    }
}

//! The RTSP library dials for itself, and a module must not: it dials this one-use loopback address instead, and the bytes go on through
//! `Host::net()`, so camera traffic leaves by the port the operator chose. RTSP runs interleaved over that one TCP connection.

use std::time::Duration;

use relay_core::net::{Net, RouteError};
use tokio::io::copy_bidirectional;
use tokio::net::TcpListener; // allow-socket: loopback only, the far side goes through Host::net()
use tokio::task::JoinHandle;

pub const TRAFFIC: &str = "cameras";
const CONNECT: Duration = Duration::from_secs(5);

/// Aborted on drop, which closes both sides.
pub struct Forward {
    pub port: u16,
    task: JoinHandle<()>,
}

impl Drop for Forward {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub async fn open(net: &Net, host: &str, port: u16) -> Result<Forward, RouteError> {
    let mut far = net.connect_tcp(TRAFFIC, host, port, CONNECT).await?;
    let failed = || RouteError::new("The connection could not be made.");
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|_| failed())?;
    let local = listener.local_addr().map_err(|_| failed())?.port();
    let task = tokio::spawn(async move {
        let Ok(Ok((mut near, _))) = tokio::time::timeout(CONNECT, listener.accept()).await else { return };
        drop(listener);
        let _ = copy_bidirectional(&mut near, &mut far).await;
    });
    Ok(Forward { port: local, task })
}

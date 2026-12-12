#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! A desk that sends what cannot be its protocol is cut off, not stored.

mod common;

use std::time::Duration;

use common::rig::{desk, rig};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[tokio::test]
async fn a_yamaha_line_with_no_end_drops_the_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let r = rig(json!({"desks": [desk("a", "A", "cl5", port)]}));
    r.start().await;
    let (mut sock, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await.unwrap().unwrap();
    // More than any RCP line, with no newline. The write may fail part way, once Relay hangs up.
    let _ = sock.write_all(&vec![b'x'; 200_000]).await;
    let closed = async {
        let mut buf = [0u8; 4096];
        while matches!(sock.read(&mut buf).await, Ok(n) if n > 0) {}
    };
    tokio::time::timeout(Duration::from_secs(5), closed).await.expect("Relay hung up");
    relay_core::Module::stop(&*r.module).await;
}

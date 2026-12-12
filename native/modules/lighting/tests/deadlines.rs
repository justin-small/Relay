#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! A controller that talks on and on without answering is given up on after one deadline.

mod fake;

use std::time::Duration;

use relay_core::Net;
use relay_module_lighting::backend::{self, Program};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

#[tokio::test]
async fn a_chatty_lighting_controller_cannot_hold_a_request_open() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        sock.write_all(b"HELLO\r\n").await.unwrap();
        // Faster than the per-line timeout, and never the list that was asked for.
        while sock.write_all(b"FADER_CHANGE|0|0\r\n").await.is_ok() {
            tokio::time::sleep(Duration::from_millis(10)).await; // allow-sleep: the chatty controller's own pace
        }
    });
    let program = Program { id: "main".into(), host: "127.0.0.1".into(), port, password: "p".into(), ..Program::default() };
    let controller = (backend::kind("thelightingcontroller").unwrap().open)(program, Net::unrouted(), fake::quick());
    let got = tokio::time::timeout(Duration::from_secs(5), controller.test()).await.expect("one deadline for the reply");
    assert_eq!(got["ok"], false);
}

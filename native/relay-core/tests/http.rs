//! The shared HTTP client against a real socket: connections are kept and dropped when they should be, and a call is bounded.

#![allow(clippy::unwrap_used, reason = "a test fails by panicking")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use relay_core::http::{HttpError, Method, Request, Response};
use relay_core::Net;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

struct Server {
    base: String,
    accepted: Arc<AtomicUsize>,
    /// One message each time the client hangs up a connection.
    hung_up: mpsc::UnboundedReceiver<()>,
}

/// The request's path, or `None` when the client hung up. No request here has a body.
async fn read_path(s: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if s.read(&mut byte).await.ok()? == 0 {
            return None;
        }
        head.push(byte[0]);
    }
    String::from_utf8(head).ok()?.split(' ').nth(1).map(str::to_owned)
}

async fn serve(mut s: TcpStream, hung_up: mpsc::UnboundedSender<()>) {
    while let Some(path) = read_path(&mut s).await {
        let reply: &[u8] = match path.as_str() {
            "/big" => b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n0123456789",
            "/stall" => b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n01",
            "/silent" => b"",
            _ => b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
        };
        if s.write_all(reply).await.is_err() || path == "/then-close" {
            return;
        }
    }
    let _ = hung_up.send(());
}

async fn server() -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let accepted = Arc::new(AtomicUsize::new(0));
    let (tx, hung_up) = mpsc::unbounded_channel();
    let count = Arc::clone(&accepted);
    tokio::spawn(async move {
        while let Ok((s, _)) = listener.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(serve(s, tx.clone()));
        }
    });
    Server { base, accepted, hung_up }
}

fn get(server: &Server, path: &str, timeout: Duration, limit: usize) -> Request {
    Request::new(Method::GET, &format!("{}{path}", server.base), timeout, limit).unwrap()
}

const AMPLE: Duration = Duration::from_secs(5);
const SHORT: Duration = Duration::from_millis(300);

async fn ok(net: &Net, class: &str, request: Request) -> Response {
    net.fetch(class, request).await.expect("an answer")
}

async fn closed(server: &mut Server) {
    tokio::time::timeout(AMPLE, server.hung_up.recv()).await.expect("the client hangs up").unwrap();
}

#[tokio::test]
async fn a_connection_is_kept_for_the_next_call_of_the_same_class() {
    let s = server().await;
    let net = Net::unrouted();
    for _ in 0..3 {
        assert_eq!(&ok(&net, "a", get(&s, "/", AMPLE, 64)).await.body[..], b"ok");
    }
    assert_eq!(s.accepted.load(Ordering::SeqCst), 1);
    // Another class may be routed out another port, so it has its own.
    ok(&net.clone(), "b", get(&s, "/", AMPLE, 64)).await;
    assert_eq!(s.accepted.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_flush_hangs_up_the_kept_connections() {
    let mut s = server().await;
    let net = Net::unrouted();
    ok(&net, "a", get(&s, "/", AMPLE, 64)).await;
    net.flush();
    closed(&mut s).await;
    ok(&net, "a", get(&s, "/", AMPLE, 64)).await;
    assert_eq!(s.accepted.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_one_shot_call_keeps_nothing() {
    let s = server().await;
    let net = Net::unrouted();
    ok(&net, "a", get(&s, "/", AMPLE, 64).one_shot()).await;
    ok(&net, "a", get(&s, "/", AMPLE, 64)).await;
    assert_eq!(s.accepted.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_connection_the_server_closed_is_replaced() {
    let s = server().await;
    let net = Net::unrouted();
    ok(&net, "a", get(&s, "/then-close", AMPLE, 64).replayable()).await;
    ok(&net, "a", get(&s, "/", AMPLE, 64).replayable()).await;
    assert_eq!(s.accepted.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_reply_over_the_cap_is_refused_or_cut_as_asked_and_not_kept() {
    let s = server().await;
    let net = Net::unrouted();
    assert_eq!(net.fetch("a", get(&s, "/big", AMPLE, 4)).await.unwrap_err(), HttpError::TooLarge);
    assert_eq!(&ok(&net, "a", get(&s, "/big", AMPLE, 4).truncate()).await.body[..], b"0123");
    ok(&net, "a", get(&s, "/", AMPLE, 64)).await;
    assert_eq!(s.accepted.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_body_that_stalls_times_out_and_the_connection_is_hung_up() {
    let mut s = server().await;
    let net = Net::unrouted();
    assert_eq!(net.fetch("a", get(&s, "/stall", SHORT, 64)).await.unwrap_err(), HttpError::Timeout);
    closed(&mut s).await;
}

#[tokio::test]
async fn a_call_given_up_on_leaves_no_connection_behind() {
    let mut s = server().await;
    let net = Net::unrouted();
    let call = net.fetch("a", get(&s, "/silent", AMPLE, 64));
    assert!(tokio::time::timeout(SHORT, call).await.is_err());
    closed(&mut s).await;
}

#[tokio::test]
async fn an_open_body_is_bounded_by_its_idle_time_and_dropping_it_hangs_up() {
    let mut s = server().await;
    let net = Net::unrouted();
    let mut reply = net.open("a", get(&s, "/stall", AMPLE, 64)).await.unwrap();
    assert_eq!(reply.body.chunk_within(AMPLE).await.unwrap().as_deref(), Some(&b"01"[..]));
    assert_eq!(reply.body.chunk_within(SHORT).await.unwrap_err(), HttpError::Timeout);
    drop(reply);
    closed(&mut s).await;
}

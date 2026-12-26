//! Server hardening (#691), driven the way a hostile client would: each bad request is sent to a running listener over a real socket
//! and must be refused, and the refusal must show in the log. Nothing here sleeps to wait for the server: a reply, a closed
//! socket or the log's own change signal is the event. (The one sleep shows that something does *not* happen, and says so.)

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse};
use axum::routing::{get, post};
use axum::Router;
use relay_server::gate::Kind;
use relay_server::harden::{Class, Hardening, Limits, Rate, Why};
use relay_server::netroute::Policy;
use relay_server::serve::{Net, Server, Spec};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Notify;

/// Longest the tests wait for an event that must happen; a hang fails instead of stalling CI.
const PATIENCE: Duration = Duration::from_secs(5);

const PAGE: &str = "<html><head><script>window.a = 1;</script><script src=\"/x.js\"></script></head><body>hi</body></html>";

fn routes(release: Arc<Notify>) -> Router {
    Router::new()
        .route("/hello", get(|| async { "hello" }))
        .route("/page", get(|| async { Html(PAGE) }))
        .route("/framed", get(|| async { ([("x-relay-framed-by", "own-ports")], Html(PAGE)) }))
        .route("/shows-sites", get(|| async { ([("x-relay-frames", "any")], Html(PAGE)) }))
        .route("/echo", post(echo))
        .route("/up/file", post(echo))
        .route("/admin/login", post(|| async { "no" }))
        .route("/needs-auth", get(|| async { (StatusCode::UNAUTHORIZED, "sign in") }))
        .route("/ws", get(|ws: WebSocketUpgrade| async move { ws.on_upgrade(|_| async {}) }))
        .route(
            "/hold",
            get(move || {
                let release = Arc::clone(&release);
                async move {
                    release.notified().await;
                    "released"
                }
            }),
        )
}

/// Reads the whole body and says how long it was, or why it could not be read.
async fn echo(req: Request) -> impl IntoResponse {
    match axum::body::to_bytes(req.into_body(), usize::MAX).await {
        Ok(b) => (StatusCode::OK, format!("got {}", b.len())),
        Err(e) => (StatusCode::BAD_REQUEST, format!("not read: {e}")),
    }
}

fn spec(kind: Kind) -> Spec {
    Spec {
        key: "test".to_owned(),
        what: "test listener".to_owned(),
        traffic: None,
        traffic_label: "test".to_owned(),
        policy: Policy::Fallback,
        configured: "127.0.0.1".to_owned(),
        port: 0,
        secure: false,
        kind,
    }
}

struct Running {
    server: Server,
    hard: Arc<Hardening>,
    addr: SocketAddr,
    release: Arc<Notify>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.server.close();
    }
}

fn limits() -> Limits {
    Limits { upload_prefixes: vec!["/up".to_owned()], ..Limits::default() }
}

async fn start_with(limits: Limits, kind: Kind) -> Running {
    let hard = Hardening::new(limits);
    let release = Arc::new(Notify::new());
    let server = Server::new(routes(Arc::clone(&release))).with_hardening(Arc::clone(&hard));
    let net = Net { network: json!({}), ports: Vec::new() };
    server.open(spec(kind), &net).expect("opens");
    let port = server.groups()[0].port;
    Running { server, hard, addr: SocketAddr::new("127.0.0.1".parse().expect("ip"), port), release }
}

async fn start(limits: Limits) -> Running {
    start_with(limits, Kind::Viewer).await
}

struct Reply {
    status: u16,
    head: String,
    body: String,
}

impl Reply {
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
        })
    }
}

fn parse(raw: &[u8]) -> Reply {
    let text = String::from_utf8_lossy(raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    Reply { status, head: head.to_owned(), body: body.to_owned() }
}

/// Send `request` and read until the server closes the socket.
async fn raw(addr: SocketAddr, request: &[u8]) -> Reply {
    let mut sock = TcpStream::connect(addr).await.expect("connects");
    sock.write_all(request).await.expect("writes");
    let mut out = Vec::new();
    let _ = tokio::time::timeout(PATIENCE, sock.read_to_end(&mut out)).await.expect("the server answers and closes");
    parse(&out)
}

fn request(method: &str, path: &str, headers: &[(&str, &str)], body: &[u8], addr: SocketAddr) -> Vec<u8> {
    let mut head = format!("{method} {path} HTTP/1.1\r\n");
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        head += &format!("Host: {addr}\r\n");
    }
    for (k, v) in headers {
        head += &format!("{k}: {v}\r\n");
    }
    if !body.is_empty() && !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("transfer-encoding") || k.eq_ignore_ascii_case("content-length")) {
        head += &format!("Content-Length: {}\r\n", body.len());
    }
    head += "Connection: close\r\n\r\n";
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    out
}

async fn send(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Reply {
    raw(addr, &request(method, path, headers, body, addr)).await
}

/// Wait until the log has counted at least `n` refusals.
async fn refused(r: &Running, n: u64) {
    let mut seen = r.hard.rejections.watch();
    tokio::time::timeout(PATIENCE, seen.wait_for(|total| *total >= n)).await.expect("the refusal is logged").expect("the log is open");
}

// ------------------------------------------------------------------------------------------------ request body size

#[tokio::test]
async fn a_body_over_the_cap_is_refused_before_it_is_read() {
    let r = start(Limits { body_bytes: 100, ..limits() }).await;
    let ok = send(r.addr, "POST", "/echo", &[], &[b'a'; 100]).await;
    assert_eq!((ok.status, ok.body.as_str()), (200, "got 100"));
    let big = send(r.addr, "POST", "/echo", &[], &[b'a'; 101]).await;
    assert_eq!(big.status, 413);
    assert_eq!(r.hard.rejections.count(Why::TooLarge), 1);
}

#[tokio::test]
async fn a_chunked_body_has_no_length_to_check_so_it_is_cut_on_the_stream() {
    let r = start(Limits { body_bytes: 100, ..limits() }).await;
    let body = format!("{:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n", 60, "a".repeat(60), 60, "b".repeat(60));
    let reply = send(r.addr, "POST", "/echo", &[("Transfer-Encoding", "chunked")], body.as_bytes()).await;
    assert_eq!(reply.status, 413, "the route never saw the whole body, and the client is told why: {}", reply.body);
    assert_eq!(r.hard.rejections.count(Why::TooLarge), 1);
}

#[tokio::test]
async fn a_route_that_takes_files_has_its_own_larger_cap() {
    let r = start(Limits { body_bytes: 100, upload_bytes: 10_000, ..limits() }).await;
    let file = send(r.addr, "POST", "/up/file", &[], &[b'a'; 5000]).await;
    assert_eq!((file.status, file.body.as_str()), (200, "got 5000"));
    assert_eq!(send(r.addr, "POST", "/up/file", &[], &[b'a'; 10_001]).await.status, 413);
    assert_eq!(send(r.addr, "POST", "/echo", &[], &[b'a'; 5000]).await.status, 413, "the same body to an ordinary route");
}

#[test]
fn panel_images_may_be_uploaded_with_the_shipped_limits() {
    let shipped = Limits::default();
    for path in ["/api/admin/panels/firmware", "/api/admin/panels/flash"] {
        assert!(shipped.body_cap(path) >= 8 << 20, "{path}: a panel image is about 2 MiB");
    }
}

#[tokio::test]
async fn an_encoded_path_does_not_dodge_the_upload_class() {
    let r = start(Limits { body_bytes: 100, upload_bytes: 10_000, ..limits() }).await;
    // `/%75p/file` is `/up/file` once decoded; the cap follows the decoded path, and so does the route.
    let reply = send(r.addr, "POST", "/%75p/file", &[], &[b'a'; 5000]).await;
    assert!(reply.status == 200 || reply.status == 404, "{}", reply.status);
}

// ------------------------------------------------------------------------------------------------ timeouts

#[tokio::test]
async fn a_slow_header_is_dropped_and_logged() {
    let r = start(Limits { header_timeout: Duration::from_millis(300), ..limits() }).await;
    let mut sock = TcpStream::connect(r.addr).await.expect("connects");
    // The request line and half a header, then silence (slowloris).
    sock.write_all(format!("GET /hello HTTP/1.1\r\nHost: {}\r\nX-A: b", r.addr).as_bytes()).await.expect("writes");
    let mut out = Vec::new();
    tokio::time::timeout(PATIENCE, sock.read_to_end(&mut out)).await.expect("the server gives up on it").ok();
    refused(&r, 1).await;
    assert_eq!(r.hard.rejections.count(Why::SlowHeader), 1);
}

#[tokio::test]
async fn headers_over_the_cap_are_refused_and_logged() {
    let r = start(Limits { header_bytes: 8192, ..limits() }).await;
    let long = "a".repeat(20_000);
    let reply = send(r.addr, "GET", "/hello", &[("X-Long", &long)], &[]).await;
    assert_eq!(reply.status, 431);
    refused(&r, 1).await;
    assert_eq!(r.hard.rejections.count(Why::SlowHeader), 1);
}

#[tokio::test]
async fn a_body_that_stalls_is_cut_and_logged() {
    let r = start(Limits { body_timeout: Duration::from_millis(300), ..limits() }).await;
    let mut sock = TcpStream::connect(r.addr).await.expect("connects");
    // Promises 100 bytes, sends ten, then waits.
    sock.write_all(&request("POST", "/echo", &[("Content-Length", "100")], b"0123456789", r.addr)).await.expect("writes");
    let mut out = Vec::new();
    tokio::time::timeout(PATIENCE, sock.read_to_end(&mut out)).await.expect("the server answers").ok();
    let reply = parse(&out);
    assert_eq!(reply.status, 408, "{}", reply.body);
    assert_eq!(r.hard.rejections.count(Why::SlowBody), 1, "{}", reply.body);
}

#[tokio::test]
async fn a_long_lived_response_is_not_cut_by_the_header_timeout() {
    let r = start(Limits { header_timeout: Duration::from_millis(200), ..limits() }).await;
    let mut sock = TcpStream::connect(r.addr).await.expect("connects");
    sock.write_all(&request("GET", "/hold", &[], &[], r.addr)).await.expect("writes");
    // allow-sleep: shows that nothing cuts the connection while the route waits, well past the header timeout
    tokio::time::sleep(Duration::from_millis(700)).await;
    r.release.notify_one();
    let mut out = Vec::new();
    tokio::time::timeout(PATIENCE, sock.read_to_end(&mut out)).await.expect("answers").ok();
    let reply = parse(&out);
    assert_eq!((reply.status, reply.body.as_str()), (200, "released"));
    assert_eq!(r.hard.rejections.total(), 0);
}

// ------------------------------------------------------------------------------------------------ connection caps

#[tokio::test]
async fn the_server_does_not_hold_more_connections_than_its_total_cap() {
    // Every client here is this computer, which is not capped per address (a tunnel opens one per client it serves); the total still is.
    let r = start(Limits { conns_total: 2, ..limits() }).await;
    let _a = TcpStream::connect(r.addr).await.expect("connects");
    let _b = TcpStream::connect(r.addr).await.expect("connects");
    let mut third = TcpStream::connect(r.addr).await.expect("the socket opens, then the server closes it");
    let mut out = Vec::new();
    let closed = tokio::time::timeout(PATIENCE, third.read_to_end(&mut out)).await.expect("the server closes it");
    assert!(closed.is_ok() || closed.is_err());
    assert!(out.is_empty());
    refused(&r, 1).await;
    assert_eq!(r.hard.rejections.count(Why::TooManyConnections), 1);
}

#[tokio::test]
async fn a_connection_that_ends_gives_its_place_back() {
    let r = start(Limits { conns_total: 1, ..limits() }).await;
    let first = send(r.addr, "GET", "/hello", &[], &[]).await;
    assert_eq!(first.status, 200);
    // The first connection closed; the server frees its place as it ends, so a second one is served (retry once the count drops).
    let ip = r.addr.ip();
    tokio::time::timeout(PATIENCE, async {
        while r.hard.conns.open_for(ip) > 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the place comes back");
    assert_eq!(send(r.addr, "GET", "/hello", &[], &[]).await.status, 200);
}

// ------------------------------------------------------------------------------------------------ Host

#[tokio::test]
async fn a_request_for_a_name_relay_does_not_know_is_refused() {
    let r = start(limits()).await;
    r.hard.hosts.set(["relay.test".to_owned(), "192.168.1.20".to_owned()]);
    let rebinding = send(r.addr, "GET", "/hello", &[("Host", "evil.example:8080")], &[]).await;
    assert_eq!(rebinding.status, 421);
    assert_eq!(r.hard.rejections.count(Why::BadHost), 1);
    assert_eq!(send(r.addr, "GET", "/hello", &[("Host", "Relay.Test:8080")], &[]).await.status, 200, "a known name, in any case, with any port");
    assert_eq!(send(r.addr, "GET", "/hello", &[("Host", "192.168.1.20")], &[]).await.status, 200);
    assert_eq!(send(r.addr, "GET", "/hello", &[], &[]).await.status, 200, "loopback is always known");
}

#[tokio::test]
async fn a_name_the_operator_added_is_answered() {
    let r = start(Limits { allowed_hosts: vec!["relay.example.org".to_owned()], ..limits() }).await;
    r.hard.hosts.set(["relay.test".to_owned()]);
    assert_eq!(send(r.addr, "GET", "/hello", &[("Host", "relay.example.org")], &[]).await.status, 200);
    assert_eq!(send(r.addr, "GET", "/hello", &[("Host", "other.example.org")], &[]).await.status, 421);
}

#[tokio::test]
async fn an_old_client_with_no_host_may_pass_but_a_browser_page_cannot_name_itself_away() {
    let r = start(limits()).await;
    r.hard.hosts.set(["relay.test".to_owned()]);
    // HTTP/1.0 has no Host: no browser sends it, so it cannot be a rebinding page, and an old device may use it.
    assert_eq!(raw(r.addr, b"GET /hello HTTP/1.0\r\nConnection: close\r\n\r\n").await.status, 200);
    // HTTP/1.1 with an empty Host is a name nobody knows.
    assert_eq!(send(r.addr, "GET", "/hello", &[("Host", "")], &[]).await.status, 421);
}

#[tokio::test]
async fn a_client_behind_the_tunnel_is_counted_by_its_own_address_not_the_tunnels() {
    let r = start(Limits { default: Rate::new(2, 60), ..limits() }).await;
    // The peer here is loopback, as `cloudflared` is: the last X-Forwarded-For address is who is asking.
    for who in ["203.0.113.7", "203.0.113.8"] {
        for _ in 0..2 {
            assert_eq!(send(r.addr, "GET", "/hello", &[("X-Forwarded-For", who)], &[]).await.status, 200, "{who}");
        }
        assert_eq!(send(r.addr, "GET", "/hello", &[("X-Forwarded-For", who)], &[]).await.status, 429, "{who} is over its own allowance");
    }
    // What the client wrote before the address the proxy added does not give it a new allowance.
    assert_eq!(send(r.addr, "GET", "/hello", &[("X-Forwarded-For", "198.51.100.1, 203.0.113.7")], &[]).await.status, 429);
    // A header that is not an address is not believed: the peer itself (already spent by the lines above? no, a fresh key) is counted.
    assert_eq!(send(r.addr, "GET", "/hello", &[("X-Forwarded-For", "not an address")], &[]).await.status, 200);
}

// ------------------------------------------------------------------------------------------------ Origin

#[tokio::test]
async fn a_write_from_another_sites_page_is_refused() {
    let r = start(limits()).await;
    let host = r.addr.to_string();
    let attack = send(r.addr, "POST", "/echo", &[("Origin", "https://evil.example")], b"x").await;
    assert_eq!(attack.status, 403);
    assert_eq!(send(r.addr, "POST", "/echo", &[("Origin", "null")], b"x").await.status, 403, "a sandboxed page's origin");
    assert_eq!(r.hard.rejections.count(Why::BadOrigin), 2);
    assert_eq!(send(r.addr, "POST", "/echo", &[("Origin", &format!("http://{host}"))], b"x").await.status, 200, "the page's own origin");
    assert_eq!(send(r.addr, "POST", "/echo", &[], b"x").await.status, 200, "a client that is not a browser sends no Origin");
    assert_eq!(send(r.addr, "GET", "/hello", &[("Origin", "https://evil.example")], &[]).await.status, 200, "a read changes nothing");
}

#[tokio::test]
async fn a_websocket_from_another_sites_page_is_refused() {
    let r = start(limits()).await;
    let upgrade = |origin: &str| {
        let mut h = vec![("Upgrade", "websocket"), ("Connection", "Upgrade"), ("Sec-WebSocket-Version", "13"), ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")];
        if !origin.is_empty() {
            h.push(("Origin", origin));
        }
        h.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect::<Vec<_>>()
    };
    let go = |origin: String| {
        let headers = upgrade(&origin);
        let addr = r.addr;
        async move {
            let pairs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let mut sock = TcpStream::connect(addr).await.expect("connects");
            // `Connection: close` is not sent: a websocket asks to upgrade, and the server answers 101 and keeps the socket.
            let mut head = format!("GET /ws HTTP/1.1\r\nHost: {addr}\r\n");
            for (k, v) in pairs {
                head += &format!("{k}: {v}\r\n");
            }
            head += "\r\n";
            sock.write_all(head.as_bytes()).await.expect("writes");
            let mut buf = vec![0u8; 1024];
            let n = tokio::time::timeout(PATIENCE, sock.read(&mut buf)).await.expect("answers").expect("reads");
            parse(&buf[..n]).status
        }
    };
    assert_eq!(go("https://evil.example".to_owned()).await, 403);
    assert_eq!(r.hard.rejections.count(Why::BadOrigin), 1);
    assert_eq!(go(format!("http://{}", r.addr)).await, 101);
    assert_eq!(go(String::new()).await, 101, "a helper or a device sends no Origin");
}

// ------------------------------------------------------------------------------------------------ rate limits

#[tokio::test]
async fn a_burst_past_the_default_limit_is_refused_with_a_wait() {
    let r = start(Limits { default: Rate::new(5, 60), ..limits() }).await;
    for _ in 0..5 {
        assert_eq!(send(r.addr, "GET", "/hello", &[], &[]).await.status, 200);
    }
    let sixth = send(r.addr, "GET", "/hello", &[], &[]).await;
    assert_eq!(sixth.status, 429);
    assert!(sixth.header("retry-after").and_then(|v| v.parse::<u64>().ok()).is_some_and(|s| s >= 1), "{}", sixth.head);
    assert_eq!(r.hard.rejections.count(Why::RateLimited), 1);
}

#[tokio::test]
async fn sign_in_has_a_tighter_limit_than_other_routes() {
    // The panel's own path is refused on the viewer port, so the listener here is one that serves both.
    let r = start_with(Limits { login: Rate::new(3, 60), ..limits() }, Kind::Module(Arc::new(vec!["/admin/login".to_owned(), "/hello".to_owned()]))).await;
    for _ in 0..3 {
        assert_eq!(send(r.addr, "POST", "/admin/login", &[], b"u=a").await.status, 200);
    }
    assert_eq!(send(r.addr, "POST", "/admin/login", &[], b"u=a").await.status, 429);
    assert_eq!(send(r.addr, "GET", "/hello", &[], &[]).await.status, 200, "the rest of the site still answers");
}

#[tokio::test]
async fn refused_api_tokens_are_counted_and_then_turned_away() {
    let r = start(Limits { token: Rate::new(3, 60), ..limits() }).await;
    for _ in 0..3 {
        assert_eq!(send(r.addr, "GET", "/needs-auth", &[("Authorization", "Bearer wrong")], &[]).await.status, 401);
    }
    let blocked = send(r.addr, "GET", "/needs-auth", &[("Authorization", "Bearer wrong")], &[]).await;
    assert_eq!(blocked.status, 429, "a guesser is stopped without the route being asked");
    assert_eq!(send(r.addr, "GET", "/hello", &[], &[]).await.status, 200, "a request with no token is not held to the token limit");
}

#[tokio::test]
async fn the_limits_are_shared_by_every_listener() {
    let r = start(Limits { default: Rate::new(2, 60), ..limits() }).await;
    // A second listener on the same server, another port: an address does not get a new allowance by switching.
    let net = Net { network: json!({}), ports: Vec::new() };
    let mut other = spec(Kind::Viewer);
    other.key = "other".to_owned();
    r.server.open(other, &net).expect("opens");
    let port = r.server.groups().iter().find(|g| g.spec.key == "other").expect("listed").port;
    let other_addr = SocketAddr::new(r.addr.ip(), port);
    assert_eq!(send(r.addr, "GET", "/hello", &[], &[]).await.status, 200);
    assert_eq!(send(other_addr, "GET", "/hello", &[], &[]).await.status, 200);
    assert_eq!(send(other_addr, "GET", "/hello", &[], &[]).await.status, 429);
    assert_eq!(send(r.addr, "GET", "/hello", &[], &[]).await.status, 429);
}

#[tokio::test]
async fn limits_changed_while_running_apply_to_the_next_request() {
    let r = start(Limits { body_bytes: 1000, ..limits() }).await;
    assert_eq!(send(r.addr, "POST", "/echo", &[], &[b'a'; 500]).await.status, 200);
    r.hard.set_limits(Limits { body_bytes: 100, ..limits() });
    assert_eq!(send(r.addr, "POST", "/echo", &[], &[b'a'; 500]).await.status, 413);
}

// ------------------------------------------------------------------------------------------------ headers and the policy

#[tokio::test]
async fn every_port_sends_the_same_security_headers_even_on_a_refusal() {
    for kind in [Kind::Viewer, Kind::Module(Arc::new(vec!["/hello".to_owned()]))] {
        let r = start_with(limits(), kind).await;
        for path in ["/hello", "/nothing-here"] {
            let reply = send(r.addr, "GET", path, &[], &[]).await;
            assert_eq!(reply.header("x-content-type-options").as_deref(), Some("nosniff"), "{path}: {}", reply.head);
            // "no-referrer" would make a browser post forms with `Origin: null`, which the Origin check refuses.
        assert_eq!(reply.header("referrer-policy").as_deref(), Some("same-origin"), "{path}");
            assert_eq!(reply.header("x-frame-options").as_deref(), Some("SAMEORIGIN"), "{path}");
            assert!(reply.header("permissions-policy").is_some(), "{path}");
        }
    }
}

#[tokio::test]
async fn a_page_gets_a_policy_that_names_its_own_inline_script_and_no_other() {
    let r = start(limits()).await;
    let page = send(r.addr, "GET", "/page", &[], &[]).await;
    let policy = page.header("content-security-policy").expect("a page carries a policy");
    assert!(policy.contains("script-src 'self' 'sha256-"), "{policy}");
    assert!(!policy.contains("script-src 'self' 'unsafe-inline'"), "{policy}");
    assert!(policy.contains("frame-ancestors 'self'") && policy.contains("object-src 'none'"), "{policy}");
    assert!(page.body.contains("window.a = 1;"), "the page itself is unchanged");
    assert!(send(r.addr, "GET", "/hello", &[], &[]).await.header("content-security-policy").is_none(), "plain text has none");
}

#[tokio::test]
async fn a_page_for_relays_other_ports_may_be_framed_from_them_and_from_nowhere_else() {
    for (csp, count) in [(true, 1), (false, 0)] {
        let r = start(Limits { csp, ..limits() }).await;
        let page = send(r.addr, "GET", "/framed", &[], &[]).await;
        let policy = page.header("content-security-policy").expect("framing is always limited");
        assert!(policy.ends_with("frame-ancestors 'self' 127.0.0.1:*"), "{policy}");
        assert_eq!(policy.matches("script-src").count(), count, "{policy}");
        assert_eq!((page.header("x-frame-options"), page.header("x-relay-framed-by")), (None, None), "{}", page.head);
    }
    let panel = start_with(limits(), Kind::Panel).await;
    let page = send(panel.addr, "GET", "/framed", &[], &[]).await;
    assert_eq!(page.header("x-frame-options").as_deref(), Some("SAMEORIGIN"), "the panel stays closed");
    assert!(page.header("content-security-policy").expect("a policy").ends_with("frame-ancestors 'self'"));
}

#[tokio::test]
async fn a_page_that_shows_other_sites_may_also_check_that_it_reaches_them() {
    let r = start(limits()).await;
    let page = send(r.addr, "GET", "/shows-sites", &[], &[]).await;
    let policy = page.header("content-security-policy").expect("a policy");
    assert!(policy.contains("frame-src 'self' http: https:;") && policy.contains("connect-src 'self' http: https:;"), "{policy}");
    assert!(policy.contains("frame-ancestors 'self'") && page.header("x-relay-frames").is_none(), "{policy}");
}

#[tokio::test]
async fn the_policy_can_be_turned_off() {
    let r = start(Limits { csp: false, ..limits() }).await;
    assert!(send(r.addr, "GET", "/page", &[], &[]).await.header("content-security-policy").is_none());
}

#[tokio::test]
async fn a_body_is_still_streamed_whole_to_a_route_under_the_cap() {
    // The guard wraps the body; a route that reads it sees every byte.
    let r = start(limits()).await;
    let body = vec![b'z'; 300_000];
    let reply = send(r.addr, "POST", "/echo", &[], &body).await;
    assert_eq!((reply.status, reply.body.as_str()), (200, "got 300000"));
    let _ = Body::empty();
    assert_eq!(Class::ALL.len(), 6);
}

#[tokio::test]
async fn an_owners_session_gets_a_further_allowance_and_it_too_runs_out() {
    let r = start(Limits { default: Rate::new(2, 60), operator: Rate::new(3, 60), ..limits() }).await;
    r.hard.set_operators(Box::new(|headers| Box::pin(async move { headers.get("cookie").is_some_and(|c| c == "relay_admin=owner") })));
    let owner = [("Cookie", "relay_admin=owner")];
    for i in 0..5 {
        assert_ne!(send(r.addr, "GET", "/hello", &owner, b"").await.status, 429, "request {i}");
    }
    assert_eq!(send(r.addr, "GET", "/hello", &owner, b"").await.status, 429, "a flood is still stopped");
    assert_eq!(send(r.addr, "GET", "/hello", &[("Cookie", "relay_admin=other")], b"").await.status, 429, "anyone else has the ordinary one");
    assert_eq!(send(r.addr, "GET", "/hello", &[], b"").await.status, 429);
}

// --- what a person's browser gets (#832, #834, #835) ---

#[tokio::test]
async fn page_files_are_counted_apart_so_loading_the_panel_cannot_lock_it_out() {
    let r = start(Limits { default: Rate::new(3, 60), assets: Rate::new(100, 60), ..limits() }).await;
    for i in 0..100 {
        assert_ne!(send(r.addr, "GET", "/static/relay-ui.js", &[], b"").await.status, 429, "file {i}");
    }
    assert_eq!(send(r.addr, "GET", "/static/relay-ui.js", &[], b"").await.status, 429, "a flood of files is still stopped");
    for _ in 0..3 {
        assert_ne!(send(r.addr, "GET", "/hello", &[], b"").await.status, 429, "the files used none of the other allowance");
    }
    assert_eq!(send(r.addr, "GET", "/hello", &[], b"").await.status, 429);
}

#[tokio::test]
async fn a_write_under_static_counts_like_any_other_write() {
    let r = start(Limits { default: Rate::new(1, 60), ..limits() }).await;
    send(r.addr, "POST", "/static/x", &[], b"").await;
    assert_eq!(send(r.addr, "POST", "/static/x", &[], b"").await.status, 429);
}

#[tokio::test]
async fn a_browser_over_the_limit_gets_a_page_that_retries_and_a_script_gets_data() {
    let r = start(Limits { default: Rate::new(1, 60), ..limits() }).await;
    send(r.addr, "GET", "/hello", &[], b"").await;
    let page = send(r.addr, "GET", "/hello", &[("Sec-Fetch-Mode", "navigate")], b"").await;
    let wait = page.header("retry-after").expect("how long to wait");
    assert_eq!(page.status, 429);
    assert!(page.header("content-type").expect("a type").starts_with("text/html"));
    assert!(page.body.contains(&format!("http-equiv=\"refresh\" content=\"{wait}\"")), "{}", page.body);
    assert!(page.body.contains("Too many requests from this address") && !page.body.contains("src=") && !page.body.contains("<link"), "it needs nothing else: {}", page.body);
    assert!(page.header("content-security-policy").expect("a policy").contains("sha256-"), "and its countdown may run");
    let data = send(r.addr, "GET", "/hello", &[("Sec-Fetch-Mode", "cors"), ("Accept", "text/html")], b"").await;
    assert!(data.header("content-type").expect("a type").starts_with("application/json"));
}

#[tokio::test]
async fn a_browser_at_an_address_with_nothing_gets_a_page_linking_home() {
    let r = start(limits()).await;
    let page = send(r.addr, "GET", "/no-such-page", &[("Accept", "text/html,*/*")], b"").await;
    assert_eq!(page.status, 404);
    assert!(page.body.contains("Page not found") && page.body.contains("href=\"/\""), "{}", page.body);
    let data = send(r.addr, "GET", "/no-such-page", &[], b"").await;
    assert_eq!((data.status, data.body.as_str()), (404, r#"{"detail":"Not found"}"#));
}

/// Read one response (head and `Content-Length` bytes) from a connection that stays open.
async fn one_reply(sock: &mut TcpStream) -> Reply {
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let reply = parse(&out);
        let length = reply.header("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
        if out.windows(4).any(|w| w == b"\r\n\r\n") && reply.body.len() >= length {
            return reply;
        }
        let n = tokio::time::timeout(PATIENCE, sock.read(&mut buf)).await.expect("the server answers").expect("reads");
        assert!(n > 0, "the server closed a connection it should keep: {}", reply.head);
        out.extend_from_slice(&buf[..n]);
    }
}

#[tokio::test]
async fn an_answer_given_before_the_body_arrived_does_not_cost_the_connection() {
    // A client may send the head and the body in separate writes (httpx does). A 404, or a refusal, that answered on the head alone
    // left the body unread, and hyper closed the connection under a client about to use it again.
    let r = start(limits()).await;
    for (path, headers) in [("/nowhere", ""), ("/echo", "Origin: https://elsewhere.example\r\n"), ("/hello", "")] {
        let mut sock = TcpStream::connect(r.addr).await.expect("connects");
        let head = format!("POST {path} HTTP/1.1\r\nHost: {}\r\n{headers}Content-Length: 2\r\n\r\n", r.addr);
        sock.write_all(head.as_bytes()).await.expect("writes the head");
        let mut early = [0u8; 1];
        // allow-sleep: shows the server does not answer before the body is there
        let answered = tokio::time::timeout(Duration::from_millis(200), sock.peek(&mut early)).await;
        assert!(answered.is_err(), "{path}: answered before the body arrived");
        sock.write_all(b"{}").await.expect("writes the body");
        one_reply(&mut sock).await;
        sock.write_all(format!("GET /hello HTTP/1.1\r\nHost: {}\r\n\r\n", r.addr).as_bytes()).await.expect("the connection is still open");
        let again = one_reply(&mut sock).await;
        assert_eq!((again.status, again.body.as_str()), (200, "hello"), "{path}");
    }
}

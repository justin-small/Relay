//! The listeners: one group of sockets for the viewer pages, one for the HTTPS panel and one for each module port, each serving
//! the same routes behind its own port rules (`gate`). A group's sockets follow its traffic class's route (`netroute`), and
//! `rebind` moves them while Relay runs when that route's address changes (`rebind` in `app/serving.py`).
//!
//! New sockets are opened after the old ones close, because Linux will not bind a port's address while the same port is bound
//! to every address. If an address cannot be opened the listener keeps 127.0.0.1. A connection already open is never cut: it
//! belongs to its own task and ends when its client leaves.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use axum::body::Body;
use axum::http::header::{HeaderMap, HeaderValue, CONTENT_TYPE, COOKIE, HOST};
use axum::http::{Extensions, Request, StatusCode, Uri, Version};
use axum::middleware::from_fn_with_state;
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use serde_json::json;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto;
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt;
use tower_http::compression::predicate::{Predicate, SizeAbove};
use tower_http::compression::CompressionLayer;

use crate::gate::{gate, GateState, Kind, Prefixes};
use crate::harden::layer::{guard, GuardState};
use crate::harden::{Hardening, Limits, Why};
use crate::listen::{self, LOOPBACK};
use crate::netinfo::Port;
use crate::netroute::{self, Policy, Resolved};
use crate::openfiles;

/// A smaller answer than this is not worth the work of compressing it.
const COMPRESS_ABOVE: u16 = 1024;

/// Text the server writes: scripts, styles, drawings and JSON. A list of what is compressed, not of what is not, so an event stream, a
/// picture, a recording or a download added later goes out as written. Pages are left alone: they carry tokens beside echoed input.
fn compressible(_: StatusCode, _: Version, headers: &HeaderMap, _: &Extensions) -> bool {
    const TYPES: [&str; 7] = ["application/json", "application/javascript", "application/manifest+json", "image/svg+xml", "text/css", "text/javascript", "text/plain"];
    let kind = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).and_then(|v| v.split(';').next()).unwrap_or("");
    TYPES.iter().any(|t| kind.trim().eq_ignore_ascii_case(t))
}

/// How long a client may take to finish the TLS handshake.
const HANDSHAKE: Duration = Duration::from_secs(10);

/// Set on every request by the listener: who connected, to which port, and whether over TLS.
#[derive(Clone, Copy, Debug)]
pub struct Conn {
    pub peer: SocketAddr,
    pub local_port: u16,
    pub secure: bool,
}

/// Streams one HTTP/2 connection may have open at once: every tab of a browser shares it, each holding a few for live updates.
const STREAMS: u32 = 200;

/// How often a quiet HTTP/2 connection is asked whether its client is still there.
const PING: Duration = Duration::from_secs(30);

/// Give an HTTP/2 request the shape routes read: the address in `Host` (HTTP/2 puts it in the URL), a URL of path and query,
/// and one `Cookie` header (a browser may send each cookie on its own).
fn as_http1(req: &mut Request<Body>) {
    if let Some(authority) = req.uri().authority().and_then(|a| HeaderValue::from_str(a.as_str()).ok()) {
        req.headers_mut().insert(HOST, authority);
    }
    if let Some(path) = req.uri().path_and_query().cloned() {
        *req.uri_mut() = Uri::from(path);
    }
    let cookies: Vec<&[u8]> = req.headers().get_all(COOKIE).iter().map(HeaderValue::as_bytes).collect();
    if cookies.len() > 1 {
        if let Ok(one) = HeaderValue::from_bytes(&cookies.join(&b"; "[..])) {
            req.headers_mut().insert(COOKIE, one);
        }
    }
}

/// What answers a path nothing serves.
pub fn nothing_here() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({"detail": "Not found"}))).into_response()
}

/// What the machine's network looks like right now: the saved routes and the ports.
#[derive(Clone, Debug)]
pub struct Net {
    /// config.json's `"network"` value.
    pub network: serde_json::Value,
    pub ports: Vec<Port>,
}

/// What a listener is, before any socket is open.
#[derive(Clone, Debug)]
pub struct Spec {
    /// `"viewers"`, `"panel"`, `"<module id>.<listener name>"`.
    pub key: String,
    /// What to call it in a sentence: "viewer pages", "operator panel", "Signage (screens)".
    pub what: String,
    /// The traffic class that places its sockets; `None` binds the configured host (tests).
    pub traffic: Option<String>,
    pub traffic_label: String,
    pub policy: Policy,
    /// The host it binds when the class has no route.
    pub configured: String,
    /// The port asked for; 80 and 443 fall back to 8080 and 8443.
    pub port: u16,
    pub secure: bool,
    pub kind: Kind,
}

impl Spec {
    fn resolved(&self, net: &Net) -> Option<Resolved> {
        let class = self.traffic.as_deref()?;
        Some(netroute::resolve(class, &self.traffic_label, self.policy, &net.network, &net.ports))
    }

    fn plan(&self, net: &Net, port: u16) -> listen::Plan {
        let resolved = self.resolved(net);
        listen::plan(resolved.as_ref(), self.traffic.as_deref() == Some("crew") && self.secure, &self.configured, port)
    }
}

/// A listener as the app and the admin page see it.
#[derive(Clone, Debug)]
pub struct GroupInfo {
    pub spec: Spec,
    /// The port really bound.
    pub port: u16,
    pub hosts: Vec<String>,
    pub notes: Vec<String>,
}

struct Group {
    spec: Spec,
    port: u16,
    tasks: BTreeMap<String, JoinHandle<()>>,
    /// What the route plan says now; replaced at every look.
    notes: Vec<String>,
    /// What opening the sockets said (a port that fell back), which stays true until Relay restarts.
    opened: Vec<String>,
}

/// A listener's key and the hosts it is to move to.
type Move = (String, Vec<String>);

pub struct Server {
    routes: Router,
    prefixes: Arc<RwLock<Prefixes>>,
    tls: Mutex<Option<Arc<rustls::ServerConfig>>>,
    groups: Mutex<Vec<Group>>,
    hard: Arc<Hardening>,
    accepting: OnceLock<Option<Acceptor>>,
    outside: OnceLock<Arc<crate::outside::Door>>,
}

/// A runtime on a thread of its own that only accepts. macOS holds at most 128 connections waiting to be accepted whatever
/// `listen` asks for, and resets the rest; an accept loop that waits its turn among the connections' tasks falls behind.
struct Acceptor {
    handle: Handle,
    /// Dropping it ends the thread, and with it the accept loops.
    _stop: oneshot::Sender<()>,
}

impl Acceptor {
    fn start() -> Option<Self> {
        let (ready, started) = std::sync::mpsc::channel();
        let (stop, stopped) = oneshot::channel::<()>();
        // Built on its own thread: a runtime may not be dropped inside another one, which a failure here would otherwise do.
        std::thread::Builder::new()
            .name("relay-accept".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_io().enable_time().build() else { return };
                if ready.send(rt.handle().clone()).is_ok() {
                    let _ = rt.block_on(stopped);
                }
            })
            .ok()?;
        Some(Self { handle: started.recv().ok()?, _stop: stop })
    }
}

impl Server {
    /// `routes` are the routes served; anything else is a 404.
    pub fn new(routes: Router) -> Self {
        Self {
            routes,
            prefixes: Arc::new(RwLock::new(Prefixes::default())),
            tls: Mutex::new(None),
            groups: Mutex::new(Vec::new()),
            hard: Hardening::new(Limits::default()),
            accepting: OnceLock::new(),
            outside: OnceLock::new(),
        }
    }

    /// Lets signed-in phones in on the viewer port under `/remote-app`. Set before any listener is opened.
    pub fn with_outside(self, door: Arc<crate::outside::Door>) -> Self {
        let _ = self.outside.set(door);
        self
    }

    /// The limits, Host list and refusal log every listener shares (#691). Set before any listener is opened.
    pub fn with_hardening(mut self, hard: Arc<Hardening>) -> Self {
        self.hard = hard;
        self
    }

    pub fn hardening(&self) -> Arc<Hardening> {
        Arc::clone(&self.hard)
    }

    /// The route prefixes that tell the listeners apart.
    pub fn with_prefixes(self, prefixes: Prefixes) -> Self {
        if let Ok(mut slot) = self.prefixes.write() {
            *slot = prefixes;
        }
        self
    }

    /// The TLS config the secure groups serve with. Set before the panel is opened.
    pub fn with_tls(self, config: Arc<rustls::ServerConfig>) -> Self {
        if let Ok(mut slot) = self.tls.lock() {
            *slot = Some(config);
        }
        self
    }

    fn router(&self, kind: &Kind) -> Router {
        let routes = self.routes.clone().fallback(|| async { nothing_here() });
        // The gate is inside, so the request layer sees every request first and puts its headers on the gate's 404 too.
        let mut routes = routes.layer(from_fn_with_state(GateState { kind: kind.clone(), prefixes: Arc::clone(&self.prefixes) }, gate));
        let outside = self.outside.get().filter(|_| *kind == Kind::Viewer);
        if let Some(door) = outside {
            routes = routes.layer(from_fn_with_state(Arc::clone(door), crate::outside::check));
        }
        routes = routes.layer(from_fn_with_state(GuardState { hard: Arc::clone(&self.hard) }, guard));
        if outside.is_some() {
            // Around the whole router: a router's own layers run after it has chosen the route, too late to change the path.
            routes = Router::new().fallback_service(routes).layer(axum::middleware::from_fn(crate::outside::rewrite));
        }
        routes
            // Outermost, so the request layer reads bodies as the routes wrote them.
            .layer(CompressionLayer::new().compress_when(SizeAbove::new(COMPRESS_ABOVE).and(compressible)))
    }

    fn serve(&self, spec: &Spec, sock: std::net::TcpListener, port: u16) -> Result<JoinHandle<()>, String> {
        // Connections are served on this runtime; the listener lives on the accepting one, or here if that could not start.
        let serving = Handle::current();
        let accepting = self.accepting.get_or_init(Acceptor::start).as_ref().map_or_else(|| serving.clone(), |a| a.handle.clone());
        let listener = {
            let _on = accepting.enter();
            TcpListener::from_std(sock).map_err(|_| "A listening socket could not be used.".to_owned())?
        };
        let acceptor = if spec.secure {
            let cfg = self.tls.lock().ok().and_then(|t| t.clone()).ok_or("The panel has no certificate yet.")?;
            Some(TlsAcceptor::from(cfg))
        } else {
            None
        };
        let panel = spec.kind == Kind::Panel;
        Ok(accepting.spawn(accept_loop(listener, self.router(&spec.kind), acceptor, panel, port, Arc::clone(&self.hard), serving)))
    }

    /// Open every socket of a listener. An error is a plain sentence; nothing is left open then.
    pub fn open(&self, spec: Spec, net: &Net) -> Result<(), String> {
        let alt = listen::fallback(spec.port);
        self.open_via(spec, net, alt)
    }

    /// `open` with the fallback port given, as `listen::listen_via` is.
    pub fn open_via(&self, spec: Spec, net: &Net, alt: Option<u16>) -> Result<(), String> {
        let plan = spec.plan(net, spec.port);
        let opening = listen::open_all_via(&plan.hosts, spec.port, &spec.what, Vec::new(), alt)?;
        let mut tasks = BTreeMap::new();
        for (host, sock) in opening.sockets {
            match self.serve(&spec, sock, opening.port) {
                Ok(task) => {
                    tasks.insert(host, task);
                }
                Err(e) => {
                    for t in tasks.values() {
                        t.abort();
                    }
                    return Err(e);
                }
            }
        }
        if let Ok(mut groups) = self.groups.lock() {
            groups.push(Group { spec, port: opening.port, tasks, notes: plan.notes, opened: opening.notes });
        }
        Ok(())
    }

    /// Move each listener whose class now resolves to other addresses. Returns the keys of those moved.
    ///
    /// The listeners stay listed while it works. Cancelled part way, the next call opens what is still missing.
    pub async fn rebind(&self, net: &Net) -> Vec<String> {
        let (moving, closing) = self.close_stale(net);
        // Waited for, so a socket is really closed before the new one is opened.
        for task in closing {
            let _ = task.await;
        }
        let Ok(mut groups) = self.groups.lock() else { return Vec::new() };
        let mut moved = Vec::new();
        for (key, hosts) in moving {
            let Some(g) = groups.iter_mut().find(|g| g.spec.key == key) else { continue };
            self.open_missing(g, &hosts);
            tracing::info!(listener = %g.spec.what, hosts = %g.tasks.keys().cloned().collect::<Vec<_>>().join(", "), port = g.port, "listener moved");
            moved.push(key);
        }
        moved
    }

    /// Stop the sockets no longer wanted. Returns each listener to move with its new hosts, and the stopping tasks.
    fn close_stale(&self, net: &Net) -> (Vec<Move>, Vec<JoinHandle<()>>) {
        let (mut moving, mut closing) = (Vec::new(), Vec::new());
        let Ok(mut groups) = self.groups.lock() else { return (moving, closing) };
        for g in groups.iter_mut().filter(|g| g.spec.traffic.is_some()) {
            let plan = g.spec.plan(net, g.port);
            g.notes.clone_from(&plan.notes);
            if g.tasks.len() == plan.hosts.len() && plan.hosts.iter().all(|h| g.tasks.contains_key(h)) {
                continue;
            }
            let stale: Vec<String> = g.tasks.keys().filter(|h| !plan.hosts.contains(h)).cloned().collect();
            for task in stale.iter().filter_map(|h| g.tasks.remove(h)) {
                task.abort();
                closing.push(task);
            }
            moving.push((g.spec.key.clone(), plan.hosts));
        }
        (moving, closing)
    }

    fn open_missing(&self, g: &mut Group, hosts: &[String]) {
        let missing: Vec<&String> = hosts.iter().filter(|h| !g.tasks.contains_key(*h)).collect();
        for host in missing {
            match listen::bind(host, g.port) {
                Ok(sock) => match self.serve(&g.spec, sock, g.port) {
                    Ok(task) => {
                        g.tasks.insert(host.clone(), task);
                    }
                    Err(_) => g.notes.push(format!("The {} could not listen on {host}:{}.", g.spec.what, g.port)),
                },
                Err(e) => g.notes.push(format!(
                    "The {} could not listen on {host}:{} ({}). Restart Relay if it does not recover.",
                    g.spec.what,
                    g.port,
                    listen::why(&e)
                )),
            }
        }
        if g.tasks.is_empty() {
            if let Ok(sock) = listen::bind(LOOPBACK, g.port) {
                if let Ok(task) = self.serve(&g.spec, sock, g.port) {
                    g.tasks.insert(LOOPBACK.to_owned(), task);
                }
            }
        }
    }

    pub fn groups(&self) -> Vec<GroupInfo> {
        let Ok(groups) = self.groups.lock() else { return Vec::new() };
        groups
            .iter()
            .map(|g| GroupInfo {
                spec: g.spec.clone(),
                port: g.port,
                hosts: g.tasks.keys().cloned().collect(),
                notes: g.opened.iter().chain(&g.notes).cloned().collect(),
            })
            .collect()
    }

    /// Stop accepting. Connections already open end with their clients.
    pub fn close(&self) {
        if let Ok(mut groups) = self.groups.lock() {
            for g in groups.drain(..) {
                for t in g.tasks.values() {
                    t.abort();
                }
            }
        }
    }
}

/// How often a failing `accept` is logged.
const ACCEPT_SAID: Duration = Duration::from_secs(10);

/// The connections kept for the operator panel out of `total`.
pub fn panel_reserve(total: usize) -> usize {
    (total / 16).min(128)
}

/// The most connections `peer` may hold on a listener, and the count of everyone's past which it takes no more. `room` is
/// what the open-file limit leaves.
pub fn share(limits: &Limits, peer: std::net::IpAddr, panel: bool, room: usize) -> (usize, usize) {
    // This computer's own connections are not capped per address: a tunnel or a reverse proxy opens one for every client it serves.
    let per_peer = if peer.is_loopback() {
        usize::MAX
    } else if panel {
        limits.conns_per_peer
    } else {
        limits.conns_per_viewer
    };
    let total = limits.conns_total.min(room);
    // The last of them are the panel's and this computer's, so that a full viewer port cannot lock the operator out.
    let total = if panel || peer.is_loopback() { total } else { total.saturating_sub(panel_reserve(total)) };
    (per_peer, total)
}

/// Notice a client that left the network without closing (a phone out of Wi-Fi range): without this it keeps its place in
/// the counts until the system gives up resending, which takes many minutes.
pub fn keep_alive(sock: &TcpStream) {
    let sock = socket2::SockRef::from(sock);
    let alive = socket2::TcpKeepalive::new().with_time(Duration::from_secs(60)).with_interval(Duration::from_secs(10));
    #[cfg(not(windows))]
    let alive = alive.with_retries(6);
    let _ = sock.set_tcp_keepalive(&alive);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let _ = sock.set_tcp_user_timeout(Some(Duration::from_secs(120)));
}

/// The address of this computer a connection came in on: which of its networks the browser is using.
#[derive(Clone, Copy, Debug)]
pub struct LocalIp(pub std::net::IpAddr);

async fn accept_loop(
    listener: TcpListener,
    router: Router,
    tls: Option<TlsAcceptor>,
    panel: bool,
    local_port: u16,
    hard: Arc<Hardening>,
    serving: Handle,
) {
    let mut failed_at: Option<std::time::Instant> = None;
    loop {
        let (sock, peer) = match listener.accept().await {
            Ok(pair) => pair,
            Err(e) => {
                // Said now and then, not at every turn of the loop: out of open files stays out for a while.
                if failed_at.is_none_or(|at| at.elapsed() >= ACCEPT_SAID) {
                    failed_at = Some(std::time::Instant::now());
                    tracing::error!(port = local_port, error = %e, "a connection could not be accepted");
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let limits = hard.limits();
        // Taken before any handshake and held until the connection ends, so a client that never speaks still counts.
        let (per_peer, total) = share(&limits, peer.ip(), panel, openfiles::room());
        let Some(permit) = hard.conns.admit(peer.ip(), per_peer, total) else {
            hard.rejections.record(Why::TooManyConnections, &peer.ip().to_string(), "");
            continue;
        };
        let _ = sock.set_nodelay(true);
        keep_alive(&sock);
        // Taken off this runtime's poller, so that the serving one drives the connection.
        let Ok(sock) = sock.into_std() else { continue };
        let (router, tls, hard) = (router.clone(), tls.clone(), Arc::clone(&hard));
        serving.spawn(async move {
            let _permit = permit;
            let Ok(sock) = TcpStream::from_std(sock) else { return };
            let conn = Conn { peer, local_port, secure: tls.is_some() };
            let router = match sock.local_addr() {
                Ok(here) => router.layer(axum::Extension(LocalIp(here.ip()))),
                Err(_) => router,
            };
            let served = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counted = Arc::clone(&served);
            let svc = service_fn(move |req: hyper::Request<Incoming>| {
                counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let mut req = req.map(Body::new);
                if req.version() == Version::HTTP_2 {
                    as_http1(&mut req);
                }
                req.extensions_mut().insert(conn);
                req.extensions_mut().insert(relay_core::access::Peer(conn.peer.ip()));
                let router = router.clone();
                async move { Ok::<_, Infallible>(router.oneshot(req).await.unwrap_or_else(|e| match e {})) }
            });
            let mut builder = auto::Builder::new(TokioExecutor::new());
            builder
                .http1()
                .timer(TokioTimer::new())
                .header_read_timeout(limits.header_timeout)
                .max_buf_size(limits.header_bytes);
            builder
                .http2()
                .timer(TokioTimer::new())
                .max_header_list_size(u32::try_from(limits.header_bytes).unwrap_or(u32::MAX))
                .max_concurrent_streams(STREAMS)
                .keep_alive_interval(PING)
                .keep_alive_timeout(limits.header_timeout);
            let result = match tls {
                Some(acceptor) => match tokio::time::timeout(HANDSHAKE, acceptor.accept(sock)).await {
                    Ok(Ok(stream)) => {
                        let work = builder.serve_connection_with_upgrades(TokioIo::new(stream), svc);
                        tokio::pin!(work);
                        // HTTP/2 has no header timeout of its own, so a connection that has asked nothing by then is dropped.
                        if let Ok(result) = tokio::time::timeout(limits.header_timeout, work.as_mut()).await {
                            result
                        } else if served.load(std::sync::atomic::Ordering::Relaxed) == 0 {
                            hard.rejections.record(Why::SlowHeader, &conn.peer.ip().to_string(), "");
                            return;
                        } else {
                            work.await
                        }
                    }
                    _ => return,
                },
                // Browsers speak HTTP/2 only over TLS, so the plain ports stay HTTP/1.1. (hyper-util's `http1_only` does not
                // hold for a connection served with upgrades, so hyper's own HTTP/1 server is used.)
                None => http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(limits.header_timeout)
                    .max_buf_size(limits.header_bytes)
                    .serve_connection(TokioIo::new(sock), svc)
                    .with_upgrades()
                    .await
                    .map_err(Into::into),
            };
            // A client that never finished its first request line and headers, or sent more than the cap, is a refusal; an idle
            // kept-alive connection that timed out after real requests is only a connection that ended.
            if let Err(e) = result {
                let hyper_err = e.downcast_ref::<hyper::Error>();
                let slow = hyper_err.is_some_and(hyper::Error::is_timeout) && served.load(std::sync::atomic::Ordering::Relaxed) == 0;
                let big = hyper_err.is_some_and(hyper::Error::is_parse_too_large);
                if slow || big {
                    hard.rejections.record(Why::SlowHeader, &conn.peer.ip().to_string(), "");
                }
            }
        });
    }
}

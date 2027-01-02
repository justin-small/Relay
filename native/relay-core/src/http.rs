//! The one outbound HTTP/1.1 client (#910). Every connection is opened through [`Net`], so it leaves by the port the operator
//! assigned its traffic class, and is then kept for the next call to the same place.
//!
//! - TLS is checked against the bundled public roots, built once.
//! - [`Net::fetch`] is one whole call: it always has a time limit (connect to last body byte) and a byte cap.
//! - [`Net::open`] hands back the body as it arrives, on a connection of its own, for downloads and live streams.
//! - A connection's driver task is aborted when its owner is dropped, so a call that is given up on leaves no socket behind.
//! - [`Net::flush`] drops the kept connections; the server calls it when the network changes.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::client::conn::http1::SendRequest;
use hyper::header::{HeaderName, HeaderValue, CONNECTION, CONTENT_LENGTH, HOST};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;
use url::Url;

pub use hyper::header::HeaderMap;
pub use hyper::Method;

use crate::net::{Net, RouteError};

/// A kept connection unused for this long is dropped rather than used again.
const IDLE: Duration = Duration::from_secs(30);
/// Connections kept for one place, and places kept.
const PER_KEY: usize = 8;
const KEYS: usize = 64;

/// The TLS settings for a public server: the bundled roots, as the frozen app has no system store it can rely on everywhere.
pub fn public_tls_config() -> Arc<ClientConfig> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    Arc::clone(CONFIG.get_or_init(|| {
        let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let config = ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .map(|b| b.with_root_certificates(roots).with_no_client_auth());
        // The aws-lc-rs provider supports the default versions, so this cannot fail; an empty config would refuse every connection.
        Arc::new(config.unwrap_or_else(|_| unreachable!("aws-lc-rs supports the default protocol versions")))
    }))
}

/// [`public_tls_config`] as a connector, for a module that speaks another protocol over TLS.
pub fn public_tls() -> TlsConnector {
    TlsConnector::from(public_tls_config())
}

/// A call that did not get an answer. Each displays as a fixed sentence; none carries the other end's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpError {
    /// The address or a header is not one a request can be made of.
    Invalid,
    /// The router could not open the connection.
    Connect(RouteError),
    Tls,
    Timeout,
    /// The server did not answer with HTTP.
    NoAnswer,
    /// The reply stopped part way.
    Cut,
    TooLarge,
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Invalid => "The request could not be made.",
            Self::Connect(e) => &e.message,
            Self::Tls => "The secure connection failed.",
            Self::Timeout => "The request timed out.",
            Self::NoAnswer => "The server did not answer.",
            Self::Cut => "The reply was cut off.",
            Self::TooLarge => "The reply was too large.",
        })
    }
}

impl std::error::Error for HttpError {}

/// What [`Net::fetch_over`] failed at: the caller's own connect, or the call.
#[derive(Debug)]
pub enum Via<E> {
    Connect(E),
    Http(HttpError),
}

/// One request. The time limit and the reply's byte cap are not optional.
#[derive(Clone, Debug)]
pub struct Request {
    method: Method,
    url: Url,
    headers: Vec<(String, String)>,
    body: Bytes,
    timeout: Duration,
    connect_timeout: Duration,
    answer_timeout: Duration,
    limit: usize,
    truncate: bool,
    replayable: bool,
    reuse: bool,
}

impl Request {
    /// `url` is `http://` or `https://`. `timeout` covers the whole call; a reply body over `limit` bytes is refused.
    pub fn new(method: Method, url: &str, timeout: Duration, limit: usize) -> Result<Self, HttpError> {
        let url = Url::parse(url).map_err(|_| HttpError::Invalid)?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err(HttpError::Invalid);
        }
        Ok(Self { method, url, headers: Vec::new(), body: Bytes::new(), timeout, connect_timeout: timeout, answer_timeout: timeout, limit, truncate: false, replayable: false, reuse: true })
    }

    /// Add a header. `Host` and `Content-Length` are filled in unless given here.
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    #[must_use]
    pub fn body(mut self, body: impl Into<Bytes>) -> Self {
        self.body = body.into();
        self
    }

    /// A shorter limit for making the connection.
    #[must_use]
    pub fn connect_timeout(mut self, t: Duration) -> Self {
        self.connect_timeout = t;
        self
    }

    /// A shorter limit from the request going out to the last of the reply, apart from the time a new connection takes.
    #[must_use]
    pub fn answer_timeout(mut self, t: Duration) -> Self {
        self.answer_timeout = t;
        self
    }

    /// Keep the first `limit` bytes of a longer reply instead of refusing it.
    #[must_use]
    pub fn truncate(mut self) -> Self {
        self.truncate = true;
        self
    }

    /// Sending this twice does no harm, so it may be sent again when a kept connection fails under it. Without this it is sent
    /// again only when it never left this computer.
    #[must_use]
    pub fn replayable(mut self) -> Self {
        self.replayable = true;
        self
    }

    /// Use a new connection and close it afterwards.
    #[must_use]
    pub fn one_shot(mut self) -> Self {
        self.reuse = false;
        self
    }

    fn bare_host(&self) -> &str {
        self.url.host_str().unwrap_or("").trim_start_matches('[').trim_end_matches(']')
    }

    fn port(&self) -> u16 {
        self.url.port_or_known_default().unwrap_or(0)
    }

    fn wire(&self) -> Result<hyper::Request<Full<Bytes>>, HttpError> {
        let target = match self.url.query() {
            Some(q) => format!("{}?{q}", self.url.path()),
            None => self.url.path().to_owned(),
        };
        let mut wire = hyper::Request::new(Full::new(self.body.clone()));
        *wire.method_mut() = self.method.clone();
        *wire.uri_mut() = target.parse().map_err(|_| HttpError::Invalid)?;
        let headers = wire.headers_mut();
        for (name, value) in &self.headers {
            let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| HttpError::Invalid)?;
            headers.append(name, HeaderValue::from_str(value).map_err(|_| HttpError::Invalid)?);
        }
        if !headers.contains_key(HOST) {
            let host = self.url.host_str().unwrap_or("");
            let authority = self.url.port().map_or_else(|| host.to_owned(), |p| format!("{host}:{p}"));
            headers.insert(HOST, HeaderValue::from_str(&authority).map_err(|_| HttpError::Invalid)?);
        }
        let carries = !self.body.is_empty() || [Method::POST, Method::PUT, Method::PATCH].contains(&self.method);
        if carries && !headers.contains_key(CONTENT_LENGTH) {
            headers.insert(CONTENT_LENGTH, HeaderValue::from(self.body.len()));
        }
        if !self.reuse {
            headers.insert(CONNECTION, HeaderValue::from_static("close"));
        }
        Ok(wire)
    }
}

/// A whole reply.
#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

/// A connection's driver task. Dropping this closes the connection.
pub struct Driver(JoinHandle<()>);

impl Driver {
    /// Drive `connection` until it ends or this is dropped, for a module that dials in its own way.
    pub fn spawn<F>(connection: F) -> Self
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        Self(tokio::spawn(async move {
            // A failure here reaches the request that is waiting on the sender.
            let _ = connection.await;
        }))
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Conn {
    sender: SendRequest<Full<Bytes>>,
    _driver: Driver,
}

async fn handshake<S>(io: S) -> Result<Conn, HttpError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(io)).await.map_err(|_| HttpError::NoAnswer)?;
    Ok(Conn { sender, _driver: Driver::spawn(connection) })
}

/// The kept connections, one set for every clone of a [`Net`].
#[derive(Default)]
pub(crate) struct Pool {
    idle: Mutex<Idle>,
}

#[derive(Default)]
struct Idle {
    /// Goes up at each flush, so a connection that was in use then is not kept afterwards.
    generation: u64,
    conns: HashMap<String, Vec<(Conn, Instant)>>,
}

impl Pool {
    fn lock(&self) -> std::sync::MutexGuard<'_, Idle> {
        self.idle.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn generation(&self) -> u64 {
        self.lock().generation
    }

    fn take(&self, key: &str) -> Option<Conn> {
        let mut idle = self.lock();
        let list = idle.conns.get_mut(key)?;
        while let Some((conn, since)) = list.pop() {
            if since.elapsed() < IDLE && !conn.sender.is_closed() {
                return Some(conn);
            }
        }
        None
    }

    fn put(&self, key: &str, conn: Conn, generation: u64) {
        let mut idle = self.lock();
        if idle.generation != generation {
            return;
        }
        idle.conns.retain(|_, list| {
            list.retain(|(c, since)| since.elapsed() < IDLE && !c.sender.is_closed());
            !list.is_empty()
        });
        if idle.conns.len() >= KEYS && !idle.conns.contains_key(key) {
            return;
        }
        let list = idle.conns.entry(key.to_owned()).or_default();
        if list.len() < PER_KEY {
            list.push((conn, Instant::now()));
        }
    }

    pub(crate) fn flush(&self) {
        let mut idle = self.lock();
        idle.generation += 1;
        idle.conns.clear();
    }

    async fn run<E>(&self, key: &str, dial: impl Future<Output = Result<Conn, Via<E>>>, request: &Request) -> Result<Response, Via<E>> {
        let generation = self.generation();
        let mut wire = request.wire().map_err(Via::Http)?;
        while let Some(mut conn) = request.reuse.then(|| self.take(key)).flatten() {
            if conn.sender.ready().await.is_err() {
                continue;
            }
            let call = async {
                match conn.sender.try_send_request(wire).await {
                    Ok(response) => Ok(Ok(self.finish(key, conn, response, request, generation).await?)),
                    Err(failed) => Ok(Err(failed)),
                }
            };
            match tokio::time::timeout(request.answer_timeout, call).await.map_err(|_| Via::Http(HttpError::Timeout))?.map_err(Via::Http)? {
                Ok(response) => return Ok(response),
                Err(mut failed) => match failed.take_message() {
                    Some(unsent) => wire = unsent,
                    None if request.replayable => wire = request.wire().map_err(Via::Http)?,
                    None => return Err(Via::Http(HttpError::NoAnswer)),
                },
            }
        }
        let mut conn = dial.await?;
        let call = async {
            let response = conn.sender.send_request(wire).await.map_err(|_| HttpError::NoAnswer)?;
            self.finish(key, conn, response, request, generation).await
        };
        tokio::time::timeout(request.answer_timeout, call).await.map_err(|_| Via::Http(HttpError::Timeout))?.map_err(Via::Http)
    }

    async fn finish(&self, key: &str, conn: Conn, response: hyper::Response<Incoming>, request: &Request, generation: u64) -> Result<Response, HttpError> {
        let status = response.status().as_u16();
        let version = response.version();
        let headers = response.headers().clone();
        let mut incoming = response.into_body();
        let mut body = Vec::new();
        let mut whole = true;
        while let Some(frame) = incoming.frame().await {
            let Ok(frame) = frame else {
                // A truncating caller wants the status and what came.
                if request.truncate {
                    whole = false;
                    break;
                }
                return Err(HttpError::Cut);
            };
            let Some(data) = frame.data_ref() else { continue };
            let room = request.limit.saturating_sub(body.len());
            if data.len() > room {
                if !request.truncate {
                    return Err(HttpError::TooLarge);
                }
                body.extend_from_slice(data.get(..room).unwrap_or_default());
                whole = false;
                break;
            }
            body.extend_from_slice(data);
        }
        let closing = headers.get(CONNECTION).and_then(|v| v.to_str().ok()).is_some_and(|v| v.eq_ignore_ascii_case("close"));
        if whole && request.reuse && !closing && version == hyper::Version::HTTP_11 {
            self.put(key, conn, generation);
        }
        Ok(Response { status, headers, body: Bytes::from(body) })
    }
}

/// A reply whose body is read as it arrives. Dropping it hangs up.
pub struct Stream {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Body,
}

pub struct Body {
    incoming: Incoming,
    _conn: Conn,
}

impl Body {
    /// The next bytes, `None` at the end. It waits as long as the server takes: for a live stream whose owner watches for
    /// silence itself. Anything else uses [`Body::chunk_within`].
    pub async fn chunk(&mut self) -> Result<Option<Bytes>, HttpError> {
        while let Some(frame) = self.incoming.frame().await {
            if let Ok(data) = frame.map_err(|_| HttpError::Cut)?.into_data() {
                return Ok(Some(data));
            }
        }
        Ok(None)
    }

    /// [`Body::chunk`], giving up when nothing arrives for `idle`.
    pub async fn chunk_within(&mut self, idle: Duration) -> Result<Option<Bytes>, HttpError> {
        tokio::time::timeout(idle, self.chunk()).await.map_err(|_| HttpError::Timeout)?
    }
}

impl Net {
    async fn dial(&self, class: &str, request: &Request) -> Result<Conn, HttpError> {
        let host = request.bare_host();
        let tcp = self.connect_tcp(class, host, request.port(), request.connect_timeout).await.map_err(HttpError::Connect)?;
        if request.url.scheme() == "http" {
            return handshake(tcp).await;
        }
        let name = ServerName::try_from(host.to_owned()).map_err(|_| HttpError::Invalid)?;
        let stream = tokio::time::timeout(request.connect_timeout, public_tls().connect(name, tcp)).await.map_err(|_| HttpError::Timeout)?.map_err(|_| HttpError::Tls)?;
        handshake(stream).await
    }

    /// One whole call through the class's network port, on a kept connection when there is one.
    pub async fn fetch(&self, class: &str, request: Request) -> Result<Response, HttpError> {
        let key = format!("{class}|{}|{}|{}", request.url.scheme(), request.bare_host(), request.port());
        let dial = async { self.dial(class, &request).await.map_err(Via::Http) };
        // Boxed: with TLS in it this is a large future, and it sits inside many callers'.
        let result = tokio::time::timeout(request.timeout, Box::pin(self.pool().run(&key, dial, &request))).await;
        match result.map_err(|_| HttpError::Timeout)? {
            Ok(response) => Ok(response),
            Err(Via::Connect(e) | Via::Http(e)) => Err(e),
        }
    }

    /// [`Net::fetch`] over a connection the caller makes (its own TLS rules). `key` names everything that decides what
    /// `connect` trusts and where it goes: connections are shared between calls with the same key.
    pub fn fetch_over<'a, S, E, F>(&'a self, key: &str, connect: F, request: Request) -> impl Future<Output = Result<Response, Via<E>>> + use<'a, S, E, F>
    where
        F: Future<Output = Result<S, E>>,
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let key = format!("over|{key}");
        // A TLS connect is a large future: on the heap, so it does not swell every caller's.
        let connect = Box::pin(connect);
        async move {
            let dial = async {
                let io = connect.await.map_err(Via::Connect)?;
                handshake(io).await.map_err(Via::Http)
            };
            tokio::time::timeout(request.timeout, Box::pin(self.pool().run(&key, dial, &request))).await.map_err(|_| Via::Http(HttpError::Timeout))?
        }
    }

    /// The reply's status and headers, with the body still to come, on a connection of its own. The request's time limit
    /// covers up to the headers; its byte cap and reuse do not apply, so the caller bounds what it reads.
    pub async fn open(&self, class: &str, request: Request) -> Result<Stream, HttpError> {
        let work = async {
            let wire = request.wire()?;
            let mut conn = self.dial(class, &request).await?;
            let response = conn.sender.send_request(wire).await.map_err(|_| HttpError::NoAnswer)?;
            let status = response.status().as_u16();
            let headers = response.headers().clone();
            Ok(Stream { status, headers, body: Body { incoming: response.into_body(), _conn: conn } })
        };
        tokio::time::timeout(request.timeout, Box::pin(work)).await.map_err(|_| HttpError::Timeout)?
    }
}

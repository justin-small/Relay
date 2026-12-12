//! The real network for captions: HTTPS for the translator, a WebSocket for the transcription session. Both leave through
//! `relay_core::Net` for the `translation` traffic class, so they go out the network port the operator assigned it
//! (`app/netsock.py`, #348), and both check the server's certificate against the bundled roots (Python used certifi's).
//!
//! `http://` and `ws://` are plain, for a test's local server; nothing in Relay's settings produces one.

use std::time::Duration;

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use relay_core::future::BoxFuture;
use relay_core::http::{public_tls, Method, Request};
use relay_core::Net;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;
use url::Url;

use crate::session::{Conn, Connect, Incoming, Outgoing, WsRequest};
use crate::aimodels::Get;
use crate::translate::Chat;

/// The traffic class both clients use.
pub const CLASS: &str = "translation";
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// One chat completion, start to last byte (`TIMEOUT_S`).
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// The model list, start to last byte.
pub const CATALOGUE_TIMEOUT: Duration = Duration::from_secs(15);
const PING_EVERY: Duration = Duration::from_secs(20);
/// A socket that said nothing for this long, not even a pong, is dead: a dropped route closes nothing.
const IDLE_LIMIT: Duration = Duration::from_secs(50);
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_MESSAGE: usize = 1 << 24;
const BODY_LIMIT: usize = 8 << 20;

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
type Stream = Box<dyn Io>;

/// A connection to the URL's host, with TLS for `https` and `wss`.
async fn dial(net: &Net, url: &Url) -> Result<Stream, String> {
    let host = url.host_str().ok_or("The address has no host.")?.trim_start_matches('[').trim_end_matches(']').to_owned();
    let secure = matches!(url.scheme(), "https" | "wss");
    let port = url.port_or_known_default().ok_or("The address has no port.")?;
    let tcp = net.connect_tcp(CLASS, &host, port, CONNECT_TIMEOUT).await.map_err(|e| e.message)?;
    if !secure {
        return Ok(Box::new(tcp));
    }
    let name = ServerName::try_from(host).map_err(|_| "The address is not a valid host name.".to_owned())?;
    let stream = tokio::time::timeout(CONNECT_TIMEOUT, public_tls().connect(name, tcp))
        .await
        .map_err(|_| "The secure connection timed out.".to_owned())?
        .map_err(|_| "The secure connection failed.".to_owned())?;
    Ok(Box::new(stream))
}

/// Chat completions over HTTPS.
pub struct Https {
    net: Net,
}

impl Https {
    pub fn new(net: Net) -> Self {
        Self { net }
    }

    /// One request: a POST with a key and a JSON body (the chat model), or a GET with neither (a public list).
    async fn send(&self, method: Method, url: &str, key: Option<&str>, body: Option<&Value>, timeout: Duration) -> Result<Value, String> {
        let mut request = Request::new(method, url, timeout, BODY_LIMIT).map_err(|_| "The address is not valid.".to_owned())?.connect_timeout(CONNECT_TIMEOUT).header("Accept", "application/json");
        if let Some(key) = key {
            request = request.header("Authorization", format!("Bearer {key}"));
        }
        if let Some(body) = body {
            request = request.header("Content-Type", "application/json").body(body.to_string());
        }
        let reply = self.net.fetch(CLASS, request).await.map_err(|e| e.to_string())?;
        if reply.status != 200 {
            let detail: String = String::from_utf8_lossy(&reply.body).chars().take(300).collect();
            return Err(format!("HTTP {}: {detail}", reply.status));
        }
        serde_json::from_slice::<Value>(&reply.body).map_err(|_| "The reply was not JSON.".to_owned())
    }
}

impl Chat for Https {
    fn complete<'a>(&'a self, url: &'a str, key: &'a str, body: &'a Value) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(self.send(Method::POST, url, Some(key), Some(body), REQUEST_TIMEOUT))
    }
}

impl Get for Https {
    fn get<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(self.send(Method::GET, url, None, None, CATALOGUE_TIMEOUT))
    }
}

/// WebSockets through the routed network.
pub struct WebSockets {
    net: Net,
    ping_every: Duration,
    idle: Duration,
}

impl WebSockets {
    pub fn new(net: Net) -> Self {
        Self::with_keepalive(net, PING_EVERY, IDLE_LIMIT)
    }

    /// With shorter waits, for a test.
    pub fn with_keepalive(net: Net, ping_every: Duration, idle: Duration) -> Self {
        Self { net, ping_every, idle }
    }

    async fn connect(&self, req: &WsRequest) -> Result<Conn, String> {
        let parsed = Url::parse(&req.url).map_err(|_| "The address is not valid.".to_owned())?;
        let io = dial(&self.net, &parsed).await?;
        let mut request = req.url.as_str().into_client_request().map_err(|_| "The address is not valid.".to_owned())?;
        for (k, v) in &req.headers {
            let name = k.parse::<hyper::header::HeaderName>().map_err(|_| "A header name is not valid.".to_owned())?;
            let value = v.parse::<hyper::header::HeaderValue>().map_err(|_| "A header value is not valid.".to_owned())?;
            request.headers_mut().insert(name, value);
        }
        if !req.subprotocols.is_empty() {
            let joined = req.subprotocols.join(", ");
            let value = joined.parse::<hyper::header::HeaderValue>().map_err(|_| "A header value is not valid.".to_owned())?;
            request.headers_mut().insert("Sec-WebSocket-Protocol", value);
        }
        let mut config = WebSocketConfig::default();
        config.max_message_size = Some(MAX_MESSAGE);
        config.max_frame_size = Some(MAX_MESSAGE);
        let (mut ws, _) = tokio::time::timeout(CONNECT_TIMEOUT, tokio_tungstenite::client_async_with_config(request, io, Some(config)))
            .await
            .map_err(|_| "The connection timed out.".to_owned())?
            .map_err(|e| match e {
                tokio_tungstenite::tungstenite::Error::Http(resp) => format!("HTTP {}", resp.status().as_u16()),
                _ => "The connection was refused.".to_owned(),
            })?;
        let (out_tx, mut out_rx) = mpsc::channel::<Outgoing>(64);
        let (inc_tx, inc_rx) = mpsc::channel::<Incoming>(256);
        let (ping_every, idle) = (self.ping_every, self.idle);
        tokio::spawn(async move {
            let mut ping = tokio::time::interval(ping_every);
            ping.tick().await;
            let mut heard = tokio::time::Instant::now();
            // Why it ended; `Ok` when the session dropped its end.
            let ended = loop {
                let message = tokio::select! {
                    out = out_rx.recv() => match out {
                        Some(Outgoing::Text(t)) => Message::text(t),
                        Some(Outgoing::Binary(b)) => Message::binary(b),
                        None => break Ok(()),
                    },
                    msg = ws.next() => {
                        match msg {
                            Some(Ok(Message::Text(t))) => { if inc_tx.send(Incoming::Text(t.as_str().to_owned())).await.is_err() { break Ok(()); } }
                            Some(Ok(Message::Close(_))) | None => break Err(None),
                            Some(Ok(_)) => {}
                            Some(Err(e)) => break Err(Some(format!("ConnectionClosed: {e}"))),
                        }
                        heard = tokio::time::Instant::now();
                        continue;
                    },
                    _ = ping.tick() => Message::Ping(Bytes::new()),
                    () = tokio::time::sleep_until(heard + idle) => break Err(Some("The connection stopped answering.".to_owned())),
                };
                if !matches!(tokio::time::timeout(SEND_TIMEOUT, ws.send(message)).await, Ok(Ok(()))) {
                    break Err(Some("The connection was lost.".to_owned()));
                }
            };
            match ended {
                Ok(()) => {
                    let _ = tokio::time::timeout(SEND_TIMEOUT, ws.close(None)).await;
                }
                Err(why) => {
                    let _ = inc_tx.send(Incoming::Closed(why)).await;
                }
            }
        });
        Ok(Conn { out: out_tx, inc: inc_rx })
    }
}

impl Connect for WebSockets {
    fn open<'a>(&'a self, req: &'a WsRequest) -> BoxFuture<'a, Result<Conn, String>> {
        Box::pin(self.connect(req))
    }
}

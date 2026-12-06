//! The one small HTTPS client every call to Google and relay-cloud goes through (`netsock.fetch` on the `youtube` traffic class in Python). Every
//! connection leaves through the network port the operator chose for that class (`Host::net()`), and is checked against the public roots.
//!
//! A reply that did not come is [`Unreachable`]; its cause goes to the log, never to a page.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use relay_core::Net;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::TlsConnector;
use url::Url;

pub const TRAFFIC: &str = "youtube";
pub const TIMEOUT: Duration = Duration::from_secs(15);
/// A reply larger than this is not read.
const LIMIT: usize = 4 * 1024 * 1024;

/// The connection failed, timed out or sent something that is not HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unreachable;

pub enum Body {
    None,
    /// `application/x-www-form-urlencoded`
    Form(Vec<(String, String)>),
    Json(Value),
}

#[derive(Clone)]
pub struct Http {
    net: Net,
    /// A test's server answers over plain HTTP; the real one never does.
    plain: bool,
    timeout: Duration,
}

fn tls() -> TlsConnector {
    let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let config = ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map(|b| b.with_root_certificates(roots).with_no_client_auth());
    // The ring provider supports the default versions, so this cannot fail; an empty config would refuse every connection.
    TlsConnector::from(Arc::new(config.unwrap_or_else(|_| unreachable!("ring supports the default protocol versions"))))
}

impl Http {
    pub fn new(net: Net, plain: bool, timeout: Duration) -> Self {
        Self { net, plain, timeout }
    }

    /// One request; `(status, body)`. `headers` are added to `Host`, `Connection` and the body's own.
    pub async fn request(&self, method: &str, url: &str, headers: &[(String, String)], body: Body) -> Result<(u16, Vec<u8>), Unreachable> {
        let url = Url::parse(url).map_err(|_| Unreachable)?;
        let https = url.scheme() == "https";
        if !(https || self.plain && url.scheme() == "http") {
            return Err(Unreachable);
        }
        let host = url.host_str().ok_or(Unreachable)?.trim_start_matches('[').trim_end_matches(']').to_owned();
        let port = url.port_or_known_default().ok_or(Unreachable)?;
        let authority = match url.port() {
            Some(p) => format!("{host}:{p}"),
            None => host.clone(),
        };
        let target = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_owned(),
        };
        let (content_type, bytes) = match body {
            Body::None => (None, Vec::new()),
            Body::Form(f) => (Some("application/x-www-form-urlencoded"), url::form_urlencoded::Serializer::new(String::new()).extend_pairs(f).finish().into_bytes()),
            Body::Json(v) => (Some("application/json"), serde_json::to_vec(&v).unwrap_or_default()),
        };
        let has_body = content_type.is_some();
        let work = async {
            let tcp = self.net.connect_tcp(TRAFFIC, &host, port, self.timeout).await.map_err(|_| Unreachable)?;
            if https {
                let name = ServerName::try_from(host.clone()).map_err(|_| Unreachable)?;
                let stream = tls().connect(name, tcp).await.map_err(|_| Unreachable)?;
                exchange(stream, method, &authority, &target, headers, content_type, has_body, bytes).await
            } else {
                exchange(tcp, method, &authority, &target, headers, content_type, has_body, bytes).await
            }
        };
        tokio::time::timeout(self.timeout, work).await.map_err(|_| Unreachable)?
    }
}

#[allow(clippy::too_many_arguments, reason = "the arguments are separate facts that do not form a type of their own")]
async fn exchange<S>(io: S, method: &str, authority: &str, target: &str, headers: &[(String, String)], content_type: Option<&str>, has_body: bool, body: Vec<u8>) -> Result<(u16, Vec<u8>), Unreachable>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut builder = Request::builder().method(method).uri(target).header("Host", authority).header("Connection", "close");
    for (k, v) in headers {
        builder = builder.header(k, v);
    }
    if let Some(ct) = content_type {
        builder = builder.header("Content-Type", ct);
    }
    if has_body || method == "POST" {
        builder = builder.header("Content-Length", body.len());
    }
    let request = builder.body(Full::new(Bytes::from(body))).map_err(|_| Unreachable)?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(io)).await.map_err(|_| Unreachable)?;
    tokio::spawn(connection);
    let response = sender.send_request(request).await.map_err(|_| Unreachable)?;
    let status = response.status().as_u16();
    let mut incoming = response.into_body();
    let mut out = Vec::new();
    while let Some(frame) = incoming.frame().await {
        let frame = frame.map_err(|_| Unreachable)?;
        if let Some(d) = frame.data_ref() {
            out.extend_from_slice(d);
            if out.len() > LIMIT {
                return Err(Unreachable);
            }
        }
    }
    Ok((status, out))
}

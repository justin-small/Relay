//! The one POST a press makes: `http://` or `https://` (checked against the public roots), out through the network port the
//! operator chose for the module (`Host::net()`). The answer is not read past a kilobyte; any status of 400 or more is an
//! error. A redirect is not followed.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use relay_core::Net;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::TlsConnector;
use url::Url;

pub const TRAFFIC: &str = "button_surface";
/// Shorter than the panel waits for its answer.
pub const TIMEOUT: Duration = Duration::from_secs(4);
const READ: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    /// The connection failed, timed out or sent something that is not HTTP.
    Unreachable,
    /// The server answered 400 or more.
    Refused,
}

fn tls() -> TlsConnector {
    let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let config = ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map(|b| b.with_root_certificates(roots).with_no_client_auth());
    // The ring provider supports the default versions, so this cannot fail; an empty config would refuse every connection.
    TlsConnector::from(Arc::new(config.unwrap_or_else(|_| unreachable!("ring supports the default protocol versions"))))
}

/// POST `body` (JSON, or nothing) to `url`.
pub async fn post(net: &Net, url: &str, body: Vec<u8>, timeout: Duration) -> Result<(), Failed> {
    let url = Url::parse(url).map_err(|_| Failed::Unreachable)?;
    let https = match url.scheme() {
        "https" => true,
        "http" => false,
        _ => return Err(Failed::Unreachable),
    };
    let host = url.host_str().ok_or(Failed::Unreachable)?.trim_start_matches('[').trim_end_matches(']').to_owned();
    let port = url.port_or_known_default().ok_or(Failed::Unreachable)?;
    let authority = match url.port() {
        Some(p) => format!("{}:{p}", url.host_str().unwrap_or("")),
        None => url.host_str().unwrap_or("").to_owned(),
    };
    let target = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_owned(),
    };
    let work = async {
        let tcp = net.connect_tcp(TRAFFIC, &host, port, timeout).await.map_err(|_| Failed::Unreachable)?;
        let status = if https {
            let name = ServerName::try_from(host.clone()).map_err(|_| Failed::Unreachable)?;
            let stream = tls().connect(name, tcp).await.map_err(|_| Failed::Unreachable)?;
            exchange(stream, &authority, &target, body).await?
        } else {
            exchange(tcp, &authority, &target, body).await?
        };
        if status >= 400 {
            Err(Failed::Refused)
        } else {
            Ok(())
        }
    };
    tokio::time::timeout(timeout, work).await.map_err(|_| Failed::Unreachable)?
}

async fn exchange<S>(io: S, authority: &str, target: &str, body: Vec<u8>) -> Result<u16, Failed>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let request = Request::builder()
        .method("POST")
        .uri(target)
        .header("Host", authority)
        .header("Connection", "close")
        .header("Content-Type", "application/json")
        .header("User-Agent", "Relay")
        .header("Content-Length", body.len())
        .body(Full::new(Bytes::from(body)))
        .map_err(|_| Failed::Unreachable)?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(io)).await.map_err(|_| Failed::Unreachable)?;
    tokio::spawn(connection);
    let response = sender.send_request(request).await.map_err(|_| Failed::Unreachable)?;
    let status = response.status().as_u16();
    let mut incoming = response.into_body();
    let mut read = 0;
    while read < READ {
        match incoming.frame().await {
            Some(Ok(frame)) => read += frame.data_ref().map_or(0, Bytes::len),
            _ => break,
        }
    }
    Ok(status)
}

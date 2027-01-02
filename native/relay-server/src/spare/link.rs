//! The link between the two computers: HTTPS on a port of its own. Both hold the same panel key, so each trusts the other by
//! that key and nothing else, and every request carries the secret they agreed on when they were paired.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio_rustls::{TlsAcceptor, TlsConnector};

use super::codes::Code;

/// Connections the link takes at once: the other computer needs two or three.
const MAX_CONNECTIONS: usize = 16;
const HANDSHAKE: Duration = Duration::from_secs(5);
/// How long a connection may take to open.
const CONNECT: Duration = Duration::from_millis(1500);
/// The most a JSON answer may be: the list of files is the longest.
pub const MAX_JSON: usize = 32 << 20;

/// Which computer is trusted.
#[derive(Clone, Debug)]
pub enum Trust {
    /// The public key with this SHA-256 (64 hex digits).
    Key(String),
    /// The one that made this pairing code.
    Maker(Code),
}

impl Trust {
    fn allows(&self, pin: &str) -> bool {
        match self {
            Self::Key(want) => want.eq_ignore_ascii_case(pin),
            Self::Maker(code) => code.made_by(pin),
        }
    }
}

#[derive(Debug)]
struct Verifier {
    trust: Trust,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(&self, cert: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        match crate::tls::key_pin_of(cert.as_ref()) {
            Some(pin) if self.trust.allows(&pin) => Ok(ServerCertVerified::assertion()),
            _ => Err(rustls::Error::General("not the paired computer's key".into())),
        }
    }

    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// Why a request got no answer to use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failed {
    /// Nothing answered.
    Unreachable,
    /// Something answered that is not the computer looked for.
    Stranger,
    /// It answered, and refused with this status and sentence.
    Refused(u16, String),
    Broken,
}

pub struct Client {
    tls: TlsConnector,
    secret: String,
}

impl Client {
    pub fn new(trust: Trust, secret: &str) -> Result<Self, String> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .dangerous() // only to install `Verifier`, which accepts one public key and nothing else
            .with_custom_certificate_verifier(Arc::new(Verifier { trust, provider }))
            .with_no_client_auth();
        Ok(Self { tls: TlsConnector::from(Arc::new(config)), secret: secret.to_owned() })
    }

    /// Send one request on a connection of its own; the caller bounds the time and the body.
    pub async fn send(&self, to: SocketAddr, method: Method, path: &str, body: Option<&Value>) -> Result<Response<Incoming>, Failed> {
        let tcp = match tokio::time::timeout(CONNECT, TcpStream::connect(to)).await {
            Ok(Ok(tcp)) => tcp,
            _ => return Err(Failed::Unreachable),
        };
        let _ = tcp.set_nodelay(true);
        crate::serve::keep_alive(&tcp);
        let name = ServerName::IpAddress(to.ip().into());
        let tls = match tokio::time::timeout(HANDSHAKE, self.tls.connect(name, tcp)).await {
            Ok(Ok(tls)) => tls,
            Ok(Err(e)) if e.get_ref().is_some_and(<dyn std::error::Error + Send + Sync>::is::<rustls::Error>) => return Err(Failed::Stranger),
            _ => return Err(Failed::Unreachable),
        };
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(tls)).await.map_err(|_| Failed::Broken)?;
        // Ends with the answer's body, or when that is dropped.
        tokio::spawn(connection);
        let mut request = Request::builder().method(method).uri(path).header("host", to.to_string());
        if !self.secret.is_empty() {
            request = request.header("authorization", format!("Bearer {}", self.secret));
        }
        if body.is_some() {
            request = request.header("content-type", "application/json");
        }
        let bytes = body.map_or_else(Bytes::new, |b| Bytes::from(b.to_string()));
        let request = request.body(Full::new(bytes)).map_err(|_| Failed::Broken)?;
        let answer = sender.send_request(request).await.map_err(|_| Failed::Broken)?;
        let status = answer.status();
        if status == StatusCode::OK {
            return Ok(answer);
        }
        let said = Limited::new(answer.into_body(), 4096).collect().await.map_or_default(http_body_util::Collected::to_bytes);
        let sentence = serde_json::from_slice::<Value>(&said).ok().and_then(|v| v["detail"].as_str().map(|s| s.chars().take(300).collect()));
        Err(Failed::Refused(status.as_u16(), sentence.unwrap_or_default()))
    }

    pub async fn json(&self, to: SocketAddr, method: Method, path: &str, body: Option<&Value>, within: Duration) -> Result<Value, Failed> {
        let ask = async {
            let answer = self.send(to, method, path, body).await?;
            let bytes = Limited::new(answer.into_body(), MAX_JSON).collect().await.map_err(|_| Failed::Broken)?.to_bytes();
            serde_json::from_slice(&bytes).map_err(|_| Failed::Broken)
        };
        tokio::time::timeout(within, ask).await.unwrap_or(Err(Failed::Unreachable))
    }
}

/// The address a request came from.
#[derive(Clone, Copy, Debug)]
pub struct From(pub std::net::IpAddr);

/// Serve `routes` over TLS on `listener` until the task is ended.
pub async fn serve(listener: TcpListener, tls: Arc<rustls::ServerConfig>, routes: Router) {
    let acceptor = TlsAcceptor::from(tls);
    let room = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut open = tokio::task::JoinSet::new();
    loop {
        while open.try_join_next().is_some() {}
        let Ok((sock, from)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let Ok(place) = Arc::clone(&room).try_acquire_owned() else { continue };
        let (acceptor, routes) = (acceptor.clone(), routes.clone().layer(axum::Extension(From(from.ip()))));
        // In the set, so that they end with this task.
        open.spawn(async move {
            let _place = place;
            let _ = sock.set_nodelay(true);
            crate::serve::keep_alive(&sock);
            let Ok(Ok(stream)) = tokio::time::timeout(HANDSHAKE, acceptor.accept(sock)).await else { return };
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HANDSHAKE)
                .max_buf_size(16 * 1024)
                .serve_connection(TokioIo::new(stream), TowerToHyperService::new(routes))
                .await;
        });
    }
}

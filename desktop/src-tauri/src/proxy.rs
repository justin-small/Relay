//! The pinning proxy: how the app window reaches the HTTPS panel without turning certificate checks off.
//!
//! The system webviews (WKWebView, WebView2, WebKitGTK) cannot be told to trust one self-signed
//! certificate, and each has its own private hook for it. So the window loads this loopback listener
//! instead; it forwards every request to the panel over TLS, and that TLS leg is verified by accepting
//! exactly one thing: a certificate whose SHA-256 fingerprint is the one the backend reported over the
//! sidecar channel (app/sidecar.py). Any other certificate fails the handshake.
//!
//! The webview sees plain HTTP on 127.0.0.1, so `Secure` is dropped from cookies the panel sets (the panel
//! sets it because its own socket speaks TLS). Requests whose Host is not this listener are refused, which
//! stops a web page from reaching the panel through it by DNS rebinding.
//!
//! WebSockets (the intercom) are upgraded on both legs and then carried as bytes. `Host` and `Origin` go
//! through unchanged, so the panel's cross-site check sees the page and the host it was served from.

use std::{convert::Infallible, net::SocketAddr, sync::Arc};

use bytes::Bytes;
use futures_util::TryStreamExt;
use http_body_util::{combinators::BoxBody, BodyExt, StreamBody};
use hyper::{
    body::{Frame, Incoming},
    header::{HeaderValue,CONNECTION, HOST, SET_COOKIE, UPGRADE},
    service::service_fn,
    Method, Request, Response, StatusCode,
};
use hyper_util::rt::TokioIo;
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerifier},
    crypto::{ring, verify_tls12_signature, verify_tls13_signature, CryptoProvider},
    pki_types::{CertificateDer, ServerName, UnixTime},
    DigitallySignedStruct, SignatureScheme,
};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;

use crate::backend::Pins;

type Body = BoxBody<Bytes, std::io::Error>;

/// Answers the shell's own routes: (method, path, token) to (status, text).
pub type ShellRoutes = Arc<dyn Fn(&str, &str, Option<&str>) -> (u16, &'static str) + Send + Sync>;

/// Upper-case hex with no separators, so `AB:CD`, `abcd` and `AB CD` compare equal.
/// The *ring* crypto provider. rustls 0.23.48 deprecates it for lacking post-quantum key exchange, and its replacement
/// (aws-lc-rs) needs a C toolchain on every desktop build, so the shell stays on *ring* and says so in one place.
#[allow(deprecated, reason = "ring has no post-quantum support; aws-lc-rs is not worth a C build for the desktop shell")]
pub fn ring_provider() -> CryptoProvider {
    ring::default_provider()
}

pub fn normalise(fingerprint: &str) -> String {
    fingerprint.chars().filter(char::is_ascii_hexdigit).collect::<String>().to_ascii_uppercase()
}

pub fn fingerprint_of(cert: &[u8]) -> String {
    Sha256::digest(cert).iter().map(|b| format!("{b:02X}")).collect()
}

/// Accepts a server certificate only if its fingerprint is the pinned one. The name is not checked: the
/// fingerprint already names exactly one certificate. Signatures are still verified.
#[derive(Debug)]
pub struct PinVerifier {
    pins: Arc<Pins>,
    provider: Arc<CryptoProvider>,
}

impl PinVerifier {
    pub fn new(pins: Arc<Pins>) -> Self {
        PinVerifier { pins, provider: Arc::new(ring_provider()) }
    }
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        let pinned = normalise(&self.pins.fingerprint.read().unwrap_or_else(std::sync::PoisonError::into_inner));
        if !pinned.is_empty() && fingerprint_of(end_entity.as_ref()) == pinned {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("certificate does not match the pinned fingerprint".into()))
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

pub fn client(pins: Arc<Pins>) -> std::io::Result<reqwest::Client> {
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(ring_provider()))
        .with_safe_default_protocol_versions()
        .map_err(std::io::Error::other)?
        .dangerous() // only to install PinVerifier, which accepts one fingerprint and nothing else
        .with_custom_certificate_verifier(Arc::new(PinVerifier::new(pins)))
        .with_no_client_auth();
    reqwest::Client::builder()
        .use_preconfigured_tls(config)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(std::io::Error::other)
}

const HOP_BY_HOP: [&str; 8] =
    ["connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "te", "trailer", "transfer-encoding", "upgrade"];

fn error_page(status: StatusCode, text: &str) -> Response<Body> {
    let body = http_body_util::Full::new(Bytes::from(text.to_string())).map_err(|never| match never {}).boxed();
    let mut r = Response::new(body);
    *r.status_mut() = status;
    r.headers_mut().insert("content-type", HeaderValue::from_static("text/plain; charset=utf-8"));
    r
}

/// Drop `Secure` from a Set-Cookie value: the webview talks plain HTTP to this listener.
pub fn plain_cookie(value: &str) -> String {
    value
        .split(';')
        .filter(|part| !part.trim().eq_ignore_ascii_case("secure"))
        .collect::<Vec<_>>()
        .join(";")
}

/// A WebSocket handshake: the only upgrade carried through.
fn wants_websocket(req: &Request<Incoming>) -> bool {
    req.method() == Method::GET
        && req.headers().get(UPGRADE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
}

async fn forward(
    mut req: Request<Incoming>,
    port: u16,
    pins: Arc<Pins>,
    client: reqwest::Client,
    shell: ShellRoutes,
) -> Result<Response<Body>, Infallible> {
    // DNS rebinding: only this listener's own name is served.
    let host_ok = req.headers().get(HOST).and_then(|h| h.to_str().ok()) == Some(format!("127.0.0.1:{port}").as_str());
    if !host_ok {
        return Ok(error_page(StatusCode::MISDIRECTED_REQUEST, "Not available."));
    }
    // The shell's own routes (the update banner's install button). They never reach the panel, and the
    // webview that holds the per-run token is the only caller that can use them.
    if req.uri().path().starts_with("/__shell/") {
        let token = req.headers().get("x-relay-shell").and_then(|h| h.to_str().ok());
        let (code, text) = shell(req.method().as_str(), req.uri().path(), token);
        return Ok(error_page(StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_REQUEST), text));
    }
    let admin = pins.admin_port.load(std::sync::atomic::Ordering::SeqCst);
    if admin == 0 {
        return Ok(error_page(StatusCode::SERVICE_UNAVAILABLE, "Relay is not running."));
    }
    // Taken before the request is split up: it resolves once the 101 below has gone to the webview.
    let upgrade = wants_websocket(&req).then(|| hyper::upgrade::on(&mut req));
    let (parts, body) = req.into_parts();
    let path = parts.uri.path_and_query().map_or("/", tauri::http::uri::PathAndQuery::as_str);
    let mut out = client.request(parts.method.clone(), format!("https://127.0.0.1:{admin}{path}"));
    for (name, value) in &parts.headers {
        if !HOP_BY_HOP.contains(&name.as_str()) {
            out = out.header(name, value);
        }
    }
    if upgrade.is_some() {
        // `connection` and `upgrade` are per hop, so this hop asks for the upgrade itself.
        out = out.header(CONNECTION, "upgrade").header(UPGRADE, "websocket");
    } else {
        let stream = body.into_data_stream().map_err(std::io::Error::other);
        out = out.body(reqwest::Body::wrap_stream(stream));
    }
    let resp = match out.send().await {
        Ok(r) => r,
        Err(_) => return Ok(error_page(StatusCode::BAD_GATEWAY, "Relay's panel could not be reached, or its certificate did not match.")),
    };
    let mut builder = Response::builder().status(resp.status());
    for (name, value) in resp.headers() {
        if HOP_BY_HOP.contains(&name.as_str()) {
            continue;
        }
        if name == SET_COOKIE {
            if let Ok(v) = value.to_str() {
                if let Ok(v) = HeaderValue::from_str(&plain_cookie(v)) {
                    builder = builder.header(SET_COOKIE, v);
                    continue;
                }
            }
        }
        builder = builder.header(name.clone(), value.clone());
    }
    if resp.status() == StatusCode::SWITCHING_PROTOCOLS {
        let bad = || error_page(StatusCode::BAD_GATEWAY, "Bad response.");
        let Some(upgrade) = upgrade else { return Ok(bad()) };
        let Ok(mut panel) = resp.upgrade().await else { return Ok(bad()) };
        tokio::spawn(async move {
            if let Ok(webview) = upgrade.await {
                let _ = tokio::io::copy_bidirectional(&mut TokioIo::new(webview), &mut panel).await;
            }
        });
        builder = builder.header(CONNECTION, "upgrade").header(UPGRADE, "websocket");
        let empty = http_body_util::Empty::new().map_err(|never| match never {}).boxed();
        return Ok(builder.body(empty).unwrap_or_else(|_| bad()));
    }
    let stream = resp.bytes_stream().map_ok(Frame::data).map_err(std::io::Error::other);
    Ok(builder.body(StreamBody::new(stream).boxed()).unwrap_or_else(|_| error_page(StatusCode::BAD_GATEWAY, "Bad response.")))
}

/// Start the proxy on a free loopback port; returns the port.
pub async fn start(pins: Arc<Pins>, shell: ShellRoutes) -> std::io::Result<u16> {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
    let port = listener.local_addr()?.port();
    let client = client(std::sync::Arc::clone(&pins))?;
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            let (pins, client, shell) = (std::sync::Arc::clone(&pins), client.clone(), std::sync::Arc::clone(&shell));
            tokio::spawn(async move {
                let svc = service_fn(move |req| forward(req, port, std::sync::Arc::clone(&pins), client.clone(), std::sync::Arc::clone(&shell)));
                let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), svc).with_upgrades().await;
            });
        }
    });
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_compare_without_separators_or_case() {
        assert_eq!(normalise("ab:CD:01"), "ABCD01");
        assert_eq!(normalise("ab cd 01"), "ABCD01");
    }

    #[test]
    fn only_the_pinned_certificate_is_accepted() {
        let pins = Arc::new(Pins::default());
        let verifier = PinVerifier::new(std::sync::Arc::clone(&pins));
        let cert = CertificateDer::from(vec![1u8, 2, 3, 4]);
        let name = ServerName::try_from("127.0.0.1").unwrap();
        let check = |v: &PinVerifier| v.verify_server_cert(&cert, &[], &name, &[], UnixTime::now());
        assert!(check(&verifier).is_err(), "nothing pinned yet: refuse");
        *pins.fingerprint.write().unwrap() = fingerprint_of(&[9, 9, 9]);
        assert!(check(&verifier).is_err(), "a different certificate: refuse");
        let formatted = fingerprint_of(&[1, 2, 3, 4]).as_bytes().chunks(2).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join(":");
        *pins.fingerprint.write().unwrap() = formatted;
        assert!(check(&verifier).is_ok(), "the pinned certificate, however the fingerprint is written");
    }

    #[test]
    fn sha256_of_nothing() {
        assert_eq!(fingerprint_of(b""), "E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855");
    }

    use std::sync::atomic::Ordering;

    use futures_util::{SinkExt, StreamExt};
    use tokio::net::TcpStream;
    use tokio_rustls::TlsAcceptor;
    use tokio_tungstenite::tungstenite::{
        client::IntoClientRequest,
        handshake::server::{ErrorResponse, Request as WsRequest, Response as WsResponse},
        Error as WsError, Message,
    };

    const PATIENCE: std::time::Duration = std::time::Duration::from_secs(5);

    /// A TLS WebSocket echo server with its own certificate. The first thing it sends is the `Host`,
    /// `Origin`, path and cookie it was asked with.
    async fn echo_panel() -> (u16, String) {
        let made = rcgen::generate_simple_self_signed(vec!["relay.local".to_string()]).unwrap();
        let cert = made.cert.der().clone();
        let key = rustls::pki_types::PrivateKeyDer::try_from(made.signing_key.serialize_der()).unwrap();
        let fingerprint = fingerprint_of(cert.as_ref());
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(ring_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Ok(tls) = acceptor.accept(stream).await else { return };
                    let mut asked = String::new();
                    let note = |req: &WsRequest, resp: WsResponse| -> Result<WsResponse, ErrorResponse> {
                        let h = |n: &str| req.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("-").to_string();
                        asked = format!("{} {} {} {}", h("host"), h("origin"), req.uri(), h("cookie"));
                        Ok(resp)
                    };
                    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tls, note).await else { return };
                    ws.send(Message::text(asked)).await.unwrap();
                    while let Some(Ok(m)) = ws.next().await {
                        if (m.is_text() || m.is_binary()) && ws.send(m).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        (port, fingerprint)
    }

    /// The proxy in front of an echo panel, pinned to `pin` or else to the panel's own certificate.
    async fn proxy_to_echo(pin: Option<String>) -> u16 {
        let (admin, fingerprint) = echo_panel().await;
        let pins = Arc::new(Pins::default());
        *pins.fingerprint.write().unwrap() = pin.unwrap_or(fingerprint);
        pins.admin_port.store(admin, Ordering::SeqCst);
        start(pins, Arc::new(|_, _, _| (404, ""))).await.unwrap()
    }

    /// The status the proxy refuses a WebSocket handshake with.
    async fn refused(port: u16, host: &str) -> u16 {
        let mut req = format!("ws://127.0.0.1:{port}/intercom/ws").into_client_request().unwrap();
        req.headers_mut().insert("host", host.parse().unwrap());
        let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        match tokio::time::timeout(PATIENCE, tokio_tungstenite::client_async(req, tcp)).await.unwrap() {
            Err(WsError::Http(r)) => r.status().as_u16(),
            other => panic!("not refused: {:?}", other.map(|(_, r)| r.status())),
        }
    }

    #[tokio::test]
    async fn a_websocket_echoes_through_the_proxy() {
        let port = proxy_to_echo(None).await;
        let origin = format!("http://127.0.0.1:{port}");
        let mut req = format!("ws://127.0.0.1:{port}/intercom/rtc?access_token=a.b.c").into_client_request().unwrap();
        req.headers_mut().insert("origin", origin.parse().unwrap());
        req.headers_mut().insert("cookie", "relay_admin=abc".parse().unwrap());
        let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        tokio::time::timeout(PATIENCE, async {
            let (mut ws, _) = tokio_tungstenite::client_async(req, tcp).await.expect("upgrades");
            let asked = ws.next().await.unwrap().unwrap();
            assert_eq!(asked.to_text().unwrap(), format!("127.0.0.1:{port} {origin} /intercom/rtc?access_token=a.b.c relay_admin=abc"));
            // Large enough to need many reads, so both directions are really streamed.
            for sent in [Message::text("hello"), Message::binary(vec![7u8; 200_000])] {
                ws.send(sent.clone()).await.unwrap();
                assert_eq!(ws.next().await.unwrap().unwrap(), sent);
            }
            ws.close(None).await.unwrap();
            while let Some(Ok(_)) = ws.next().await {}
        })
        .await
        .expect("answers in time");
    }

    #[tokio::test]
    async fn a_websocket_to_a_wrong_certificate_is_refused() {
        let port = proxy_to_echo(Some(fingerprint_of(b"another certificate"))).await;
        assert_eq!(refused(port, &format!("127.0.0.1:{port}")).await, 502);
    }

    #[tokio::test]
    async fn a_websocket_with_a_wrong_host_is_refused() {
        let port = proxy_to_echo(None).await;
        assert_eq!(refused(port, &format!("evil.example:{port}")).await, 421);
    }

    #[test]
    fn cookies_lose_only_secure() {
        assert_eq!(plain_cookie("relay_admin=abc; HttpOnly; SameSite=strict; Secure; Max-Age=5"),
                   "relay_admin=abc; HttpOnly; SameSite=strict; Max-Age=5");
        assert_eq!(plain_cookie("a=Secure"), "a=Secure");
    }
}

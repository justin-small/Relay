//! Web push for the crew page (`webpush.py`, #228), on `ring` alone: a VAPID signature (RFC 8292) and the aes128gcm message encryption (RFC 8291).
//!
//! A subscription's endpoint is typed by whoever is signed in, so Relay only ever posts to the push services that browsers use ([`ALLOWED_HOSTS`]), over
//! HTTPS, and follows no redirect: otherwise a crew account could make Relay call any address on the network.

use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use http_body_util::{BodyExt, Full};
use relay_core::future::BoxFuture;
use relay_core::Net;
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use ring::{aead, agreement, hkdf};
use serde_json::Value;

/// The browsers' push services: Chrome and Edge (FCM, Windows), Firefox (Mozilla), Safari (Apple).
pub const ALLOWED_HOSTS: [&str; 5] = ["fcm.googleapis.com", "updates.push.services.mozilla.com", "push.apple.com", "notify.windows.com", "push.services.mozilla.com"];
/// VAPID needs one; it names no real person.
pub const SUBJECT: &str = "mailto:relay@example.com";
pub const TTL_S: u64 = 120;
pub const TIMEOUT: Duration = Duration::from_secs(6);
pub const RECORD_SIZE: u32 = 4096;
pub const MAX_PAYLOAD: usize = 3000;
/// The traffic class the push goes out on (the operator may give it its own network port).
pub const TRAFFIC: &str = "crew.push";

pub fn b64e(raw: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(raw)
}

pub fn b64d(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).ok()
}

/// An https address on one of the browsers' push services, with no credentials or odd port.
pub fn allowed(endpoint: &Value) -> bool {
    let Some(text) = endpoint.as_str().filter(|e| e.chars().count() <= 1000) else { return false };
    let Ok(u) = url::Url::parse(text) else { return false };
    let host = u.host_str().unwrap_or("").to_lowercase();
    u.scheme() == "https" && u.username().is_empty() && u.password().is_none() && u.port().is_none_or(|p| p == 443) && !host.is_empty() && ALLOWED_HOSTS.iter().any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

// ------------------------------------------------------------------------------------------------------------ the VAPID key
/// The key that signs pushes, with its public half as phones subscribe with it.
pub struct VapidKey {
    pair: EcdsaKeyPair,
    pkcs8: Vec<u8>,
}

impl VapidKey {
    pub fn generate() -> Option<Self> {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).ok()?.as_ref().to_vec();
        Self::from_der(&pkcs8)
    }

    fn from_der(der: &[u8]) -> Option<Self> {
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, der, &SystemRandom::new()).ok()?;
        Some(Self { pair, pkcs8: der.to_vec() })
    }

    /// From a PEM `PRIVATE KEY`, or `None` when it is not one this can read (a new key is made and phones subscribe again).
    pub fn from_pem(pem: &str) -> Option<Self> {
        let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
        let der = base64::engine::general_purpose::STANDARD.decode(body.trim()).ok()?;
        Self::from_der(&der)
    }

    pub fn to_pem(&self) -> String {
        let b64 = base64::engine::general_purpose::STANDARD.encode(&self.pkcs8);
        let lines: Vec<&str> = b64.as_bytes().chunks(64).filter_map(|c| std::str::from_utf8(c).ok()).collect();
        format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", lines.join("\n"))
    }

    /// The uncompressed point, 65 bytes: what a phone's `applicationServerKey` is.
    pub fn public_bytes(&self) -> Vec<u8> {
        self.pair.public_key().as_ref().to_vec()
    }

    /// The Authorization value (RFC 8292): a short-lived ES256 token naming the push service.
    pub fn header(&self, endpoint: &str, now: u64) -> Option<String> {
        let u = url::Url::parse(endpoint).ok()?;
        let aud = format!("{}://{}", u.scheme(), u.host_str()?.to_owned() + &u.port().map(|p| format!(":{p}")).unwrap_or_default());
        let head = b64e(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = serde_json::json!({"aud": aud, "exp": now + 12 * 3600, "sub": SUBJECT});
        let body = b64e(claims.to_string().as_bytes());
        let sig = self.pair.sign(&SystemRandom::new(), format!("{head}.{body}").as_bytes()).ok()?;
        Some(format!("vapid t={head}.{body}.{}, k={}", b64e(sig.as_ref()), b64e(&self.public_bytes())))
    }
}

// ----------------------------------------------------------------------------------------------------------------- encrypting
struct Len(usize);

impl hkdf::KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}

fn expand(prk: &hkdf::Prk, info: &[u8], out: &mut [u8]) -> Option<()> {
    prk.expand(&[info], Len(out.len())).ok()?.fill(out).ok()
}

/// The content-encryption key and nonce for one message (RFC 8291 section 3.4), from the ECDH secret both sides share.
pub fn derive(shared: &[u8], auth_secret: &[u8], ua_public: &[u8], as_public: &[u8], salt: &[u8]) -> Option<([u8; 16], [u8; 12])> {
    let key_info = [b"WebPush: info\0".as_slice(), ua_public, as_public].concat();
    let mut ikm = [0u8; 32];
    expand(&hkdf::Salt::new(hkdf::HKDF_SHA256, auth_secret).extract(shared), &key_info, &mut ikm)?;
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(&ikm);
    let (mut cek, mut nonce) = ([0u8; 16], [0u8; 12]);
    expand(&prk, b"Content-Encoding: aes128gcm\0", &mut cek)?;
    expand(&prk, b"Content-Encoding: nonce\0", &mut nonce)?;
    Some((cek, nonce))
}

/// The record for a message once the keys are known: the plaintext, `0x02` to end the only record, sealed.
pub fn seal(cek: &[u8; 16], nonce: [u8; 12], plaintext: &[u8]) -> Option<Vec<u8>> {
    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, cek).ok()?);
    let mut buf = plaintext.to_vec();
    buf.push(2);
    key.seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), aead::Aad::empty(), &mut buf).ok()?;
    Some(buf)
}

/// The aes128gcm body for one subscription (RFC 8291): salt, record size, sender key, then the ciphertext. A fresh sender key and salt every time.
pub fn encrypt(plaintext: &[u8], ua_public: &[u8], auth_secret: &[u8]) -> Option<Vec<u8>> {
    let rng = SystemRandom::new();
    let as_private = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).ok()?;
    let as_public = as_private.compute_public_key().ok()?.as_ref().to_vec();
    let mut salt = [0u8; 16];
    rng.fill(&mut salt).ok()?;
    let (cek, nonce) = agreement::agree_ephemeral(as_private, &agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, ua_public), |shared| derive(shared, auth_secret, ua_public, &as_public, &salt)).ok()??;
    let sealed = seal(&cek, nonce, plaintext)?;
    let mut body = salt.to_vec();
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(u8::try_from(as_public.len()).ok()?);
    body.extend_from_slice(&as_public);
    body.extend_from_slice(&sealed);
    Some(body)
}

// ------------------------------------------------------------------------------------------------------------------ sending
/// What came of one push.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    /// The push service says this subscription no longer exists (404 or 410): forget it.
    Gone,
    Failed(String),
}

/// One POST to a push service: the endpoint, the headers and the body, answered with the status. A test hands one that records what it was given
/// (the network stack is the seam a test cannot reach).
pub type Sender = Arc<dyn Fn(String, Vec<(&'static str, String)>, Vec<u8>) -> BoxFuture<'static, Result<u16, String>> + Send + Sync>;

/// Push `payload` to one subscription `{endpoint, p256dh, auth}`.
pub async fn send(key: &VapidKey, endpoint: &str, p256dh: &str, auth: &str, payload: &Value, sender: &Sender, now: u64) -> Outcome {
    if !allowed(&Value::String(endpoint.to_owned())) {
        return Outcome::Gone;
    }
    let data = payload.to_string();
    if data.len() > MAX_PAYLOAD {
        return Outcome::Failed("too large".into());
    }
    let (Some(ua), Some(secret)) = (b64d(p256dh), b64d(auth)) else { return Outcome::Failed("keys".into()) };
    let (Some(body), Some(authorization)) = (encrypt(data.as_bytes(), &ua, &secret), key.header(endpoint, now)) else { return Outcome::Failed("encrypt".into()) };
    let headers = vec![("authorization", authorization), ("content-encoding", "aes128gcm".into()), ("content-type", "application/octet-stream".into()), ("ttl", TTL_S.to_string()), ("urgency", "high".into())];
    match sender(endpoint.to_owned(), headers, body).await {
        Ok(404 | 410) => Outcome::Gone,
        Ok(s) if (200..300).contains(&s) => Outcome::Sent,
        Ok(s) => Outcome::Failed(s.to_string()),
        Err(e) => Outcome::Failed(e),
    }
}

fn tls() -> tokio_rustls::TlsConnector {
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map(|b| b.with_root_certificates(roots).with_no_client_auth());
    // The ring provider supports the default versions, so this cannot fail; an empty config would refuse every connection.
    tokio_rustls::TlsConnector::from(Arc::new(config.unwrap_or_else(|_| unreachable!("ring supports the default protocol versions"))))
}

/// The real sender: HTTPS to the push service through the port the operator chose for `crew.push`, following no redirect.
pub fn over_net(net: Net) -> Sender {
    Arc::new(move |endpoint, headers, body| {
        let net = net.clone();
        Box::pin(async move { tokio::time::timeout(TIMEOUT, post(&net, &endpoint, headers, body)).await.map_err(|_| "timeout".to_owned())? })
    })
}

async fn post(net: &Net, endpoint: &str, headers: Vec<(&'static str, String)>, body: Vec<u8>) -> Result<u16, String> {
    let u = url::Url::parse(endpoint).map_err(|_| "endpoint".to_owned())?;
    let host = u.host_str().ok_or("endpoint")?.to_owned();
    let tcp = net.connect_tcp(TRAFFIC, &host, 443, TIMEOUT).await.map_err(|_| "connect".to_owned())?;
    let name = rustls::pki_types::ServerName::try_from(host.clone()).map_err(|_| "name".to_owned())?;
    let stream = tls().connect(name, tcp).await.map_err(|_| "tls".to_owned())?;
    let (mut sender, conn) = hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream)).await.map_err(|_| "http".to_owned())?;
    tokio::spawn(conn);
    let mut req = hyper::Request::post(u.path().to_owned() + &u.query().map(|q| format!("?{q}")).unwrap_or_default()).header("host", host);
    for (k, v) in headers {
        req = req.header(k, v);
    }
    let res = sender.send_request(req.body(Full::new(bytes::Bytes::from(body))).map_err(|_| "request".to_owned())?).await.map_err(|_| "http".to_owned())?;
    let status = res.status().as_u16();
    let _ = res.into_body().collect().await;
    Ok(status)
}

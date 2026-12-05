//! Fetching livekit-server once (`livekit.py`'s `download`, #238). LiveKit publishes Linux and Windows builds only, so on a Mac the operator supplies it.
//!
//! The pinned release is held in memory and its SHA-256 checked before any of it is read, and only the one member named `livekit-server` is written, so
//! nothing else in the archive can land on disk. The sockets come from `Net`, under a class of their own: the media port may have no internet.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::Request;
use hyper_util::rt::TokioIo;
use relay_core::Net;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::TlsConnector;

pub const VERSION: &str = "1.13.11";
pub const TRAFFIC: &str = "intercom.download";
pub const MAX_DOWNLOAD: usize = 60 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(60);
const WHOLE: Duration = Duration::from_secs(300);
const REDIRECTS: usize = 5;

pub const NOT_FETCHED: &str = "Could not download LiveKit. Check the internet connection, then switch intercom on again.";
pub const WRONG_SUM: &str = "The LiveKit download did not match its checksum, so it was thrown away.";
pub const NOT_INSIDE: &str = "The LiveKit download did not hold livekit-server.";

#[cfg(windows)]
pub const EXE: &str = "livekit-server.exe";
#[cfg(not(windows))]
pub const EXE: &str = "livekit-server";

/// One archive to fetch: where it is, and its SHA-256 from the release's checksums.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub url: String,
    pub sha256: String,
}

/// The release for a system (`std::env::consts::OS`, `ARCH`), or `None` where LiveKit publishes none.
pub fn asset_for(os: &str, arch: &str) -> Option<Asset> {
    let (name, sha256) = match (os, arch) {
        ("linux", "x86_64") => ("linux_amd64.tar.gz", "1e9ee90ca301e1842b2887fc77cb122759756a9c8aeb4334ee91de3325ec43fb"),
        ("linux", "aarch64") => ("linux_arm64.tar.gz", "2af6ce091d6b3c79d1677f8ff1bbb91a8007f40b2325c059b52d38383c0830b6"),
        ("windows", "x86_64") => ("windows_amd64.zip", "5d071ea43339f0140d24a66f0b2ff8a7bf6c4d0dceb19b30abca835670213667"),
        ("windows", "aarch64") => ("windows_arm64.zip", "47ebfaa1ef6de546bf17a6699d4d9be59693bd5c3ffbec14d0749bd396ea3875"),
        _ => return None,
    };
    Some(Asset { url: format!("https://github.com/livekit/livekit/releases/download/v{VERSION}/livekit_{VERSION}_{name}"), sha256: sha256.to_owned() })
}

pub fn asset() -> Option<Asset> {
    asset_for(std::env::consts::OS, std::env::consts::ARCH)
}

/// Fetch, check and unpack `asset` into `folder`; the path of the program. The error is a fixed sentence.
pub async fn download(net: &Net, asset: &Asset, folder: &Path) -> Result<PathBuf, &'static str> {
    let blob = tokio::time::timeout(WHOLE, fetch(net, &asset.url)).await.ok().flatten().ok_or(NOT_FETCHED)?;
    let sum: String = ring::digest::digest(&ring::digest::SHA256, &blob).as_ref().iter().map(|b| format!("{b:02x}")).collect();
    if sum != asset.sha256 {
        return Err(WRONG_SUM);
    }
    let (zipped, folder) = (asset.url.ends_with(".zip"), folder.to_owned());
    tokio::task::spawn_blocking(move || install(zipped, &blob, &folder)).await.map_err(|_| NOT_INSIDE)?
}

fn install(zipped: bool, blob: &[u8], folder: &Path) -> Result<PathBuf, &'static str> {
    let program = extract(zipped, blob).ok_or(NOT_INSIDE)?;
    let (tmp, done) = (folder.join(".livekit-part"), folder.join(EXE));
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(folder)?;
        std::fs::write(&tmp, &program)?;
        #[cfg(unix)]
        std::fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        std::fs::rename(&tmp, &done)
    };
    write().map_err(|_| {
        std::fs::remove_file(&tmp).ok();
        "LiveKit could not be saved on this computer."
    })?;
    tracing::info!("intercom: livekit-server {VERSION} installed");
    Ok(done)
}

fn read_bounded(from: impl Read) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    from.take(MAX_DOWNLOAD as u64 * 3 + 1).read_to_end(&mut out).ok()?;
    (out.len() <= MAX_DOWNLOAD * 3).then_some(out)
}

fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or("")
}

/// The livekit-server file from a `.tar.gz` or `.zip`, by exact base name; nothing else is read.
pub fn extract(zipped: bool, blob: &[u8]) -> Option<Vec<u8>> {
    if zipped {
        let mut archive = zip::ZipArchive::new(Cursor::new(blob)).ok()?;
        for at in 0..archive.len() {
            let file = archive.by_index(at).ok()?;
            if file.is_file() && file.name().is_ok_and(|n| base_name(&n) == EXE) {
                return read_bounded(file);
            }
        }
        return None;
    }
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(blob));
    for entry in archive.entries().ok()? {
        let entry = entry.ok()?;
        if entry.header().entry_type().is_file() && entry.path().ok()?.file_name().is_some_and(|n| n == EXE) {
            return read_bounded(entry);
        }
    }
    None
}

fn tls() -> Option<TlsConnector> {
    let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let config = ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Some(TlsConnector::from(Arc::new(config)))
}

enum Answer {
    Body(Bytes),
    Moved(String),
}

async fn get<S>(io: S, host: &str, path: &str) -> Option<Answer>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(io)).await.ok()?;
    let driver = tokio::spawn(connection);
    let request = Request::get(path).header("Host", host).header("User-Agent", "Relay").header("Connection", "close").body(Empty::<Bytes>::new()).ok()?;
    let response = sender.send_request(request).await.ok()?;
    let answer = match response.status().as_u16() {
        200 => Limited::new(response.into_body(), MAX_DOWNLOAD).collect().await.ok().map(|b| Answer::Body(b.to_bytes())),
        301 | 302 | 303 | 307 | 308 => response.headers().get("location").and_then(|v| v.to_str().ok()).map(|v| Answer::Moved(v.to_owned())),
        _ => None,
    };
    driver.abort();
    answer
}

/// `(https, host, port, path with query)`.
fn parts(url: &str) -> Option<(bool, String, u16, String)> {
    let (https, rest) = match url.split_once("://")? {
        ("https", r) => (true, r),
        ("http", r) => (false, r),
        _ => return None,
    };
    let (authority, path) = rest.find('/').map_or((rest, "/"), |at| rest.split_at(at));
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (authority, if https { 443 } else { 80 }),
    };
    (!host.is_empty()).then(|| (https, host.to_owned(), port, path.to_owned()))
}

/// GET `url`, following redirects (GitHub sends a release to another host). A redirect never leaves https.
async fn fetch(net: &Net, url: &str) -> Option<Bytes> {
    let mut url = url.to_owned();
    let secure = url.starts_with("https://");
    for _ in 0..=REDIRECTS {
        let (https, host, port, path) = parts(&url)?;
        if secure && !https {
            return None;
        }
        let tcp = net.connect_tcp(TRAFFIC, &host, port, TIMEOUT).await.ok()?;
        let answer = if https {
            let name = ServerName::try_from(host.clone()).ok()?;
            get(tls()?.connect(name, tcp).await.ok()?, &host, &path).await?
        } else {
            get(tcp, &host, &path).await?
        };
        match answer {
            Answer::Body(body) => return Some(body),
            Answer::Moved(to) => url = to,
        }
    }
    None
}

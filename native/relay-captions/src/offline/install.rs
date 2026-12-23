//! What the offline engine is made of, and fetching it once (#935): a pinned `parakeet.cpp` server and one model, each checked
//! against its SHA-256 before it is used. Downloads go to a part file as they arrive, so a model is never held in memory.

use std::io::{Cursor, Read, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use relay_core::http::{Method, Request};
use relay_core::Net;
use tokio::io::AsyncWriteExt as _;

pub const ENGINE_VERSION: &str = "0.6.1";
const MODELS_AT: &str = "https://huggingface.co/mudler/parakeet-cpp-gguf/resolve/07a08a3a405d20c5434b9a1442f6e6cf571f57ad";
const HEADER_TIMEOUT: Duration = Duration::from_secs(30);
const STALLED_AFTER: Duration = Duration::from_secs(60);
const REDIRECTS: usize = 5;
const MAX_ENGINE: u64 = 40 * 1024 * 1024;

pub const NOT_FETCHED: &str = "The download failed. Check the internet connection and try again.";
pub const WRONG_SUM: &str = "The download did not match its checksum, so it was thrown away.";
pub const NOT_SAVED: &str = "The download could not be saved on this computer.";
pub const NOT_INSIDE: &str = "The engine download did not hold the program.";
pub const UNSUPPORTED: &str = "Offline captions are not available for this kind of computer.";

#[cfg(windows)]
pub const ENGINE_EXE: &str = "parakeet-server.exe";
#[cfg(not(windows))]
pub const ENGINE_EXE: &str = "parakeet-server";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: &'static str,
    pub label: &'static str,
    pub file: &'static str,
    pub sha256: &'static str,
    pub size: u64,
}

/// The mid-size model. Redux takes about a minute a phrase on the Windows build of the engine, so Windows gets Ultra.
#[cfg(not(windows))]
const MID_SIZE: Model = Model {
    id: "parakeet-redux",
    label: "Parakeet Redux (mid-size computer)",
    file: "redux-packed.gguf",
    sha256: "574614b9a4d9f72ab202877a7ad6a1f4bf819dd1d27b9d42dfe8cd429fcebdd5",
    size: 213_319_296,
};
#[cfg(windows)]
const MID_SIZE: Model = Model {
    id: "parakeet-ultra",
    label: "Parakeet Ultra (mid-size computer)",
    file: "ultra-q8_0.gguf",
    sha256: "c2fb452a9df468a141012b01c8c168a25ce93f710897c7de6e353c6cc250986a",
    size: 941_517_728,
};

/// The models on offer, the default first. Chosen from the spike in `docs/stt-offline-models-spike.md`.
pub const MODELS: [Model; 2] = [
    MID_SIZE,
    Model {
        id: "parakeet-tdt-ctc-110m",
        label: "Parakeet TDT-CTC 110M (low-powered computer, English)",
        file: "tdt_ctc-110m-q8_0.gguf",
        sha256: "614feee3a990cf0e672b0314f4da0c80ae8da9094507f5ccb7c42e43b5fc5a12",
        size: 177_796_224,
    },
];

pub fn model(id: &str) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.id == id)
}

/// The model a setting names: this computer's default when it names none that is offered here.
pub fn chosen(id: Option<&str>) -> &'static Model {
    id.and_then(model).unwrap_or(&MODELS[0])
}

/// A file to fetch and the SHA-256 it must have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub url: String,
    pub sha256: String,
}

/// The engine release for a system (`std::env::consts::OS`, `ARCH`).
pub fn engine_asset(os: &str, arch: &str) -> Option<Asset> {
    let (name, sha256) = match (os, arch) {
        ("linux", "x86_64") => ("linux-cpu-x64.tar.gz", "cce60d122ab72e1068cd0d164e54a21655a0b83f1b9c21befc20124f5a972c10"),
        ("linux", "aarch64") => ("linux-cpu-arm64.tar.gz", "85b6dafce8a984d0971d94865da5e2e50e111604fb6e7030f5b599dc2616c8db"),
        ("macos", "x86_64") => ("macos-cpu-x64.tar.gz", "82392069ea091c896dcf86fb5d86f20d107c71f6bad4b9e79a114523d98fb643"),
        ("macos", "aarch64") => ("macos-metal-arm64.tar.gz", "bc97b5e6253e928d1127f48f08242324317495ef8708e31db1e09b9537d1bb74"),
        ("windows", "x86_64") => ("win-cpu-x64.zip", "d74b4e857f75f91ae215c5e91ec42bf15ec84ed3a369423c134dbd6422243ed8"),
        _ => return None,
    };
    let url = format!("https://github.com/mudler/parakeet.cpp/releases/download/v{ENGINE_VERSION}/parakeet-v{ENGINE_VERSION}-bin-{name}");
    Some(Asset { url, sha256: sha256.to_owned() })
}

pub fn model_asset(m: &Model) -> Asset {
    Asset { url: format!("{MODELS_AT}/{}", m.file), sha256: m.sha256.to_owned() }
}

pub fn engine_path(dir: &Path) -> PathBuf {
    dir.join(format!("engine-{ENGINE_VERSION}")).join(ENGINE_EXE)
}

pub fn model_path(dir: &Path, m: &Model) -> PathBuf {
    dir.join(m.file)
}

/// The library Talkback's speaker labels run in.
#[cfg(windows)]
pub const LIBRARY: &str = "parakeet.dll";
#[cfg(target_os = "macos")]
pub const LIBRARY: &str = "libparakeet.dylib";
#[cfg(not(any(windows, target_os = "macos")))]
pub const LIBRARY: &str = "libparakeet.so";

/// The speaker model as downloaded, in bytes.
pub const DIAR_MODEL_SIZE: u64 = 108_674_112;

/// The library release for a system, where there is one.
pub fn library_asset(os: &str, arch: &str) -> Option<Asset> {
    let (_, _, name, sha256) = super::pins::LIBRARIES.iter().find(|(o, a, _, _)| (*o, *a) == (os, arch))?;
    let url = format!("https://github.com/mudler/parakeet.cpp/releases/download/v{ENGINE_VERSION}/parakeet-v{ENGINE_VERSION}-lib-{name}");
    Some(Asset { url, sha256: (*sha256).to_owned() })
}

pub fn diar_model_asset() -> Asset {
    Asset { url: super::pins::DIAR_MODEL_URL.to_owned(), sha256: super::pins::DIAR_MODEL_SHA256.to_owned() }
}

pub fn library_path(dir: &Path) -> PathBuf {
    dir.join(format!("engine-{ENGINE_VERSION}")).join(LIBRARY)
}

pub fn diar_model_path(dir: &Path) -> PathBuf {
    dir.join("nemotron-3-diarization-q8_0.gguf")
}

/// Whether the file at `path` is there and whole: `size` bytes. A download cut short or a damaged disk leaves fewer.
pub fn complete(path: &Path, size: u64) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == size)
}

/// [`download`] `asset` to `to` unless a whole copy of `size` bytes is already there.
pub async fn ensure(net: &Net, class: &str, asset: &Asset, to: &Path, size: u64, progress: &(dyn Fn(u64) + Send + Sync)) -> Result<(), &'static str> {
    if complete(to, size) {
        return Ok(());
    }
    download(net, class, asset, to, size, progress).await
}

/// GET `asset` into `to`, following redirects that never leave https, refusing more than `limit` bytes and a wrong checksum.
/// `progress` is told the bytes so far.
pub async fn download(net: &Net, class: &str, asset: &Asset, to: &Path, limit: u64, progress: &(dyn Fn(u64) + Send + Sync)) -> Result<(), &'static str> {
    let part = to.with_extension("part");
    let got = fetch(net, class, asset, &part, limit, progress).await;
    match got {
        Ok(()) => tokio::fs::rename(&part, to).await.map_err(|_| NOT_SAVED),
        Err(e) => {
            tokio::fs::remove_file(&part).await.ok();
            Err(e)
        }
    }
}

async fn fetch(net: &Net, class: &str, asset: &Asset, part: &Path, limit: u64, progress: &(dyn Fn(u64) + Send + Sync)) -> Result<(), &'static str> {
    let secure = asset.url.starts_with("https://");
    let mut url = url::Url::parse(&asset.url).map_err(|_| NOT_FETCHED)?;
    for _ in 0..=REDIRECTS {
        if secure && url.scheme() != "https" {
            return Err(NOT_FETCHED);
        }
        let request = Request::new(Method::GET, url.as_str(), HEADER_TIMEOUT, 0).map_err(|_| NOT_FETCHED)?.header("User-Agent", "Relay");
        let mut reply = net.open(class, request).await.map_err(|_| NOT_FETCHED)?;
        match reply.status {
            200 => {
                if let Some(folder) = part.parent() {
                    tokio::fs::create_dir_all(folder).await.map_err(|_| NOT_SAVED)?;
                }
                let mut file = tokio::fs::File::create(part).await.map_err(|_| NOT_SAVED)?;
                let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
                let mut size = 0_u64;
                while let Some(chunk) = reply.body.chunk_within(STALLED_AFTER).await.map_err(|_| NOT_FETCHED)? {
                    size = size.saturating_add(chunk.len() as u64);
                    if size > limit {
                        return Err(WRONG_SUM);
                    }
                    hash.update(&chunk);
                    file.write_all(&chunk).await.map_err(|_| NOT_SAVED)?;
                    progress(size);
                }
                file.flush().await.map_err(|_| NOT_SAVED)?;
                // On the disk before it takes the finished name, or a power cut can leave that name on a short file.
                file.sync_all().await.map_err(|_| NOT_SAVED)?;
                let sum: String = hash.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
                return if sum == asset.sha256 { Ok(()) } else { Err(WRONG_SUM) };
            }
            301 | 302 | 303 | 307 | 308 => {
                let next = reply.headers.get("location").and_then(|v| v.to_str().ok()).ok_or(NOT_FETCHED)?;
                url = url.join(next).map_err(|_| NOT_FETCHED)?;
            }
            _ => return Err(NOT_FETCHED),
        }
    }
    Err(NOT_FETCHED)
}

/// Write the engine program, and nothing else, out of its release archive.
pub fn unpack(zipped: bool, archive: &Path, dir: &Path) -> Result<(), &'static str> {
    unpack_to(zipped, archive, &engine_path(dir), ENGINE_EXE)
}

/// Write the file called `name` in the archive, and nothing else, to `done`.
pub fn unpack_to(zipped: bool, archive: &Path, done: &Path, name: &str) -> Result<(), &'static str> {
    let blob = std::fs::read(archive).map_err(|_| NOT_SAVED)?;
    let program = extract_named(zipped, &blob, name).ok_or(NOT_INSIDE)?;
    let tmp = done.with_extension("part");
    let write = || -> std::io::Result<()> {
        if let Some(folder) = done.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(&program)?;
        file.sync_all()?;
        drop(file);
        #[cfg(unix)]
        std::fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        std::fs::rename(&tmp, done)
    };
    write().map_err(|_| {
        std::fs::remove_file(&tmp).ok();
        NOT_SAVED
    })
}

fn read_bounded(from: impl Read) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    from.take(MAX_ENGINE + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= MAX_ENGINE).then_some(out)
}

fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or("")
}

/// The engine program from a `.tar.gz` or `.zip`, by exact base name.
pub fn extract(zipped: bool, blob: &[u8]) -> Option<Vec<u8>> {
    extract_named(zipped, blob, ENGINE_EXE)
}

fn extract_named(zipped: bool, blob: &[u8], name: &str) -> Option<Vec<u8>> {
    if zipped {
        let mut archive = zip::ZipArchive::new(Cursor::new(blob)).ok()?;
        for at in 0..archive.len() {
            let file = archive.by_index(at).ok()?;
            if file.is_file() && file.name().is_ok_and(|n| base_name(&n) == name) {
                return read_bounded(file);
            }
        }
        return None;
    }
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(blob));
    for entry in archive.entries().ok()? {
        let entry = entry.ok()?;
        if entry.header().entry_type().is_file() && entry.path().ok()?.file_name().is_some_and(|n| n == name) {
            return read_bounded(entry);
        }
    }
    None
}

/// The largest engine archive accepted.
pub const fn engine_limit() -> u64 {
    MAX_ENGINE
}

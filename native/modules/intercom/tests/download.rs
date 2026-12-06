#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Fetching livekit-server: what is accepted, what is thrown away, and that only the one program in the archive lands on disk.

mod common;

use std::io::Write;

use axum::http::header::LOCATION;
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use relay_core::Net;
use relay_module_intercom::download::{asset_for, download, extract, Asset, EXE, NOT_FETCHED, NOT_INSIDE, WRONG_SUM};

fn tar_gz(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for (name, data) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_cksum();
        builder.append_data(&mut header, name, *data).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

fn zipped(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in entries {
        writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn sum(data: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, data).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn only_the_systems_livekit_publishes_for_have_a_download() {
    for (os, arch) in [("linux", "x86_64"), ("linux", "aarch64"), ("windows", "x86_64"), ("windows", "aarch64")] {
        let a = asset_for(os, arch).unwrap();
        assert!(a.url.starts_with("https://github.com/livekit/livekit/releases/download/v"), "{}", a.url);
        assert_eq!((a.sha256.len(), a.url.ends_with(".zip")), (64, os == "windows"), "{os} {arch}");
    }
    assert_eq!(asset_for("macos", "aarch64"), None);
}

#[test]
fn only_the_program_is_taken_from_the_archive() {
    let entries: &[(&str, &[u8])] = &[("LICENSE", b"words"), ("bin/not-livekit-server-x", b"no"), (EXE, b"program")];
    assert_eq!(extract(false, &tar_gz(entries)).as_deref(), Some(&b"program"[..]));
    assert_eq!(extract(true, &zipped(entries)).as_deref(), Some(&b"program"[..]));
    assert_eq!(extract(false, &tar_gz(&entries[..2])), None);
    assert_eq!(extract(true, &zipped(&entries[..2])), None);
    assert_eq!(extract(false, b"not an archive"), None);
    assert_eq!(extract(true, b"not an archive"), None);
}

/// A server that sends the release elsewhere, as GitHub does.
async fn site(archive: Vec<u8>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let to = format!("{base}/file");
    let router = Router::new()
        .route("/release.tar.gz", get(move || async move { (StatusCode::FOUND, [(LOCATION, to)]) }))
        .route("/file", get(move || async move { archive }));
    tokio::spawn(async move { axum::serve(listener, router).await.ok() });
    base
}

#[tokio::test]
async fn a_download_that_matches_its_sum_is_installed_and_any_other_leaves_nothing() {
    let archive = tar_gz(&[(EXE, b"program")]);
    let (net, base) = (Net::unrouted(), site(archive.clone()).await);
    let url = format!("{base}/release.tar.gz");
    let folder = common::folder();

    let wrong = Asset { url: url.clone(), sha256: sum(b"something else") };
    assert_eq!(download(&net, &wrong, &folder).await, Err(WRONG_SUM));
    let gone = Asset { url: format!("{base}/nothing"), sha256: sum(&archive) };
    assert_eq!(download(&net, &gone, &folder).await, Err(NOT_FETCHED));
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);

    let right = Asset { url, sha256: sum(&archive) };
    let path = download(&net, &right, &folder).await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"program");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o755);
}

#[tokio::test]
async fn an_archive_without_the_program_is_refused() {
    let archive = tar_gz(&[("README", b"hello")]);
    let url = format!("{}/release.tar.gz", site(archive.clone()).await);
    let folder = common::folder();
    assert_eq!(download(&Net::unrouted(), &Asset { url, sha256: sum(&archive) }, &folder).await, Err(NOT_INSIDE));
}

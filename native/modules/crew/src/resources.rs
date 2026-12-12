//! Crew resources per position (`resources.py`, #233): files, links and embedded pages for a Planning Center team or for everyone. A person sees the
//! resources for the teams they serve on today plus the all-crew ones. Operators, and team leads for their own position, add and remove them.
//!
//! Files are kept on the Relay host under random names; the type is decided from the file's first bytes (and, for an Office file, from the entries inside
//! it), never from its name; the size is capped. An embedded page is only shown for a host on the allow-list in the crew settings.

use std::path::{Path, PathBuf};

use http_body_util::BodyExt;
use relay_core::caps::{Directory, LinkTrack};
use relay_core::text::squeeze;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use tokio::io::AsyncWriteExt;

use crate::checklists::{external_id, PICK, POSITION_MAX};
use crate::plan;
use crate::refs::{clean_pick, flags};
use crate::settings::host_ok;
use crate::store::{Invalid, Result};

pub const MB: u64 = 1024 * 1024;
pub const FILE_LIMIT: u64 = 25 * MB;
pub const TITLE_MAX: usize = 80;
pub const URL_MAX: usize = 500;
pub const PER_POSITION_MAX: i64 = 100;
pub const TOTAL_MAX: i64 = 400;
pub const NOT_ALLOWED: &str = "That file type is not allowed. Use PDF, PNG, JPEG, WebP, GIF, plain text, or Word, Excel or PowerPoint files.";

type Dir<'a> = Option<&'a dyn Directory>;

/// extension -> (mime type, shown in the browser?)
pub fn kind_of(ext: &str) -> Option<(&'static str, bool)> {
    Some(match ext {
        "pdf" => ("application/pdf", true),
        "png" => ("image/png", true),
        "jpg" => ("image/jpeg", true),
        "webp" => ("image/webp", true),
        "gif" => ("image/gif", true),
        "txt" => ("text/plain; charset=utf-8", true),
        "docx" => ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", false),
        "xlsx" => ("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", false),
        "pptx" => ("application/vnd.openxmlformats-officedocument.presentationml.presentation", false),
        _ => return None,
    })
}

pub fn folder() -> PathBuf {
    relay_core::paths::state_dir().join("crew").join("resources")
}

/// Whether `name` is a name this module made: 32 hex digits, a dot and an allowed extension (`STORED_RE`).
pub fn stored_name_ok(name: &str) -> bool {
    let Some((stem, ext)) = name.split_once('.') else { return false };
    stem.len() == 32 && stem.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) && kind_of(ext).is_some()
}

/// The file names inside a zip, read from its central directory (no crate: only the names are needed).
fn zip_names(data: &[u8]) -> Option<Vec<String>> {
    let end = data.len().checked_sub(22)?;
    let lo = end.saturating_sub(65_535);
    let eocd = (lo..=end).rev().find(|&i| data[i..].starts_with(b"PK\x05\x06"))?;
    let le16 = |at: usize| data.get(at..at + 2).map(|b| usize::from(u16::from_le_bytes([b[0], b[1]])));
    let le32 = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let (count, mut at) = (le16(eocd + 10)?, le32(eocd + 16)?);
    let mut names = Vec::new();
    for _ in 0..count {
        if !data.get(at..)?.starts_with(b"PK\x01\x02") {
            return None;
        }
        let (n, extra, comment) = (le16(at + 28)?, le16(at + 30)?, le16(at + 32)?);
        names.push(String::from_utf8_lossy(data.get(at + 46..at + 46 + n)?).into_owned());
        at += 46 + n + extra + comment;
    }
    Some(names)
}

/// The extension for a stored file, from its content (`head` is its first 8 KB, `whole` all of it for a zip), or `None` when not an allowed type.
pub fn classify(head: &[u8], whole: impl FnOnce() -> Option<Vec<u8>>) -> Option<&'static str> {
    if head.starts_with(b"%PDF-") {
        return Some("pdf");
    }
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("png");
    }
    if head.starts_with(b"\xff\xd8\xff") {
        return Some("jpg");
    }
    if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return Some("webp");
    }
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        return Some("gif");
    }
    if head.starts_with(b"PK\x03\x04") {
        let names = zip_names(&whole()?)?;
        if !names.iter().any(|n| n == "[Content_Types].xml") {
            return None;
        }
        return [("word/", "docx"), ("xl/", "xlsx"), ("ppt/", "pptx")].into_iter().find(|(prefix, _)| names.iter().any(|n| n.starts_with(prefix))).map(|(_, ext)| ext);
    }
    if !head.is_empty() && !head.contains(&0) {
        return match std::str::from_utf8(head) {
            Ok(_) => Some("txt"),
            // a multi-byte character cut by the 8 KB read is fine
            Err(e) if e.valid_up_to() >= head.len().saturating_sub(4) => Some("txt"),
            Err(_) => None,
        };
    }
    None
}

pub fn clean_title(raw: &Value) -> Result<String> {
    if !matches!(raw, Value::Null | Value::String(_)) {
        return Err(Invalid::new("The title is text."));
    }
    let t = squeeze(raw.as_str().unwrap_or(""));
    if t.is_empty() {
        return Err(Invalid::new("Give the resource a title."));
    }
    if t.chars().count() > TITLE_MAX {
        return Err(Invalid::new(&format!("The title is at most {TITLE_MAX} characters.")));
    }
    Ok(t)
}

/// `(ref, name)` for the team or position a resource is for; `("", "")` is everyone serving.
pub fn clean_position(dir: Dir<'_>, raw: &Value, raw_ref: &Value) -> Result<(String, String)> {
    clean_pick(dir, raw_ref, raw, &PICK, POSITION_MAX, "Position", false)
}

pub fn host_allowed(host: &str, allowed: &[String]) -> bool {
    allowed.iter().any(|a| host == a || host.ends_with(&format!(".{a}")))
}

/// A web address for a link (http or https) or an embed (https, on the allow-list). A YouTube watch address is turned into its embeddable form.
pub fn clean_url(raw: &Value, kind: &str, allowed: &[String]) -> Result<String> {
    let bad = || Invalid::new("That is not a web address Relay can keep.");
    let Some(text) = raw.as_str().map(str::trim).filter(|t| !t.is_empty()) else { return Err(Invalid::new("Give the web address.")) };
    if text.chars().count() > URL_MAX || text.chars().any(|c| c.is_whitespace() || (c as u32) < 32) {
        return Err(bad());
    }
    let u = url::Url::parse(text).map_err(|_| bad())?;
    let host = u.host_str().unwrap_or("").to_lowercase();
    let host = host.trim_end_matches('.').to_owned();
    if !matches!(u.scheme(), "http" | "https") || host.is_empty() || !u.username().is_empty() || u.password().is_some() || !host_ok(&host) {
        return Err(Invalid::new("Use a web address that starts with https:// and names a site."));
    }
    if kind == "embed" {
        let path = u.path();
        let vid = if matches!(host.as_str(), "youtu.be" | "www.youtu.be") && !path.trim_matches('/').is_empty() {
            path.trim_matches('/').split('/').next().unwrap_or("").to_owned()
        } else if matches!(host.as_str(), "youtube.com" | "www.youtube.com" | "m.youtube.com") && path == "/watch" {
            u.query_pairs().find(|(k, _)| k == "v").map_or_default(|(_, v)| v.into_owned())
        } else {
            String::new()
        };
        if !vid.is_empty() {
            if !(6..=20).contains(&vid.len()) || !vid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
                return Err(Invalid::new("That video address is not one Relay can embed."));
            }
            return Ok(format!("https://www.youtube-nocookie.com/embed/{vid}"));
        }
        if u.scheme() != "https" {
            return Err(Invalid::new("An embedded page must use https."));
        }
        if !host_allowed(&host, allowed) {
            return Err(Invalid::new("Relay only embeds pages from the sites the operator allows. Add it as a link instead."));
        }
    }
    Ok(text.to_owned())
}

// ------------------------------------------------------------------------------------------------------------------ rows
fn shape(dir: Dir<'_>, r: &sqlx::sqlite::SqliteRow) -> Value {
    let (reference, position) = (r.get::<String, _>("position_ref"), r.get::<String, _>("position"));
    let f = flags(dir, &reference, &position);
    let ext = r.get::<Option<String>, _>("ext");
    let inline = ext.as_deref().and_then(kind_of).is_some_and(|k| k.1);
    json!({"id": r.get::<i64, _>("id"), "position": f.name, "position_ref": reference, "pick": {"ref": reference, "name": f.name}, "missing": f.missing,
           "unmatched": f.unmatched, "kind": r.get::<String, _>("kind"), "title": r.get::<String, _>("title"), "url": r.get::<Option<String>, _>("url"),
           "ext": ext, "size": r.get::<Option<i64>, _>("size"), "inline": inline})
}

pub async fn all_rows(pool: &SqlitePool, dir: Dir<'_>) -> Result<Vec<Value>> {
    let rows = sqlx::query("select id, position, position_ref, kind, title, url, ext, size from crew_resources order by position = '' desc, lower(position), lower(title), id").fetch_all(pool).await?;
    Ok(rows.iter().map(|r| shape(dir, r)).collect())
}

/// The whole stored row (with `stored`), or `None`.
pub async fn get(pool: &SqlitePool, rid: i64) -> Result<Option<Value>> {
    let r = sqlx::query("select id, position, position_ref, kind, title, url, stored, ext, size from crew_resources where id = ?").bind(rid).fetch_optional(pool).await?;
    Ok(r.map(|r| {
        json!({"id": r.get::<i64, _>("id"), "position": r.get::<String, _>("position"), "position_ref": r.get::<String, _>("position_ref"), "kind": r.get::<String, _>("kind"),
               "title": r.get::<String, _>("title"), "url": r.get::<Option<String>, _>("url"), "stored": r.get::<Option<String>, _>("stored"),
               "ext": r.get::<Option<String>, _>("ext"), "size": r.get::<Option<i64>, _>("size")})
    }))
}

pub async fn mine(pool: &SqlitePool, dir: Dir<'_>, user_id: i64, tracks: &[LinkTrack]) -> Result<Vec<Value>> {
    let pid = external_id(pool, user_id).await?;
    let today = plan::held(pid.as_deref(), tracks);
    Ok(all_rows(pool, dir).await?.into_iter().filter(|r| plan::applies(r["position"].as_str().unwrap_or(""), r["position_ref"].as_str().unwrap_or(""), &today)).collect())
}

pub async fn sees(pool: &SqlitePool, dir: Dir<'_>, user_id: i64, rid: i64, tracks: &[LinkTrack]) -> Result<bool> {
    Ok(mine(pool, dir, user_id, tracks).await?.iter().any(|r| r["id"] == rid))
}

async fn room(pool: &SqlitePool, position: &str, position_ref: &str) -> Result<()> {
    let n: i64 = sqlx::query_scalar("select count(*) from crew_resources").fetch_one(pool).await?;
    if n >= TOTAL_MAX {
        return Err(Invalid::new(&format!("There can be at most {TOTAL_MAX} resources.")));
    }
    let here: i64 = sqlx::query_scalar("select count(*) from crew_resources where position_ref = ? and (? != '' or lower(position) = lower(?))").bind(position_ref).bind(position_ref).bind(position).fetch_one(pool).await?;
    if here >= PER_POSITION_MAX {
        return Err(Invalid::new(&format!("A position can have at most {PER_POSITION_MAX} resources.")));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments, reason = "the arguments are separate facts that do not form a type of their own")]
pub async fn add_url(pool: &SqlitePool, dir: Dir<'_>, user_id: i64, kind: &Value, title: &Value, position: &Value, url: &Value, allowed: &[String], position_ref: &Value) -> Result<i64> {
    let kind = match kind.as_str() {
        Some(k @ ("link" | "embed")) => k,
        _ => return Err(Invalid::new("Choose a link or an embedded page.")),
    };
    let t = clean_title(title)?;
    let (pr, p) = clean_position(dir, position, position_ref)?;
    let u = clean_url(url, kind, allowed)?;
    room(pool, &p, &pr).await?;
    Ok(sqlx::query_scalar("insert into crew_resources (position, position_ref, kind, title, url, created_by, created_at) values (?, ?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now')) returning id")
        .bind(p)
        .bind(pr)
        .bind(kind)
        .bind(t)
        .bind(u)
        .bind(user_id)
        .fetch_one(pool)
        .await?)
}

#[cfg(unix)]
fn private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)
}

/// Keep an upload arriving as a body. Refused past the size cap as soon as it is passed, without keeping the rest; written beside its place and moved in
/// once checked.
pub async fn add_file(pool: &SqlitePool, user_id: i64, title: &str, position: (String, String), body: axum::body::Body, base: &Path) -> Result<i64> {
    let t = clean_title(&json!(title))?;
    let (pr, p) = position;
    room(pool, &p, &pr).await?;
    let io = |e: std::io::Error| {
        tracing::warn!("crew: could not keep an upload: {e}");
        Invalid::with(500, "Relay could not keep that file.")
    };
    let dir = base.to_owned();
    tokio::task::spawn_blocking(move || private_dir(&dir)).await.map_err(|e| io(e.into()))?.map_err(io)?;
    let token: String = sqlx::query_scalar("select lower(hex(randomblob(16)))").fetch_one(pool).await?;
    let tmp = base.join(format!(".upload-{token}"));
    // Removed on every way out, a dropped request included, until a row names the file.
    let mut unfinished = Leftover(Some(tmp.clone()));
    let (size, head) = receive(&tmp, body).await?;
    // Off the async workers: an Office file is read whole to list what is inside it.
    let written = tmp.clone();
    let ext = if size == 0 { None } else { tokio::task::spawn_blocking(move || classify(&head, || std::fs::read(&written).ok())).await.map_err(|e| io(e.into()))? };
    let Some(ext) = ext else {
        return Err(Invalid::with(415, NOT_ALLOWED));
    };
    let stored = format!("{token}.{ext}");
    tokio::fs::rename(&tmp, base.join(&stored)).await.map_err(io)?;
    unfinished.0 = Some(base.join(&stored));
    let id = sqlx::query_scalar(
        "insert into crew_resources (position, position_ref, kind, title, stored, ext, size, created_by, created_at) values (?, ?, 'file', ?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now')) returning id",
    )
    .bind(p)
    .bind(pr)
    .bind(t)
    .bind(stored)
    .bind(ext)
    .bind(size as i64)
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    unfinished.0 = None;
    Ok(id)
}

/// A file no row names yet.
struct Leftover(Option<std::path::PathBuf>);

impl Drop for Leftover {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

async fn receive(tmp: &Path, mut body: axum::body::Body) -> Result<(u64, Vec<u8>)> {
    let io = |e: std::io::Error| {
        tracing::warn!("crew: could not write an upload: {e}");
        Invalid::with(500, "Relay could not keep that file.")
    };
    let mut out = tokio::fs::File::create(tmp).await.map_err(io)?;
    let (mut size, mut head) = (0u64, Vec::new());
    while let Some(frame) = body.frame().await {
        let Ok(frame) = frame else { return Err(Invalid::new("The upload was cut off.")) };
        let Some(chunk) = frame.data_ref() else { continue };
        size += chunk.len() as u64;
        if size > FILE_LIMIT {
            return Err(Invalid::with(413, "That file is too large. Files can be up to 25 MB."));
        }
        if head.len() < 8192 {
            head.extend_from_slice(&chunk[..chunk.len().min(8192 - head.len())]);
        }
        out.write_all(chunk).await.map_err(io)?;
    }
    out.flush().await.map_err(io)?;
    Ok((size, head))
}

#[allow(clippy::too_many_arguments, reason = "the arguments are separate facts that do not form a type of their own")]
pub async fn change(pool: &SqlitePool, dir: Dir<'_>, rid: i64, title: &Value, position: &Value, url: &Value, allowed: &[String], position_ref: &Value) -> Result<()> {
    let Some(row) = get(pool, rid).await? else { return Err(Invalid::with(404, "No such resource.")) };
    let t = clean_title(title)?;
    let (pr, p) = clean_position(dir, position, position_ref)?;
    let kind = row["kind"].as_str().unwrap_or("");
    let new_url = if kind == "file" { row["url"].as_str().map(str::to_owned) } else { Some(clean_url(url, kind, allowed)?) };
    sqlx::query("update crew_resources set title = ?, position = ?, position_ref = ?, url = ? where id = ?").bind(t).bind(p).bind(pr).bind(new_url).bind(rid).execute(pool).await?;
    Ok(())
}

pub async fn delete(pool: &SqlitePool, rid: i64, base: &Path) -> Result<()> {
    let Some(row) = get(pool, rid).await? else { return Ok(()) };
    sqlx::query("delete from crew_resources where id = ?").bind(rid).execute(pool).await?;
    if let Some(name) = row["stored"].as_str().filter(|n| stored_name_ok(n)) {
        let _ = tokio::fs::remove_file(base.join(name)).await;
    }
    Ok(())
}

/// The stored file for a row, or `None` when the name is not one of ours or the file is gone.
pub fn file_path(row: &Value, base: &Path) -> Option<PathBuf> {
    let name = row["stored"].as_str().filter(|n| stored_name_ok(n))?;
    let root = std::fs::canonicalize(base).ok()?;
    let full = std::fs::canonicalize(root.join(name)).ok()?;
    (full.starts_with(&root) && full.is_file()).then_some(full)
}

//! The daily database backup and its restore (`app/db.py` `backup`, `app/backup.py` `restore`, #278, #664). A backup is a
//! whole copy of relay.db (`VACUUM INTO`), encrypted (`relay_config::backup`), written `relay-<UTC time>.db.enc` into
//! `backups/` beside config.json (or `RELAY_DB_BACKUPS`). The newest [`KEEP`] stay. The same hourly look prunes the audit log.
//! The Credentials page shows the last good backup and a failure since. A running server holds [`hold`], so a restore is refused.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use relay_config::{backup, private, Settings};
use serde_json::{json, Value};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use sqlx::{ConnectOptions, Connection};

use crate::accounts::Accounts;
use crate::captions::Ext;

pub const KEEP: usize = 7;
/// After start-up, so the copy does not compete with the boot.
const FIRST: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(3600);
const DAY_S: i64 = 24 * 3600;
/// When the latest attempt for a folder failed. A success clears it.
static FAILED: Mutex<BTreeMap<PathBuf, String>> = Mutex::new(BTreeMap::new());

pub fn backups_dir(state_dir: &Path) -> PathBuf {
    match std::env::var("RELAY_DB_BACKUPS").map(|v| v.trim().to_owned()) {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => state_dir.join("backups"),
    }
}

/// A database time (`2026-12-05T09:30:00Z`) as the backup's name carries it (`20261205-093000`).
fn stamp(time: &str) -> String {
    time.replace(['-', ':', 'Z'], "").replace('T', "-")
}

/// The time part of a backup's name: `relay-<stamp>.db.enc`, or `.db` for a plain one an old version left.
fn taken(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("relay-")?;
    let s = rest.strip_suffix(".db.enc").or_else(|| rest.strip_suffix(".db"))?;
    let digits = |t: &str, n: usize| t.len() == n && t.bytes().all(|b| b.is_ascii_digit());
    s.split_once('-').filter(|(d, t)| digits(d, 8) && digits(t, 6)).map(|_| s)
}

/// The backups in `dir`, oldest first.
pub fn list(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).and_then(taken).is_some())
        .collect();
    found.sort();
    found
}

/// Whether a backup is stamped later than `now`: a wrong clock made it, so its time says nothing.
fn ahead(path: &Path, now: &str) -> bool {
    path.file_name().and_then(|n| n.to_str()).and_then(taken).is_some_and(|t| t > now)
}

/// The time of the newest backup that is not stamped in the future.
fn newest(dir: &Path) -> Option<String> {
    let now = stamp(&relay_auth::now());
    let found = list(dir).into_iter().rev().find(|p| !ahead(p, &now))?;
    found.file_name()?.to_str().and_then(taken).map(str::to_owned)
}

/// True when no backup was taken in the last day.
pub fn due(dir: &Path) -> bool {
    let day_ago = stamp(&relay_auth::later(-DAY_S));
    newest(dir).is_none_or(|t| t <= day_ago)
}

/// A backup's stamp (`20261205-093000`) as a database time.
fn time_of(stamp: &str) -> Option<String> {
    let part = |range| stamp.get(range);
    Some(format!("{}-{}-{}T{}:{}:{}Z", part(0..4)?, part(4..6)?, part(6..8)?, part(9..11)?, part(11..13)?, part(13..15)?))
}

/// `{"last": time|null, "failed": time|null}`: the last good backup in `dir`, and when the latest attempt failed.
pub fn status(dir: &Path) -> Value {
    let failed = FAILED.lock().unwrap_or_else(PoisonError::into_inner).get(dir).cloned();
    json!({"last": newest(dir).as_deref().and_then(time_of), "failed": failed})
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let name = path.file_name().map_or_default(|n| n.to_string_lossy().into_owned());
    path.with_file_name(format!(".{name}.{suffix}"))
}

/// [`sibling`] under a name no other backup or restore is using, in this process or another.
fn temp(path: &Path, suffix: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    sibling(path, &format!("{}-{}.{suffix}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)))
}

/// Write `bytes` to `path` through `tmp`, owner-only from the first byte.
fn write_file(path: &Path, tmp: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let _ = std::fs::remove_file(tmp);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let result = options.open(tmp).and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all())).and_then(|()| std::fs::rename(tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

fn encrypted(bytes: &[u8], target: &Path, settings: &Settings, passphrase_key: &str) -> Result<(), String> {
    let blob = backup::encrypt(bytes, passphrase_key, settings.secretbox()).ok_or("there is no key to encrypt with")?;
    write_file(target, &temp(target, "tmp"), &blob).map_err(|e| e.to_string())
}

/// Run the file and encryption work of a backup or a restore on a blocking thread.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|e| Err(format!("Could not finish the file work: {e}")))
}

/// Take a backup now. The error is for the log.
pub async fn take(pool: &SqlitePool, settings: &Arc<Settings>, dir: &Path) -> Result<PathBuf, String> {
    let (held, folder) = (Arc::clone(settings), dir.to_owned());
    let (passphrase_key, target, plain) = blocking(move || {
        let passphrase_key = held.get().map_err(|e| e.to_string())?["backup_key"].as_str().unwrap_or("").to_owned();
        private::make_private_dir(&folder).map_err(|e| e.to_string())?;
        let target = folder.join(format!("relay-{}.db.enc", stamp(&relay_auth::now())));
        // The copy's name does not match a backup's, so a half-written one is never listed or restored.
        let plain = temp(&target, "plain.tmp");
        write_file(&plain, &sibling(&plain, "new"), b"").map_err(|e| e.to_string())?;
        Ok((passphrase_key, target, plain))
    })
    .await?;
    let copied = match plain.to_str() {
        Some(into) => sqlx::query("vacuum into ?").bind(into.to_owned()).execute(pool).await.map(drop).map_err(|e| e.to_string()),
        None => Err("the backup folder's path is not text".to_owned()),
    };
    let (held, folder) = (Arc::clone(settings), dir.to_owned());
    blocking(move || {
        let bytes = copied.and_then(|()| std::fs::read(&plain).map_err(|e| e.to_string()));
        let _ = std::fs::remove_file(&plain);
        keep(&bytes?, target, &folder, &held, &passphrase_key)
    })
    .await
}

/// Write the new backup, then tidy the older ones.
fn keep(copy: &[u8], target: PathBuf, dir: &Path, settings: &Settings, passphrase_key: &str) -> Result<PathBuf, String> {
    encrypted(copy, &target, settings, passphrase_key)?;
    // Plain copies an older version left are encrypted in place, so none stays readable without the key.
    for old in list(dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "db")) {
        let to = PathBuf::from(format!("{}.enc", old.display()));
        match std::fs::read(&old).map_err(|e| e.to_string()).and_then(|b| encrypted(&b, &to, settings, passphrase_key)) {
            Ok(()) => {
                let _ = std::fs::remove_file(&old);
            }
            Err(e) => tracing::warn!("could not encrypt an older backup: {e}"),
        }
    }
    // One stamped in the future is neither counted nor removed: it takes no place from a real one, and the clock that is wrong
    // may be today's.
    let now = stamp(&relay_auth::now());
    let all: Vec<PathBuf> = list(dir).into_iter().filter(|p| !ahead(p, &now)).collect();
    for old in all.iter().take(all.len().saturating_sub(KEEP)) {
        if let Err(e) = std::fs::remove_file(old) {
            tracing::warn!("could not remove an old backup: {e}");
        }
    }
    Ok(target)
}

/// Back up when none was taken in the last day, and remember a failure for the panel.
pub async fn back_up_if_due(pool: &SqlitePool, settings: &Arc<Settings>, dir: &Path) {
    let looked = dir.to_owned();
    if !blocking(move || Ok(due(&looked))).await.unwrap_or(false) {
        return;
    }
    let result = take(pool, settings, dir).await;
    let mut failed = FAILED.lock().unwrap_or_else(PoisonError::into_inner);
    match result {
        Ok(path) => {
            failed.remove(dir);
            tracing::info!("database backup written: {}", path.display());
        }
        Err(e) => {
            failed.insert(dir.to_owned(), relay_auth::now());
            tracing::warn!("database backup failed: {e}");
        }
    }
}

/// The file whose lock says whether a server is using the database at `db`.
fn lock_file(db: &Path) -> std::io::Result<File> {
    let mut name = db.as_os_str().to_owned();
    name.push(".lock");
    std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(name)
}

/// Mark the database at `db` as in use until the returned file is dropped. A server holds this for as long as it runs.
pub fn hold(db: &Path) -> Option<File> {
    let held = lock_file(db).and_then(|f| f.try_lock_shared().map(|()| f).map_err(std::io::Error::from));
    held.map_err(|e| tracing::warn!("could not mark the database as in use: {e}")).ok()
}

#[derive(Clone)]
struct Ctx {
    acc: Arc<Accounts>,
    dir: PathBuf,
}

/// `GET /api/admin/backups`: [`status`], for the Credentials page.
pub fn routes(acc: Arc<Accounts>, dir: PathBuf) -> Router {
    Router::new().route("/api/admin/backups", get(show)).with_state(Ctx { acc, dir })
}

async fn show(State(c): State<Ctx>, conn: Ext, req: Request) -> Response {
    if let Err(r) = c.acc.caller(req.headers(), conn.map(|x| x.0), Some("credentials.manage")).await {
        return r;
    }
    match blocking(move || Ok(status(&c.dir))).await {
        Ok(v) => Json(v).into_response(),
        Err(_) => crate::accounts::detail(500, "The backups could not be read."),
    }
}

/// Shortly after start-up, then hourly: prune the audit log, and back up when none was taken in the last day. `_held` is
/// [`hold`]'s mark, kept while the server runs.
pub async fn run(auth: relay_auth::Auth, settings: Arc<Settings>, dir: PathBuf, _held: Option<File>, shutdown: relay_core::Shutdown) {
    let mut wait = FIRST;
    loop {
        tokio::select! {
            () = shutdown.wait() => break,
            () = tokio::time::sleep(wait) => {}
        }
        wait = EVERY;
        if auth.prune_audit().await.is_err() {
            tracing::warn!("the audit log was not pruned");
        }
        back_up_if_due(auth.pool(), &settings, &dir).await;
    }
}

pub(crate) async fn sound(path: &Path) -> bool {
    let options = SqliteConnectOptions::new().filename(path).disable_statement_logging();
    let Ok(mut conn) = sqlx::SqliteConnection::connect_with(&options).await else { return false };
    let ok = sqlx::query_scalar::<_, String>("pragma integrity_check").fetch_one(&mut conn).await.is_ok_and(|v| v == "ok");
    let _ = conn.close().await;
    ok
}

/// Write the database inside `file` to `dest`. The database already there is kept beside it as `.before-restore-<time>`,
/// whose path is returned. A plain backup is copied as it is. Refused while a server has `dest` in use ([`hold`]). The
/// error is a sentence for the person at the keyboard.
pub async fn restore(file: &Path, dest: &Path, passphrase: &str, settings: &Arc<Settings>) -> Result<Option<PathBuf>, String> {
    let db = dest.to_owned();
    // Held to the end, so a server that starts now does not mark it as its own.
    let _alone = blocking(move || {
        let lock = lock_file(&db).map_err(failed)?;
        match lock.try_lock() {
            Ok(()) => Ok(lock),
            Err(std::fs::TryLockError::WouldBlock) => Err("Relay is running. Quit it, then restore again.".to_owned()),
            Err(std::fs::TryLockError::Error(e)) => Err(failed(e)),
        }
    })
    .await?;
    let tmp = temp(dest, "restore.tmp");
    let (held, from, to, passphrase) = (Arc::clone(settings), file.to_owned(), tmp.clone(), passphrase.to_owned());
    blocking(move || unpack(&from, &to, &passphrase, &held)).await?;
    let ok = sound(&tmp).await;
    let dest = dest.to_owned();
    blocking(move || put_in_place(&tmp, &dest, ok)).await
}

fn failed(e: std::io::Error) -> String {
    format!("Could not restore: {e}")
}

/// Write the database inside the backup `file` to `tmp`.
fn unpack(file: &Path, tmp: &Path, passphrase: &str, settings: &Settings) -> Result<(), String> {
    let blob = std::fs::read(file).map_err(failed)?;
    let plain = if backup::is_encrypted(&blob) { backup::decrypt(&blob, passphrase, settings.secretbox())? } else { blob };
    if !plain.starts_with(b"SQLite format 3\0") {
        return Err("The backup does not hold a Relay database.".into());
    }
    write_file(tmp, &sibling(tmp, "new"), &plain).map_err(failed)
}

fn put_in_place(tmp: &Path, dest: &Path, sound: bool) -> Result<Option<PathBuf>, String> {
    if !sound {
        let _ = std::fs::remove_file(tmp);
        return Err("The database inside the backup is damaged.".into());
    }
    let name = dest.file_name().map_or_default(|n| n.to_string_lossy().into_owned());
    let beside = |suffix: &str| dest.with_file_name(format!("{name}{suffix}"));
    // What was moved aside, to put back if the restored database cannot take its place.
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let put_back = |moved: &[(PathBuf, PathBuf)]| {
        for (from, to) in moved.iter().rev() {
            if let Err(e) = std::fs::rename(to, from) {
                tracing::error!("could not put {} back after a failed restore: {e}", from.display());
            }
        }
    };
    let mut kept = None;
    // A name of its own each time, so an earlier restore's copy (and the first database in it) is never replaced.
    let time = stamp(&relay_auth::now());
    let taken = |suffix: &str| ["", "-wal", "-shm"].iter().any(|side| beside(&format!("{suffix}{side}")).exists());
    let mut aside = format!(".before-restore-{time}");
    let mut n = 1u32;
    while taken(&aside) {
        n = n.saturating_add(1);
        aside = format!(".before-restore-{time}-{n}");
    }
    if dest.exists() {
        let to = beside(&aside);
        std::fs::rename(dest, &to).map_err(failed)?;
        moved.push((dest.to_owned(), to.clone()));
        kept = Some(to);
    }
    // The log and its index go with the database they belong to, under the names SQLite looks for beside the kept copy.
    for side in ["-wal", "-shm"] {
        let (from, to) = (beside(side), beside(&format!("{aside}{side}")));
        match std::fs::rename(&from, &to) {
            Ok(()) => moved.push((from, to)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                put_back(&moved);
                return Err(failed(e));
            }
        }
    }
    if let Err(e) = std::fs::rename(tmp, dest) {
        put_back(&moved);
        return Err(failed(e));
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restore_that_cannot_finish_puts_the_database_and_its_log_back() {
        let dir = std::env::temp_dir().join(format!("relay-restore-{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok();
        let (dest, wal) = (dir.join("relay.db"), dir.join("relay.db-wal"));
        std::fs::write(&dest, b"live").ok();
        std::fs::write(&wal, b"log").ok();
        // No file to move into place, so the last step fails.
        assert!(put_in_place(&dir.join("missing"), &dest, true).is_err());
        assert_eq!(std::fs::read(&dest).ok().as_deref(), Some(&b"live"[..]));
        assert_eq!(std::fs::read(&wal).ok().as_deref(), Some(&b"log"[..]));
        std::fs::remove_dir_all(&dir).ok();
    }
}

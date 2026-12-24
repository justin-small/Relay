//! Copying the active Relay's files and database to the standby, and handing them out.
//!
//! The standby asks. A file goes to a working folder first, is checked against its sum and then renamed into place, so what is in
//! place is always whole. The database is handed out as a finished copy (`VACUUM INTO`), never as the live file. What a computer
//! wrote itself while it was in charge is moved to `backups/before-spare-<time>` before the other one's data takes its place.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use http_body_util::BodyExt;
use hyper::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection};
use tokio::io::AsyncWriteExt;
use tower::ServiceExt;

use super::files::{self, Manifest, Sums};
use super::rules::Role;
use super::{blocking, lock, state, Spare};
use crate::accounts::detail;

/// Everything half done is in here, and nothing in here is ever copied.
const WORK: &str = ".spare-tmp";
/// The first list reads every file; a church's signage videos take a while.
const LISTED: Duration = Duration::from_mins(15);
/// A copy that receives nothing for this long is given up.
const STALLED: Duration = Duration::from_secs(20);
/// While the database changes, copying it may take this part (one in so many) of the time, up to [`DB_REST`] between copies:
/// a small one is copied at every round, so that hardly anything is lost in a crash, and a large one does not keep both busy.
const DB_SHARE: u32 = 20;
const DB_REST: Duration = Duration::from_secs(30);
/// How many sets of replaced files are kept.
const KEEP: usize = 3;
const SUM: &str = "x-relay-sum";

/// Sums of this computer's own files.
#[derive(Default)]
pub struct Shelf(Sums);

/// The finished copy of the database that is handed out.
#[derive(Default)]
pub struct Outgoing {
    signature: String,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
struct Listing {
    /// Names the list, so an unchanged one is not sent again.
    tag: String,
    #[serde(default)]
    files: Option<Manifest>,
    /// Changes whenever the database does.
    db: String,
}

fn work_dir(dir: &Path) -> std::io::Result<PathBuf> {
    let work = dir.join(WORK);
    relay_config::private::make_private_dir(&work)?;
    Ok(work)
}

/// Throw away what an interrupted copy left. Blocks.
pub fn clean(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir.join(WORK));
}

fn beside(db: &Path, side: &str) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push(side);
    PathBuf::from(name)
}

/// The size and time of the database and its log. Blocks.
fn signature(db: &Path) -> String {
    let one = |path: &Path| {
        let meta = std::fs::metadata(path).ok()?;
        let at = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        // An empty log is the same as none.
        (meta.len() > 0).then(|| format!("{}:{}", meta.len(), at.as_nanos()))
    };
    format!("{}/{}", one(db).unwrap_or_default(), one(&beside(db, "-wal")).unwrap_or_default())
}

// ------------------------------------------------------------------------------------------------------- handing out

const NOT_NOW: &str = "This Relay has nothing to copy now.";

impl Spare {
    /// Only data this side wrote itself is handed out.
    fn has_the_data(&self) -> bool {
        lock(&self.inner).saved.as_ref().is_some_and(|s| !s.removed && (s.me.role == Role::Active || s.me.fresh))
    }

    pub(super) async fn give_list(&self, tag: &str) -> Response {
        if !self.has_the_data() {
            return detail(409, NOT_NOW);
        }
        let (dir, shelf) = (self.dir.clone(), Arc::clone(&self.shelf));
        let made = blocking(move || {
            let files = lock(&shelf).0.list(&dir)?;
            let tag = files::hex(&Sha256::digest(serde_json::to_vec(&files).map_err(std::io::Error::other)?));
            Ok::<_, std::io::Error>(Listing { tag, files: Some(files), db: signature(&crate::app::database_path()) })
        });
        match made.await {
            Some(Ok(mut listing)) => {
                if listing.tag == tag {
                    listing.files = None;
                }
                Json(listing).into_response()
            }
            other => {
                tracing::error!("the files for the spare could not be listed: {:?}", other.and_then(Result::err));
                detail(500, "The files could not be listed.")
            }
        }
    }

    pub(super) async fn give_file(&self, rel: &str) -> Response {
        if !self.has_the_data() {
            return detail(409, NOT_NOW);
        }
        let (dir, rel) = (self.dir.clone(), rel.to_owned());
        match blocking(move || files::place(&dir, &rel).filter(|p| p.is_file())).await.flatten() {
            Some(path) => send(&path).await,
            None => detail(404, "No such file"),
        }
    }

    pub(super) async fn give_database(&self) -> Response {
        if !self.has_the_data() {
            return detail(409, NOT_NOW);
        }
        let mut outgoing = self.outgoing.lock().await;
        match self.fresh_copy(&mut outgoing).await {
            Ok(path) => {
                let mut answer = send(&path).await;
                for (name, value) in [(SUM, &outgoing.sha256), ("x-relay-signature", &outgoing.signature)] {
                    if let Ok(value) = value.parse() {
                        answer.headers_mut().insert(name, value);
                    }
                }
                answer
            }
            Err(e) => {
                tracing::error!("the database could not be copied for the spare: {e}");
                detail(500, "The database could not be copied.")
            }
        }
    }

    async fn fresh_copy(&self, outgoing: &mut Outgoing) -> Result<PathBuf, String> {
        let (dir, db) = (self.dir.clone(), crate::app::database_path());
        let from = db.clone();
        // Read before the copy: a change during it only means one copy more.
        let (now, out) = blocking(move || Ok::<_, std::io::Error>((signature(&from), work_dir(&dir)?.join("out.db"))))
            .await
            .ok_or("the work was cut short")?
            .map_err(|e| e.to_string())?;
        let there = out.clone();
        if outgoing.signature == now && blocking(move || there.is_file()).await == Some(true) {
            return Ok(out);
        }
        outgoing.signature.clear();
        let old = out.clone();
        let _ = blocking(move || std::fs::remove_file(old)).await;
        let options = SqliteConnectOptions::new().filename(&db).busy_timeout(Duration::from_secs(5)).disable_statement_logging();
        let mut conn = sqlx::SqliteConnection::connect_with(&options).await.map_err(|e| e.to_string())?;
        let into = out.to_str().ok_or("the folder's path is not text")?.to_owned();
        let copied = sqlx::query("vacuum into ?").bind(into).execute(&mut conn).await;
        let _ = conn.close().await;
        copied.map_err(|e| e.to_string())?;
        let made = out.clone();
        outgoing.sha256 = blocking(move || {
            relay_config::private::restrict(&made);
            files::sha256_of(&made)
        })
        .await
        .ok_or("the work was cut short")?
        .map_err(|e| e.to_string())?;
        outgoing.signature = now;
        Ok(out)
    }
}

async fn send(path: &Path) -> Response {
    match tower_http::services::ServeFile::new(path).oneshot(axum::http::Request::new(Body::empty())).await {
        Ok(answer) if answer.status() == StatusCode::OK => answer.map(Body::new).into_response(),
        _ => detail(404, "No such file"),
    }
}

// --------------------------------------------------------------------------------------------------------- taking in

/// What the standby has taken over so far, kept while it follows.
#[derive(Default)]
pub struct Known {
    tag: String,
    config: String,
    db: String,
    /// Not copied again before this.
    db_next: Option<Instant>,
    /// Where what was here before goes, during the first copy.
    aside: Option<PathBuf>,
}

/// What went wrong, as a sentence for the operator; the log has the rest.
const CUT_SHORT: &str = "The last copy from the active Relay did not finish. It is tried again.";
const NO_ROOM: &str = "A copy from the active Relay could not be written on this computer. Check that the disk is not full.";

#[allow(clippy::needless_pass_by_value, reason = "it is what `map_err` hands over")]
fn no_room(e: std::io::Error) -> &'static str {
    tracing::warn!("a copy could not be written: {e}");
    NO_ROOM
}

/// Move `from` out of the way, into `aside` when it is to be kept.
fn put_away(from: &Path, aside: Option<&Path>, rel: &str) -> std::io::Result<()> {
    let done = match aside {
        Some(folder) => {
            let to = folder.join(rel);
            if let Some(parent) = to.parent() {
                relay_config::private::make_private_dir(parent)?;
            }
            move_to(from, &to)
        }
        None => std::fs::remove_file(from),
    };
    // With the file's name, which the system's own words leave out.
    done.or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(std::io::Error::new(e.kind(), format!("{rel}: {e}"))) })
}

/// A rename where it can be one: `RELAY_DATABASE` may put the database on another disk.
fn move_to(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to).or_else(|e| {
        if e.kind() == std::io::ErrorKind::CrossesDevices {
            std::fs::copy(from, to)?;
            std::fs::remove_file(from)
        } else {
            Err(e)
        }
    })
}

fn stamp() -> String {
    relay_auth::now().chars().filter(char::is_ascii_digit).collect()
}

/// A new folder for what is replaced; the oldest ones past [`KEEP`] go. Blocks.
fn aside_folder(dir: &Path, kind: &str) -> std::io::Result<PathBuf> {
    let backups = dir.join("backups");
    relay_config::private::make_private_dir(&backups)?;
    let mut old: Vec<PathBuf> = std::fs::read_dir(&backups)?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.is_dir() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(kind)))
        .collect();
    old.sort();
    for gone in old.iter().take((old.len() + 1).saturating_sub(KEEP)) {
        let _ = std::fs::remove_dir_all(gone);
    }
    let folder = backups.join(format!("{kind}{}", stamp()));
    relay_config::private::make_private_dir(&folder)?;
    Ok(folder)
}

/// The pairing is over: everything that was copied is moved away, and this computer is a new install again. One on the same
/// computer as the other (`mine` is its config.json) keeps its own ports, which are the only ones free for it. Blocks.
pub fn set_aside_all(dir: &Path, mine: Option<&Value>) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("the copy of the other Relay could not be moved away: {e}");
    let folder = aside_folder(dir, "was-spare-").map_err(failed)?;
    for item in std::fs::read_dir(dir).map_err(failed)? {
        let item = item.map_err(failed)?;
        let name = item.file_name();
        let Some(name) = name.to_str() else { continue };
        // The key that opens sealed values stays: it is this computer's by now.
        if files::wanted(name) {
            std::fs::rename(item.path(), folder.join(name)).map_err(failed)?;
        }
    }
    let db = crate::app::database_path();
    for side in ["-wal", "-shm", "-journal", ""] {
        put_away(&beside(&db, side), Some(&folder), &format!("relay.db{side}")).map_err(failed)?;
    }
    clean(dir);
    if let Some(mine) = mine {
        let ports = files::fit(serde_json::json!({}), mine, &files::Here { same_computer: true, ..files::Here::default() });
        relay_config::private::write_private(&dir.join(files::CONFIG), &dir.join(".config.json.tmp"), &ports.to_string()).map_err(failed)?;
    }
    Ok(())
}

impl Spare {
    /// Asked with `installing` held: a copy that was on its way when this side took over must not land on its live data.
    fn still_waiting(&self) -> std::io::Result<()> {
        let waiting = lock(&self.inner).saved.as_ref().is_some_and(|s| s.me.role == Role::Standby && !s.forget);
        if waiting { Ok(()) } else { Err(std::io::Error::other("this computer is not the standby any more")) }
    }

    /// One round of copying; `last` leaves nothing for a later one. `Ok(true)` when this side now has everything the other one
    /// had when it was asked.
    pub(super) async fn copy_round(self: &Arc<Self>, known: &mut Known, last: bool) -> Result<bool, &'static str> {
        let (client, to) = self.client().zip(self.targets().into_iter().next()).ok_or(CUT_SHORT)?;
        let term = lock(&self.inner).saved.as_ref().map_or(0, |s| s.peer.said.term);
        if self.port_appeared() {
            // The settings are fitted to this computer as they arrive, so they have to arrive again.
            known.config.clear();
            known.tag.clear();
        }
        let listing = client.json(to, Method::GET, &format!("/manifest?tag={}", known.tag), None, LISTED).await.map_err(|_| CUT_SHORT)?;
        let listing: Listing = serde_json::from_value(listing).map_err(|_| CUT_SHORT)?;
        self.first_copy(known).await?;

        let mut whole = true;
        if let Some(want) = listing.files {
            // An empty list is a mistake at the other end, not a Relay without settings.
            if !want.contains_key(files::CONFIG) || want.len() > files::MAX_FILES {
                return Err(CUT_SHORT);
            }
            let (dir, shelf) = (self.dir.clone(), Arc::clone(&self.shelf));
            let have = blocking(move || lock(&shelf).0.list(&dir)).await.ok_or(CUT_SHORT)?.map_err(no_room)?;
            let (fetch, gone) = files::differences(&have, &want, &known.config);
            for rel in fetch {
                let Some(entry) = want.get(&rel) else { continue };
                let query = serde_urlencoded::to_string([("path", &rel)]).unwrap_or_default();
                // Changed or removed since it was listed: the next list has it right.
                let Some(tmp) = self.fetch(&client, to, &format!("/file?{query}"), Some((entry.size, entry.sha256.clone()))).await? else {
                    whole = false;
                    continue;
                };
                self.install(tmp, rel.clone(), known.aside.clone()).await?;
                if rel == files::CONFIG {
                    known.config.clone_from(&entry.sha256);
                }
            }
            let (me, aside) = (Arc::clone(self), known.aside.clone());
            blocking(move || {
                let _one = lock(&me.installing);
                me.still_waiting()?;
                for rel in gone {
                    if let Some(path) = files::place(&me.dir, &rel) {
                        put_away(&path, aside.as_deref(), &rel)?;
                    }
                }
                Ok(())
            })
            .await
            .ok_or(CUT_SHORT)?
            .map_err(no_room)?;
            if whole {
                known.tag = listing.tag;
            }
        }

        if listing.db != known.db {
            if last || known.db_next.is_none_or(|at| at <= Instant::now()) {
                let started = Instant::now();
                let tmp = self.fetch(&client, to, "/db", None).await?.ok_or(CUT_SHORT)?;
                if !crate::dbbackup::sound(&tmp).await {
                    tracing::error!("the database copied from the other Relay is damaged; keeping the one before it");
                    return Err(CUT_SHORT);
                }
                let wired = super::serial::wired(&tmp).await;
                self.install_database(tmp, known.aside.clone()).await?;
                lock(&self.inner).serial = wired;
                known.db = listing.db;
                known.db_next = Some(Instant::now() + started.elapsed().saturating_mul(DB_SHARE).min(DB_REST));
            } else {
                // A little behind, which a later round makes good.
                return Ok(false);
            }
        }
        if whole {
            self.copied(known, term).await;
        }
        Ok(whole)
    }

    /// A network port the settings choose was not here when they were copied, and one that matches it is now.
    fn port_appeared(&self) -> bool {
        let config = self.config();
        let inner = lock(&self.inner);
        let missing = files::missing_ports(&config, &inner.mine.nics);
        if missing.is_empty() {
            return false;
        }
        let matched = inner.saved.as_ref().map_or_default(|s| files::match_ports(&s.peer.nics, &inner.mine.nics));
        missing.iter().any(|id| matched.contains_key(id))
    }

    /// Before anything of the other one's is put in place: this side's own data no longer counts, and is kept aside.
    async fn first_copy(self: &Arc<Self>, known: &mut Known) -> Result<(), &'static str> {
        let first = {
            let mut inner = lock(&self.inner);
            let Some(saved) = inner.saved.as_mut() else { return Err(CUT_SHORT) };
            let first = saved.me.fresh || !saved.me.ready;
            saved.me.fresh = false;
            saved.me.ready &= !first;
            saved.was_active = false;
            saved.before = None;
            first
        };
        if first && known.aside.is_none() {
            let me = Arc::clone(self);
            let made = blocking(move || {
                me.persist()?;
                aside_folder(&me.dir, "before-spare-")
            });
            known.aside = Some(made.await.ok_or(CUT_SHORT)?.map_err(no_room)?);
        }
        Ok(())
    }

    async fn copied(self: &Arc<Self>, known: &mut Known, term: u64) {
        let news = {
            let mut inner = lock(&self.inner);
            inner.copy_problem.clear();
            let Some(saved) = inner.saved.as_mut() else { return };
            let news = !saved.me.ready || saved.me.term != term;
            saved.me.ready = true;
            saved.me.term = term;
            saved.copied = state::now();
            news
        };
        if let Some(folder) = known.aside.take() {
            // Nothing was replaced.
            let _ = blocking(move || std::fs::remove_dir(folder)).await;
        }
        if news {
            tracing::info!("everything is copied from the active Relay; this one can take over");
            self.persist_soon().await;
        }
    }

    pub(super) fn copy_failed(&self, why: &str) {
        why.clone_into(&mut lock(&self.inner).copy_problem);
    }

    /// Fetch into the working folder and check the sum: `want`'s, or the one the answer carries. `None` when the other one no
    /// longer has it as listed.
    async fn fetch(&self, client: &super::link::Client, to: std::net::SocketAddr, path: &str, want: Option<(u64, String)>) -> Result<Option<PathBuf>, &'static str> {
        let answer = match tokio::time::timeout(LISTED, client.send(to, Method::GET, path, None)).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(super::link::Failed::Refused(404, _))) => return Ok(None),
            _ => return Err(CUT_SHORT),
        };
        let sum = answer.headers().get(SUM).and_then(|v| v.to_str().ok()).map(str::to_owned);
        let (most, sum) = match want {
            Some((size, sum)) => (size, sum),
            None => (files::MAX_FILE, sum.ok_or(CUT_SHORT)?),
        };
        let dir = self.dir.clone();
        let tmp = blocking(move || work_dir(&dir)).await.ok_or(CUT_SHORT)?.map_err(no_room)?.join("in");
        let mut options = tokio::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&tmp).await.map_err(no_room)?;
        let mut body = answer.into_body();
        let (mut hash, mut size) = (Sha256::new(), 0u64);
        loop {
            let frame = tokio::time::timeout(STALLED, body.frame()).await.map_err(|_| CUT_SHORT)?;
            let Some(frame) = frame else { break };
            let Ok(bytes) = frame.map_err(|_| CUT_SHORT)?.into_data() else { continue };
            size = size.saturating_add(bytes.len() as u64);
            if size > most {
                return Ok(None);
            }
            hash.update(&bytes);
            file.write_all(&bytes).await.map_err(no_room)?;
        }
        file.sync_all().await.map_err(no_room)?;
        Ok((files::hex(&hash.finalize()) == sum).then_some(tmp))
    }

    async fn install(self: &Arc<Self>, tmp: PathBuf, rel: String, aside: Option<PathBuf>) -> Result<(), &'static str> {
        let me = Arc::clone(self);
        blocking(move || {
            let Some(path) = files::place(&me.dir, &rel) else { return Ok(()) };
            if let Some(parent) = path.parent() {
                relay_config::private::make_private_dir(parent)?;
            }
            let fitted = (rel == files::CONFIG).then(|| me.fitted(&tmp)).transpose()?;
            let _one = lock(&me.installing);
            me.still_waiting()?;
            if aside.is_some() && path.exists() {
                if rel == files::CONFIG {
                    // Copied, not moved: without it a start now would be one of a new install.
                    if let Some(folder) = &aside {
                        std::fs::copy(&path, folder.join(&rel))?;
                    }
                } else {
                    put_away(&path, aside.as_deref(), &rel)?;
                }
            }
            match fitted {
                Some(text) => relay_config::private::write_private(&path, &me.dir.join(WORK).join("config"), &text),
                None => std::fs::rename(&tmp, &path),
            }
        })
        .await
        .ok_or(CUT_SHORT)?
        .map_err(no_room)
    }

    /// The other one's config.json, made to fit this computer. Blocks.
    fn fitted(&self, tmp: &Path) -> std::io::Result<String> {
        let theirs: Value = serde_json::from_slice(&std::fs::read(tmp)?).map_err(std::io::Error::other)?;
        let (nics, same_computer) = lock(&self.inner).saved.as_ref().map_or_default(|s| (s.peer.nics.clone(), s.same_computer));
        let mine = lock(&self.inner).mine.nics.clone();
        let here = files::Here { ports: files::match_ports(&nics, &mine), sound: self.sound_cards(), same_computer };
        serde_json::to_string_pretty(&files::fit(theirs, &self.settings.read_raw(), &here)).map_err(std::io::Error::other)
    }

    async fn install_database(self: &Arc<Self>, tmp: PathBuf, aside: Option<PathBuf>) -> Result<(), &'static str> {
        let me = Arc::clone(self);
        blocking(move || {
            let db = crate::app::database_path();
            let _one = lock(&me.installing);
            me.still_waiting()?;
            // Its log belongs to the database it was written for, and goes first.
            for side in ["-wal", "-shm", ""] {
                if side.is_empty() && aside.is_none() {
                    continue;
                }
                put_away(&beside(&db, side), aside.as_deref(), &format!("relay.db{side}"))?;
            }
            move_to(&tmp, &db)
        })
        .await
        .ok_or(CUT_SHORT)?
        .map_err(no_room)
    }
}

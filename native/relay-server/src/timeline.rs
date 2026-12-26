//! The incident timeline (#1147): what just changed, from core and from the modules through `relay_core::timeline`.
//!
//! An entry is handed to a bounded queue and written by one task, so nothing that reports waits for the database; a full
//! queue drops entries and says how many. The table is bounded by age and by rows. Operator actions come from the audit
//! log, without their detail or address, and without anything about accounts and sign-ins: seeing the timeline needs less
//! than reading the audit log.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use relay_auth::{later, now, Written};
use relay_core::timeline::{self, Event, Kind, Level, Timeline};
use relay_core::{Host, Manifest, Registry};
use serde_json::{json, Value};
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};
use tokio::sync::mpsc;

use crate::accounts::Accounts;
use crate::serve::Conn;

/// The name core finds the [`Store`] under (the board widget).
pub const STORE: &str = "core.timeline.store";
/// Entries waiting to be written.
const QUEUE: usize = 1024;
/// Entries older than this are deleted.
pub const KEEP_DAYS: i64 = 14;
/// And the oldest beyond this many.
pub const KEEP_ROWS: i64 = 20_000;
/// The old rows are cleared after this many writes.
const PRUNE_EVERY: u32 = 500;
/// The most one look at the page answers, and the most an export holds.
const PAGE: i64 = 200;
const EXPORT: i64 = KEEP_ROWS;

/// Audit areas that are about accounts and signing in: they stay in the audit log.
const PRIVATE: [&str; 9] = ["auth", "account", "user", "users", "token", "tokens", "device", "setup", "audit"];
/// Areas of core whose entries with nobody behind them belong here too. A module reports its own through the Host.
const UNATTENDED: [&str; 2] = ["captions", "automation"];

/// Where entries are kept.
pub struct Store {
    pool: SqlitePool,
    queue: mpsc::Sender<(String, Event)>,
    dropped: AtomicU64,
}

/// What a look asks for. Times are the ISO UTC text the table holds.
#[derive(Default, Clone, Debug)]
pub struct Search {
    pub since: Option<String>,
    pub until: Option<String>,
    /// Only warnings and errors.
    pub problems: bool,
    pub kind: String,
    pub source: String,
    pub actor: String,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: i64,
    pub at: String,
    /// `at` as seconds since 1970.
    pub unix: i64,
    pub kind: String,
    pub level: String,
    pub source: String,
    pub actor: String,
    pub summary: String,
}

impl Entry {
    /// The time of day in `zone`, `"14:05"`.
    pub fn clock(&self, zone: &str) -> String {
        let (_, minute) = relay_core::schedules::local_of_utc(self.unix.div_euclid(60), zone);
        format!("{:02}:{:02}", minute / 60, minute % 60)
    }

    fn json(&self) -> Value {
        json!({"id": self.id, "at": self.at, "kind": self.kind, "level": self.level, "source": self.source, "actor": self.actor, "summary": self.summary})
    }
}

impl Store {
    /// Make the store, offer it to core and the modules as [`timeline::TIMELINE`], and write what arrives until `shutdown`.
    pub fn start(pool: SqlitePool, host: &Host, shutdown: relay_core::Shutdown) -> Arc<Self> {
        let (queue, mut heard) = mpsc::channel::<(String, Event)>(QUEUE);
        let store = Arc::new(Self { pool, queue, dropped: AtomicU64::new(0) });
        let into = Arc::clone(&store);
        host.provide("core", timeline::TIMELINE, Arc::new(Timeline(Box::new(move |event| into.add(event)))));
        let me = Arc::clone(&store);
        tokio::spawn(async move {
            me.prune().await;
            let mut written = 0u32;
            loop {
                let next = tokio::select! {
                    () = shutdown.wait() => break,
                    next = heard.recv() => next,
                };
                let Some((at, event)) = next else { break };
                me.write(&at, &event).await;
                let lost = me.dropped.swap(0, Ordering::Relaxed);
                if lost > 0 {
                    let summary = format!("{lost} entries were not recorded: too much happened at once.");
                    me.write(&now(), &Event { kind: Kind::Connection, level: Level::Warning, source: "relay".into(), actor: String::new(), summary }).await;
                }
                written = written.wrapping_add(1);
                if written.is_multiple_of(PRUNE_EVERY) {
                    me.prune().await;
                }
            }
        });
        store
    }

    /// Hand one entry over. Never blocks.
    fn add(&self, event: Event) {
        if self.queue.try_send((now(), event)).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    async fn write(&self, at: &str, event: &Event) {
        let written = sqlx::query("insert into timeline_events (happened_at, kind, level, source, actor, summary) values (?, ?, ?, ?, ?, ?)")
            .bind(at)
            .bind(event.kind.word())
            .bind(event.level.word())
            .bind(&event.source)
            .bind(&event.actor)
            .bind(&event.summary)
            .execute(&self.pool)
            .await;
        if let Err(e) = written {
            tracing::warn!("a timeline entry was not written: {e}");
        }
    }

    async fn prune(&self) {
        let old = sqlx::query("delete from timeline_events where happened_at < ? or id <= (select max(id) from timeline_events) - ?")
            .bind(later(-KEEP_DAYS * 86_400))
            .bind(KEEP_ROWS)
            .execute(&self.pool)
            .await;
        if let Err(e) = old {
            tracing::warn!("old timeline entries were not cleared: {e}");
        }
    }

    /// The matching entries, newest first, at most `limit`.
    pub async fn search(&self, wanted: &Search, limit: i64) -> Result<Vec<Entry>, sqlx::Error> {
        let mut q: QueryBuilder<Sqlite> = QueryBuilder::new("select id, happened_at, cast(strftime('%s', happened_at) as integer) as unix, kind, level, source, actor, summary from timeline_events where 1 = 1");
        if let Some(since) = &wanted.since {
            q.push(" and happened_at >= ").push_bind(since.clone());
        }
        if let Some(until) = &wanted.until {
            q.push(" and happened_at <= ").push_bind(until.clone());
        }
        if wanted.problems {
            q.push(" and level <> 'info'");
        }
        for (column, value) in [("kind", &wanted.kind), ("source", &wanted.source), ("actor", &wanted.actor)] {
            if !value.is_empty() {
                q.push(" and ").push(column).push(" = ").push_bind(value.clone());
            }
        }
        if !wanted.text.is_empty() {
            q.push(" and instr(lower(summary), lower(").push_bind(wanted.text.clone()).push(")) > 0");
        }
        q.push(" order by id desc limit ").push_bind(limit);
        let rows = q.build().fetch_all(&self.pool).await?;
        Ok(rows
            .iter()
            .map(|r| Entry {
                id: r.get("id"),
                at: r.get("happened_at"),
                unix: r.get("unix"),
                kind: r.get("kind"),
                level: r.get("level"),
                source: r.get("source"),
                actor: r.get("actor"),
                summary: r.get("summary"),
            })
            .collect())
    }

    /// The sources and people there are to filter by.
    async fn choices(&self) -> Result<(Vec<String>, Vec<String>), sqlx::Error> {
        let sources = sqlx::query_scalar("select distinct source from timeline_events where source <> '' order by source limit 100").fetch_all(&self.pool).await?;
        let actors = sqlx::query_scalar("select distinct actor from timeline_events where actor <> '' order by actor limit 100").fetch_all(&self.pool).await?;
        Ok((sources, actors))
    }

    /// The entries of one stretch of time as CSV, oldest first (the post-service pack).
    pub async fn csv_between(&self, since: String, until: String) -> Result<String, sqlx::Error> {
        let wanted = Search { since: Some(since), until: Some(until), ..Search::default() };
        Ok(csv(&self.search(&wanted, EXPORT).await?))
    }
}

/// Oldest first, as a spreadsheet opens it. A field that would be read as a formula is made plain text.
fn csv(newest_first: &[Entry]) -> String {
    let field = |v: &str| {
        let guard = if v.starts_with(['=', '+', '-', '@']) { "'" } else { "" };
        format!("\"{guard}{}\"", v.replace('"', "\"\""))
    };
    let mut out = String::from("time (UTC),kind,level,source,person,what\r\n");
    for e in newest_first.iter().rev() {
        let row = [&e.at, &e.kind, &e.level, &e.source, &e.actor, &e.summary].map(|v| field(v));
        out.push_str(&row.join(","));
        out.push_str("\r\n");
    }
    out
}

/// Put an audit entry that was just written on the timeline, when it is something that changed the show.
pub fn from_audit(host: &Host, modules: &Registry, written: &Written<'_>) {
    let (action, actor) = (written.action, written.actor);
    let area = action.split('.').next().unwrap_or_default();
    if PRIVATE.contains(&area) || (actor.is_empty() && !UNATTENDED.contains(&area)) {
        return;
    }
    let mut summary = std::borrow::Cow::Borrowed(written.summary);
    let (kind, source) = match action {
        // The target is the module's id.
        "module.switch" => (Kind::Module, written.target),
        // The route says whose it is: `POST /api/admin/<area>/...`.
        "api.change" => {
            let (method, path) = written.summary.split_once(' ').unwrap_or_default();
            let area = path.strip_prefix("/api/admin/").unwrap_or_default().split('/').next().unwrap_or_default();
            if PRIVATE.contains(&area) {
                return;
            }
            let module = modules.owner_of(path);
            summary = change_in_words(host, module, method, path).into();
            (Kind::Action, module.map_or(area, |m| m.id))
        }
        "automation.fire" => (Kind::Cue, area),
        _ => (Kind::Action, area),
    };
    // Changes to who may sign in are the audit log's, however they were made.
    if PRIVATE.contains(&source) {
        return;
    }
    let level = if action == "captions.no_sound" { Level::Warning } else { Level::Info };
    timeline::add_by(host, source, kind, level, actor, &summary);
}

/// A change known only by its request, for a person: the name of the command that sends that request, and otherwise the module (or
/// the part of core) and the words of the path. An id in the path (anything with a digit or an escape in it) is left out.
fn change_in_words(host: &Host, module: Option<&Manifest>, method: &str, path: &str) -> String {
    let label = relay_core::commands::label_of(host, method, path);
    let plain = |part: &str| part.replace(['-', '_'], " ");
    let (name, rest) = if let Some(m) = module {
        let rest = m.route_prefixes.iter().filter_map(|p| path.strip_prefix(p)).min_by_key(|rest| rest.len()).unwrap_or_default();
        (m.name.to_owned(), rest)
    } else {
        let rest = path.strip_prefix("/api/admin/").unwrap_or_default();
        let (area, rest) = rest.split_once('/').unwrap_or((rest, ""));
        (plain(area), rest)
    };
    if let Some(label) = label {
        return if module.is_some() { format!("{name}: {label}") } else { label.to_owned() };
    }
    let word = |part: &&str| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphabetic() || c == '-' || c == '_');
    let what = rest.split('/').filter(word).map(plain).collect::<Vec<_>>().join(", ");
    match (method, what.as_str()) {
        (_, "") if name.is_empty() => "Changed a setting".to_owned(),
        (_, "") => format!("Changed {name}"),
        ("DELETE", _) => format!("Removed from {name}: {what}"),
        _ => format!("Changed {name}: {what}"),
    }
}

/// A trigger core or a module reported (the automation engine hears them all), as an entry. Alerts and single streams are
/// told with more detail elsewhere, so they are left out here.
pub fn from_trigger(host: &Host, trigger: &str, value: &str) {
    // A module's health is told with its id by `watch_modules`.
    let (area, _) = trigger.split_once('.').unwrap_or((trigger, ""));
    if matches!(area, "alert" | "air" | "module") {
        return;
    }
    let kind = if area == "captions" { Kind::Stream } else { Kind::Cue };
    let label = host
        .using::<relay_core::automation::Trigger>(&format!("{}{trigger}", relay_core::automation::TRIGGER))
        .map_or(trigger, |t| t.label);
    let summary = if value.is_empty() { label.to_owned() } else { format!("{label}: {value}") };
    timeline::add(host, area, kind, Level::Info, &summary);
}

/// One watched stream changed, as the shared stream board saw it.
pub fn from_stream(host: &Host, source: &str, label: &str, change: crate::status::Change) {
    use crate::status::Change;
    let (level, what) = match change {
        Change::Started => (Level::Info, "went on air"),
        Change::Stopped => (Level::Warning, "stopped streaming"),
        Change::Lost => (Level::Error, "lost contact while on air"),
        Change::Recovered => (Level::Info, "is on air again"),
    };
    timeline::add(host, source, Kind::Stream, level, &format!("{label} {what}"));
}

/// An alert or message event of core's alerts (`alert.sent`, `alert.seen`, `message.sent`, ...). A message's words are not kept.
pub fn from_alert(host: &Host, data: &Value) {
    let text = |k: &str| data[k].as_str().unwrap_or("");
    let event = text("event");
    let name = if text("button").is_empty() { "An alert" } else { text("button") };
    let (level, summary) = match event {
        "message.sent" => (Level::Info, "A stage message was sent".to_owned()),
        "alert.sent" => (Level::Warning, format!("Alert raised: {name}")),
        "alert.seen" => (Level::Info, format!("Alert acknowledged: {name}")),
        _ => match event.strip_prefix("alert.") {
            Some(how) => (Level::Info, format!("Alert cleared: {name} ({how})")),
            None => return,
        },
    };
    let actor = if event.ends_with(".sent") { text("from") } else { "" };
    timeline::add_by(host, "alerts", Kind::Alert, level, actor, &summary);
}

// ------------------------------------------------------------------------------------------------------------------- routes

struct Ctx {
    store: Arc<Store>,
    acc: Arc<Accounts>,
}

pub fn routes(store: Arc<Store>, acc: Arc<Accounts>) -> Router {
    Router::new()
        .route("/api/admin/timeline", get(list))
        .route("/api/admin/timeline/export", get(export))
        .with_state(Arc::new(Ctx { store, acc }))
}

fn query(req: &Request) -> Vec<(String, String)> {
    serde_urlencoded::from_str(req.uri().query().unwrap_or_default()).unwrap_or_default()
}

/// `minutes` (the last so many), `problems=1`, `kind`, `source`, `actor` and `q`; anything else is ignored.
fn wanted(query: &[(String, String)]) -> Search {
    let get = |k: &str| query.iter().find(|(name, _)| name == k).map_or("", |(_, v)| v.as_str());
    let cut = |k: &str| get(k).chars().take(timeline::NAME_MAX).collect::<String>();
    let minutes = get("minutes").parse::<i64>().ok().filter(|m| *m > 0);
    Search {
        since: minutes.map(|m| later(-m.min(KEEP_DAYS * 24 * 60) * 60)),
        until: None,
        problems: get("problems") == "1",
        kind: Kind::ALL.iter().map(|k| k.word()).find(|w| *w == get("kind")).unwrap_or_default().to_owned(),
        source: cut("source"),
        actor: cut("actor"),
        text: cut("q"),
    }
}

async fn viewing(c: &Ctx, headers: &HeaderMap, conn: Option<Conn>) -> Result<(), Response> {
    c.acc.caller(headers, conn, Some("timeline.view")).await.map(drop)
}

fn failed(e: &sqlx::Error) -> Response {
    tracing::error!("the timeline could not be read: {e}");
    crate::accounts::detail(503, "The database is down.")
}

async fn list(State(c): State<Arc<Ctx>>, conn: Option<axum::Extension<Conn>>, req: Request) -> Response {
    if let Err(r) = viewing(&c, req.headers(), conn.map(|x| x.0)).await {
        return r;
    }
    let asked = wanted(&query(&req));
    let found = async { Ok::<_, sqlx::Error>((c.store.search(&asked, PAGE + 1).await?, c.store.choices().await?)) };
    let (mut entries, (sources, actors)) = match found.await {
        Ok(f) => f,
        Err(e) => return failed(&e),
    };
    let more = entries.len() > usize::try_from(PAGE).unwrap_or(usize::MAX);
    entries.truncate(usize::try_from(PAGE).unwrap_or(usize::MAX));
    let kinds: Vec<&str> = Kind::ALL.iter().map(|k| k.word()).collect();
    let entries: Vec<Value> = entries.iter().map(Entry::json).collect();
    let body = json!({"entries": entries, "more": more, "kinds": kinds, "sources": sources, "actors": actors, "keep_days": KEEP_DAYS});
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// The same filters as the list, as a file: CSV, or `format=json`.
async fn export(State(c): State<Arc<Ctx>>, conn: Option<axum::Extension<Conn>>, req: Request) -> Response {
    if let Err(r) = viewing(&c, req.headers(), conn.map(|x| x.0)).await {
        return r;
    }
    let asked = query(&req);
    let entries = match c.store.search(&wanted(&asked), EXPORT).await {
        Ok(f) => f,
        Err(e) => return failed(&e),
    };
    let (body, media, ext) = if asked.iter().any(|(k, v)| k == "format" && v == "json") {
        let all: Vec<Value> = entries.iter().rev().map(Entry::json).collect();
        (json!({"entries": all}).to_string(), "application/json", "json")
    } else {
        (csv(&entries), "text/csv; charset=utf-8", "csv")
    };
    let name = format!("attachment; filename=\"relay-timeline.{ext}\"");
    ([(header::CONTENT_TYPE, media.to_owned()), (header::CONTENT_DISPOSITION, name)], body).into_response()
}

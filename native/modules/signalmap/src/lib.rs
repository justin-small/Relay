//! Signal map (`app/modules/signalmap`, #262; ported in #679): a patch list the operator pastes (CH, NAME, PORT, SOCKET, UPSTREAM), joined with the live Dante
//! routing, so each patched channel shows whether it is on the network, received and resolving. Shown as a table and as a node graph (patch, Dante channel and
//! the switch port UniFi reports, receiver); a desk's show-file patch can fill the list. A module (#157): switched on and off at run time. It works with Dante off
//! (the list shows as pasted, with no live column) and reads other modules only through what they offer: `dante.routing`, `gear.unifi` and `patch.audio_mixers`.

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "signalmap";

pub mod patch;
pub mod routes;
pub mod web;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use axum::Router;
use relay_core::caps::{TraceSource, TRACE_PREFIX};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, HealthState, Host, Manifest, Module, Permission};
use serde_json::Value;
use sqlx::SqlitePool;

use crate::routes::Ctx;

pub const MANIFEST: Manifest = Manifest {
    id: "signalmap",
    name: "Signal map",
    version: "1.0.0",
    summary: "Paste the patch list (channel, name, port, socket, upstream) and see each line against the live Dante routing: which channels are on the network, which nobody receives and which cannot resolve.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#signal-map",
    uses: &["dante", "audio_mixers", "unifi"],
    route_prefixes: &["/api/admin/signalmap"],
    renamed_from: "",
    section: "Sound",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "signalmap.view", label: "See the patch list against the live Dante routing", group: "Signal map", min_role: "viewer" },
    Permission { id: "signalmap.manage", label: "Paste, replace or remove the patch list", group: "Signal map", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "signalmap",
    title: "Signal map",
    template: "signalmap.html",
    icon: r#"<circle cx="3" cy="4" r="1.5"/><circle cx="3" cy="12" r="1.5"/><circle cx="13" cy="8" r="1.5"/><path d="M4.5 4h3l3 4M4.5 12h3l3-4"/>"#,
    permission: "",
    tab_of: "",
}];

/// The table Python's migration made, applied the first time the module starts under the namespace `signalmap` (the same row `db.migrate` writes).
const MIGRATIONS: [(&str, &str); 2] = [
    ("0001_patch", include_str!("../../../../app/modules/signalmap/migrations/0001_patch.sql")),
    ("0002_origin", include_str!("../../../../app/modules/signalmap/migrations/0002_origin.sql")),
];

#[derive(Default)]
pub struct SignalMap {
    ctx: OnceLock<Ctx>,
    /// The last start could not open the patch list's table.
    database_failed: AtomicBool,
}

impl SignalMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Use `pool` for the patch list now (a test makes its own database; the server hands one over when the module starts).
    pub fn use_database(&self, pool: Option<SqlitePool>) {
        if let Some(c) = self.ctx.get() {
            *c.pool.lock().unwrap_or_else(PoisonError::into_inner) = pool;
        }
    }
}

/// Make the module's table and remember that it did (`schema_migrations`, as `db.migrate("signalmap", ...)` does).
pub async fn migrate(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::query("create table if not exists schema_migrations (namespace text not null, version text not null, applied_at text not null default (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')), primary key (namespace, version))")
        .execute(pool)
        .await?;
    // The write lock at the start: a transaction that reads and then writes is refused with "database is locked" at once.
    let mut tx = relay_core::db::write(pool).await?;
    let done: Vec<String> = sqlx::query_scalar("select version from schema_migrations where namespace = 'signalmap'").fetch_all(&mut *tx).await?;
    for (version, sql) in MIGRATIONS {
        if done.iter().any(|d| d == version) {
            continue;
        }
        sqlx::raw_sql(sql).execute(&mut *tx).await?;
        sqlx::query("insert into schema_migrations (namespace, version) values ('signalmap', ?)").bind(version).execute(&mut *tx).await?;
    }
    tx.commit().await
}

impl Module for SignalMap {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    /// The module keeps nothing in config.json: the patch list is in the database.
    fn clean(&self, _raw: &Value) -> Value {
        serde_json::json!({})
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["signalmap.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["signalmap.css"]
    }

    fn routes(&self) -> Router {
        match self.ctx.get() {
            Some(c) => routes::router(c.clone()),
            None => Router::new(),
        }
    }

    fn attach(&self, host: &Host) {
        let _ = self.ctx.set(Ctx { host: host.clone(), pool: Arc::new(Mutex::new(None)) });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            commands::offer(&host, MANIFEST.id, "signalmap.status", Command::get("Signal map", "The patch list checked against the live Dante routing.", "signalmap.view", "/api/admin/signalmap"));
            // Without the database the page answers 503 until it is there, as it did in Python.
            let mut opened = false;
            if let Some(pool) = host.using::<SqlitePool>(relay_core::screens::DB) {
                if migrate(&pool).await.is_ok() {
                    self.use_database(Some((*pool).clone()));
                    opened = true;
                }
            }
            self.database_failed.store(!opened, Ordering::Relaxed);
            if let Some(ctx) = self.ctx.get().cloned() {
                let hops = Box::new(move || -> BoxFuture<'static, Vec<Value>> {
                    let ctx = ctx.clone();
                    Box::pin(async move { ctx.hops().await })
                });
                host.provide(MANIFEST.id, &format!("{TRACE_PREFIX}{KEY}"), Arc::new(TraceSource { permission: "signalmap.view", hops }));
            }
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.database_failed.store(false, Ordering::Relaxed);
            if let Some(ctx) = self.ctx.get() {
                ctx.host.withdraw_all(MANIFEST.id);
            }
        })
    }

    fn health(&self) -> Health {
        if self.database_failed.load(Ordering::Relaxed) {
            return Health::new(HealthState::Error, "The patch list cannot be read: the database did not open.");
        }
        Health::idle()
    }
}

use relay_core::commands::{self, Command};

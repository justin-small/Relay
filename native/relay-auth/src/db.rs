//! Opening relay.db. The file is SQLite in WAL mode, owner-only, in the layout the Python server used. A new file gets
//! `schema.sql` (the auth tables) and the auth versions recorded in `schema_migrations`; then every core migration the file
//! has not recorded ([`MIGRATIONS`], the files of `app/migrations`) is applied, in order and in the same transaction, as
//! Python's `db.init` did (#664). A failing file rolls the whole run back.

use std::path::Path;
use std::str::FromStr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::SqlitePool;
use time::format_description::FormatItem;
use time::macros::format_description;
use time::OffsetDateTime;

use crate::hash::Cost;

/// The core migrations that make the auth tables (app/migrations): users, API tokens, the audit log, preferences, devices,
/// the session user agent and token permissions.
pub const AUTH_VERSIONS: [&str; 7] =
    ["0001_users", "0002_api_tokens", "0003_audit_log", "0004_user_prefs", "0009_devices", "0010_session_agent", "0019_api_token_scopes"];

const SCHEMA: &str = include_str!("../schema.sql");

/// Every core migration, in the order they run. A new file in `app/migrations` is added here (`tests/auth.rs` checks).
pub const MIGRATIONS: [(&str, &str); 22] = [
    ("0001_users", include_str!("../../../app/migrations/0001_users.sql")),
    ("0002_api_tokens", include_str!("../../../app/migrations/0002_api_tokens.sql")),
    ("0003_audit_log", include_str!("../../../app/migrations/0003_audit_log.sql")),
    ("0004_user_prefs", include_str!("../../../app/migrations/0004_user_prefs.sql")),
    ("0005_alert_history", include_str!("../../../app/migrations/0005_alert_history.sql")),
    ("0006_person_links", include_str!("../../../app/migrations/0006_person_links.sql")),
    ("0007_directory_items", include_str!("../../../app/migrations/0007_directory_items.sql")),
    ("0008_screens_places", include_str!("../../../app/migrations/0008_screens_places.sql")),
    ("0009_devices", include_str!("../../../app/migrations/0009_devices.sql")),
    ("0010_session_agent", include_str!("../../../app/migrations/0010_session_agent.sql")),
    ("0011_gear_racks", include_str!("../../../app/migrations/0011_gear_racks.sql")),
    ("0012_ports", include_str!("../../../app/migrations/0012_ports.sql")),
    ("0013_cables", include_str!("../../../app/migrations/0013_cables.sql")),
    ("0014_channels", include_str!("../../../app/migrations/0014_channels.sql")),
    ("0015_routes", include_str!("../../../app/migrations/0015_routes.sql")),
    ("0016_connections", include_str!("../../../app/migrations/0016_connections.sql")),
    ("0017_racks", include_str!("../../../app/migrations/0017_racks.sql")),
    ("0018_netwatch", include_str!("../../../app/migrations/0018_netwatch.sql")),
    ("0019_api_token_scopes", include_str!("../../../app/migrations/0019_api_token_scopes.sql")),
    ("0020_organization", include_str!("../../../app/migrations/0020_organization.sql")),
    ("0021_building_roles", include_str!("../../../app/migrations/0021_building_roles.sql")),
    ("0022_timeline", include_str!("../../../app/migrations/0022_timeline.sql")),
];

async fn record(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>, version: &str) -> Result<(), sqlx::Error> {
    sqlx::query("insert into schema_migrations (namespace, version) values ('core', ?)").bind(version).execute(&mut **tx).await?;
    Ok(())
}
const STAMP: &[FormatItem<'static>] = format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]Z");

/// The timestamp text every time column holds (`db.now()` in Python): UTC ISO, which sorts correctly.
pub fn now() -> String {
    later(0)
}

/// The timestamp `seconds` from now (negative for the past).
pub fn later(seconds: i64) -> String {
    let at = OffsetDateTime::now_utc() + time::Duration::seconds(seconds);
    at.format(STAMP).unwrap_or_default()
}

type Hook = Arc<dyn Fn(i64) + Send + Sync>;
type Recorded = Arc<OnceLock<Box<dyn Fn(&Written<'_>) + Send + Sync>>>;

/// An audit entry that was just written, without its detail or the address it came from.
pub struct Written<'a> {
    pub action: &'a str,
    pub summary: &'a str,
    pub target: &'a str,
    /// The person's name, or their username; `""` when nobody is behind it.
    pub actor: &'a str,
}

/// Accounts, sessions, tokens, devices and the audit log, on one database.
#[derive(Clone)]
pub struct Auth {
    pub(crate) pool: SqlitePool,
    pub(crate) cost: Cost,
    hooks: Arc<Mutex<Vec<Hook>>>,
    pub(crate) recorded: Recorded,
}

impl Auth {
    /// Open (and, for a new file, create) the database. The error text is for the log and the console, never a response.
    pub async fn open(path: &Path, cost: Cost) -> Result<Auth, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        }
        make_private(path)?;
        let options = SqliteConnectOptions::from_str("sqlite://")
            .map_err(|e| e.to_string())?
            .filename(path)
            .create_if_missing(true)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_millis(5000));
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await
            .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        let auth = Auth { pool, cost, hooks: Arc::default(), recorded: Arc::default() };
        auth.prepare().await?;
        Ok(auth)
    }

    async fn prepare(&self) -> Result<(), String> {
        let text = |e: sqlx::Error| e.to_string();
        // The write lock from the start: two programs opening one file do not both apply a migration.
        let mut tx = self.pool.begin_with("begin immediate").await.map_err(text)?;
        let tables: Vec<String> =
            sqlx::query_scalar("select name from sqlite_master where type = 'table'").fetch_all(&mut *tx).await.map_err(text)?;
        if tables.is_empty() {
            sqlx::raw_sql(SCHEMA).execute(&mut *tx).await.map_err(text)?;
            sqlx::raw_sql(
                "create table schema_migrations (namespace text not null, version text not null,\
                 applied_at text not null default (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')), primary key (namespace, version))",
            )
            .execute(&mut *tx)
            .await
            .map_err(text)?;
            for v in AUTH_VERSIONS {
                record(&mut tx, v).await.map_err(text)?;
            }
        } else if !tables.iter().any(|t| t == "schema_migrations") {
            return Err("relay.db has tables but no schema_migrations: it is not a Relay database".into());
        }
        let done: Vec<String> =
            sqlx::query_scalar("select version from schema_migrations where namespace = 'core'").fetch_all(&mut *tx).await.map_err(text)?;
        // A newer Relay wrote this database. It still opens (going back a version must work), but the log says so.
        let newer: Vec<&str> = done.iter().map(String::as_str).filter(|d| !MIGRATIONS.iter().any(|(v, _)| v == d) && !AUTH_VERSIONS.contains(d)).collect();
        if !newer.is_empty() {
            tracing::warn!("relay.db was changed by a newer version of Relay (core migrations {}): some of its data may not show or be kept", newer.join(", "));
        }
        for (version, sql) in MIGRATIONS {
            if done.iter().any(|d| d == version) {
                continue;
            }
            sqlx::raw_sql(sql).execute(&mut *tx).await.map_err(|e| format!("core migration {version} failed: {e}"))?;
            record(&mut tx, version).await.map_err(text)?;
            tracing::info!("applied migration core/{version}");
        }
        tx.commit().await.map_err(text)
    }

    /// Call `hook(user_id)` whenever every sign-in of a user has ended (password changed or reset, account turned off or
    /// deleted, "sign out everywhere"). A module holds one; core never names a module.
    pub fn on_signed_out(&self, hook: impl Fn(i64) + Send + Sync + 'static) {
        self.hooks.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(Arc::new(hook));
    }

    /// Call `hook` after each audit entry is written (the incident timeline). One hook, which must not block.
    pub fn on_recorded(&self, hook: impl Fn(&Written<'_>) + Send + Sync + 'static) {
        let _ = self.recorded.set(Box::new(hook));
    }

    pub(crate) fn signed_out(&self, user_id: i64) {
        let hooks: Vec<Hook> = self.hooks.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        for hook in hooks {
            hook(user_id);
        }
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}

#[cfg(unix)]
fn make_private(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    if !path.exists() {
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path).map_err(|e| e.to_string())?;
    }
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    Ok(())
}

#[cfg(not(unix))]
fn make_private(_path: &Path) -> Result<(), String> {
    Ok(())
}

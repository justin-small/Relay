//! Crew's rows in relay.db: the tables Python's migrations made (`app/modules/crew/migrations`), kept as they are so a Python install and this one share a
//! file. Times are ISO UTC text; an epoch is read with `strftime('%s', ...)`.

use std::collections::BTreeMap;

use serde_json::{json, Value};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

/// Why a call to the store did not give what the page asked for: a sentence for the page (`people.Invalid`) with its status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalid {
    pub status: u16,
    pub text: String,
}

impl Invalid {
    pub fn new(text: &str) -> Self {
        Self { status: 400, text: text.to_owned() }
    }
    pub fn with(status: u16, text: &str) -> Self {
        Self { status, text: text.to_owned() }
    }
}

/// The database failed: the page says "The user database is not available." (503).
impl From<sqlx::Error> for Invalid {
    fn from(e: sqlx::Error) -> Self {
        tracing::warn!("crew: database error: {e}");
        Self { status: 503, text: "The user database is not available.".into() }
    }
}

/// A saved team or position's current name: `(ref, saved name) -> shown name`.
pub type Namer = dyn Fn(&str, &str) -> String + Send + Sync;

pub type Result<T> = std::result::Result<T, Invalid>;

const CORE: [(&str, &str); 2] = [
    ("0006_person_links", include_str!("../../../../app/migrations/0006_person_links.sql")),
    ("0007_directory_items", include_str!("../../../../app/migrations/0007_directory_items.sql")),
];

/// Crew's own migrations, in order (`NNNN_name.sql`).
pub const MIGRATIONS: [(&str, &str); 18] = [
    ("0001_people", include_str!("../../../../app/modules/crew/migrations/0001_people.sql")),
    ("0002_paging", include_str!("../../../../app/modules/crew/migrations/0002_paging.sql")),
    ("0003_calltimes", include_str!("../../../../app/modules/crew/migrations/0003_calltimes.sql")),
    ("0004_chat", include_str!("../../../../app/modules/crew/migrations/0004_chat.sql")),
    ("0005_checkin", include_str!("../../../../app/modules/crew/migrations/0005_checkin.sql")),
    ("0006_checklists", include_str!("../../../../app/modules/crew/migrations/0006_checklists.sql")),
    ("0007_resources", include_str!("../../../../app/modules/crew/migrations/0007_resources.sql")),
    ("0008_devices", include_str!("../../../../app/modules/crew/migrations/0008_devices.sql")),
    ("0009_calltime_sunday_first", include_str!("../../../../app/modules/crew/migrations/0009_calltime_sunday_first.sql")),
    ("0010_links_to_core", include_str!("../../../../app/modules/crew/migrations/0010_links_to_core.sql")),
    ("0011_teams_and_positions_by_ref", include_str!("../../../../app/modules/crew/migrations/0011_teams_and_positions_by_ref.sql")),
    ("0012_calltime_schedule", include_str!("../../../../app/modules/crew/migrations/0012_calltime_schedule.sql")),
    ("0013_core_device", include_str!("../../../../app/modules/crew/migrations/0013_core_device.sql")),
    ("0014_iso_times_and_notifications", include_str!("../../../../app/modules/crew/migrations/0014_iso_times_and_notifications.sql")),
    ("0015_app_phones", include_str!("../../../../app/modules/crew/migrations/0015_app_phones.sql")),
    ("0016_chat_safety", include_str!("../../../../app/modules/crew/migrations/0016_chat_safety.sql")),
    ("0017_unlinked", include_str!("../../../../app/modules/crew/migrations/0017_unlinked.sql")),
    ("0018_checklist_source", include_str!("../../../../app/modules/crew/migrations/0018_checklist_source.sql")),
];

async fn apply(pool: &SqlitePool, namespace: &str, list: &[(&'static str, &'static str)]) -> std::result::Result<(), sqlx::Error> {
    sqlx::query("create table if not exists schema_migrations (namespace text not null, version text not null, applied_at text not null default (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')), primary key (namespace, version))")
        .execute(pool)
        .await?;
    // The write lock at the start: a transaction that reads and then writes is refused with "database is locked" at once.
    let mut tx = relay_core::db::write(pool).await?;
    let done: Vec<String> = sqlx::query_scalar("select version from schema_migrations where namespace = ?").bind(namespace).fetch_all(&mut *tx).await?;
    for (version, sql) in list {
        if done.iter().any(|d| d == version) {
            continue;
        }
        sqlx::raw_sql(*sql).execute(&mut *tx).await?;
        sqlx::query("insert into schema_migrations (namespace, version) values (?, ?)").bind(namespace).bind(version).execute(&mut *tx).await?;
    }
    tx.commit().await
}

/// Make the tables, and first the two core ones a Rust-only install does not have yet (`person_links`, `directory_items`), recorded as core's.
pub async fn migrate(pool: &SqlitePool) -> std::result::Result<(), sqlx::Error> {
    apply(pool, "core", &CORE).await?;
    apply(pool, "crew", &MIGRATIONS).await
}

// ---------------------------------------------------------------------------------------------------------- person links
/// A Planning Center link: `{"id", "name", "suggested_name"}`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Link {
    pub id: String,
    pub name: String,
    pub suggested_name: String,
}

/// Every link in Planning Center: `{user id: link}`.
pub async fn link_rows(pool: &SqlitePool) -> Result<BTreeMap<i64, Link>> {
    let rows = sqlx::query("select user_id, external_id, name, suggested_name from person_links where provider = 'pco'").fetch_all(pool).await?;
    Ok(rows.iter().map(|r| (r.get("user_id"), link(r))).collect())
}

fn link(r: &SqliteRow) -> Link {
    Link { id: r.get("external_id"), name: r.get("name"), suggested_name: r.get::<Option<String>, _>("suggested_name").unwrap_or_default() }
}

pub async fn link_of(pool: &SqlitePool, user_id: i64) -> Result<Option<Link>> {
    let row = sqlx::query("select external_id, name, suggested_name from person_links where user_id = ? and provider = 'pco'").bind(user_id).fetch_optional(pool).await?;
    Ok(row.as_ref().map(link))
}

/// Forget a wrong match, remembering the spelling so it is not suggested again (`directory.unlink`).
pub async fn unlink(pool: &SqlitePool, user_id: i64) -> Result<()> {
    let Some(name) = sqlx::query_scalar::<_, String>("select name from person_links where user_id = ? and provider = 'pco'").bind(user_id).fetch_optional(pool).await? else {
        return Ok(());
    };
    let mut tx = relay_core::db::write(pool).await?;
    // The person too, so the next scan does not link the same two again.
    sqlx::query("insert into crew_unlinked (user_id, external_id) select user_id, external_id from person_links where user_id = ? and provider = 'pco' on conflict do nothing")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("delete from person_links where user_id = ? and provider = 'pco'").bind(user_id).execute(&mut *tx).await?;
    sqlx::query("insert into person_link_dismissed (user_id, provider, name) values (?, 'pco', ?) on conflict (user_id, provider) do update set name = excluded.name")
        .bind(user_id)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Refuse the Planning Center spelling offered for this person's name (`directory.clear_suggestion(dismiss=True)`).
pub async fn dismiss_name(pool: &SqlitePool, user_id: i64) -> Result<()> {
    let Some(name) = sqlx::query_scalar::<_, Option<String>>("select suggested_name from person_links where user_id = ? and provider = 'pco'")
        .bind(user_id)
        .fetch_optional(pool)
        .await?
        .flatten()
    else {
        return Ok(());
    };
    let mut tx = relay_core::db::write(pool).await?;
    sqlx::query("update person_links set suggested_name = null, at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') where user_id = ? and provider = 'pco'").bind(user_id).execute(&mut *tx).await?;
    sqlx::query("insert into person_link_dismissed (user_id, provider, name) values (?, 'pco', ?) on conflict (user_id, provider) do update set name = excluded.name")
        .bind(user_id)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

// ------------------------------------------------------------------------------------------------------------------ people
/// The position a person is scheduled in most often, by user: `{user id: name}` (`usual_positions`), with a renamed position's current name where
/// `current` knows the ref.
pub async fn usual_positions(pool: &SqlitePool, current: &Namer) -> Result<BTreeMap<i64, String>> {
    let rows = sqlx::query("select user_id, position_ref, name, times, last_seen from crew_position_history").fetch_all(pool).await?;
    Ok(most_held(&rows, current))
}

fn most_held(rows: &[SqliteRow], current: &Namer) -> BTreeMap<i64, String> {
    let mut best: BTreeMap<i64, (i64, String, String, String)> = BTreeMap::new();
    for r in rows {
        let (uid, times, seen): (i64, i64, String) = (r.get("user_id"), r.get("times"), r.get("last_seen"));
        let beats = best.get(&uid).is_none_or(|b| (times, &seen) > (b.0, &b.1));
        if beats {
            best.insert(uid, (times, seen, r.get("position_ref"), r.get("name")));
        }
    }
    best.into_iter().map(|(uid, (_, _, reference, name))| (uid, current(&reference, &name))).collect()
}

/// Everyone with an account, their crew role and Planning Center match (`people_list`).
pub async fn people_list(pool: &SqlitePool, current: &Namer) -> Result<Vec<Value>> {
    let rows = sqlx::query(
        "select u.id, u.username, u.name, u.role as account_role, u.disabled, p.crew_role from users u \
         left join crew_profiles p on p.user_id = u.id order by lower(u.name), u.id",
    )
    .fetch_all(pool)
    .await?;
    let linked = link_rows(pool).await?;
    let usual = usual_positions(pool, current).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let id: i64 = r.get("id");
            let own = r.get::<Option<String>, _>("crew_role").unwrap_or_default();
            let usual_here = usual.get(&id).cloned().unwrap_or_default();
            let link = linked.get(&id);
            let crew_role = if own.is_empty() { usual_here.clone() } else { own.clone() };
            json!({"id": id, "username": r.get::<String, _>("username"), "name": r.get::<String, _>("name"),
                   "account_role": r.get::<String, _>("account_role"), "disabled": r.get::<i64, _>("disabled") != 0,
                   "crew_role": crew_role, "crew_role_set": own,
                   "usual_position": usual_here, "linked": link.is_some(),
                   "pc_name": link.map_or_default(|l| l.name.clone()),
                   "suggested_name": link.map_or_default(|l| l.suggested_name.clone())})
        })
        .collect())
}

/// The role to show for one person: the one an admin set, else their usual position (`profile()["crew_role"]`).
pub async fn crew_role(pool: &SqlitePool, user_id: i64, current: &Namer) -> Result<String> {
    let own: Option<String> = sqlx::query_scalar("select crew_role from crew_profiles where user_id = ?").bind(user_id).fetch_optional(pool).await?;
    let own = own.unwrap_or_default();
    if !own.is_empty() {
        return Ok(own);
    }
    let rows = sqlx::query("select user_id, position_ref, name, times, last_seen from crew_position_history where user_id = ?").bind(user_id).fetch_all(pool).await?;
    Ok(most_held(&rows, current).remove(&user_id).unwrap_or_default())
}

/// Set the role an admin chose; empty goes back to the usual position. Returns the role now in effect.
pub async fn set_role(pool: &SqlitePool, user_id: i64, raw: Option<&str>, current: &Namer) -> Result<String> {
    let role = crate::people::clean_role(raw).map_err(|t| Invalid { status: 400, text: t })?;
    let found: Option<i64> = sqlx::query_scalar("select id from users where id = ?").bind(user_id).fetch_optional(pool).await?;
    if found.is_none() {
        return Err(Invalid::with(404, "No such person."));
    }
    sqlx::query(
        "insert into crew_profiles (user_id, crew_role, updated_at) values (?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now')) \
         on conflict (user_id) do update set crew_role = excluded.crew_role, updated_at = excluded.updated_at",
    )
    .bind(user_id)
    .bind(&role)
    .execute(pool)
    .await?;
    if role.is_empty() {
        crew_role(pool, user_id, current).await
    } else {
        Ok(role)
    }
}

// ----------------------------------------------------------------------------------------------------------------- arrivals
/// How long an arrival is kept. Not by plan key: while Planning Center's plans are still loading the key is the day, or only some of the plans.
pub const ARRIVAL_KEPT_S: f64 = 36.0 * 3600.0;

pub async fn forget_old_arrivals(pool: &SqlitePool, now: f64) -> Result<()> {
    sqlx::query("delete from crew_arrivals where arrived_at < strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch')").bind(now - ARRIVAL_KEPT_S).execute(pool).await?;
    Ok(())
}

/// Record the first arrival for this plan; later ones change nothing. Old arrivals are forgotten. Returns when they arrived (epoch).
pub async fn arrive(pool: &SqlitePool, user_id: i64, key: &str, method: &str, now: f64) -> Result<i64> {
    forget_old_arrivals(pool, now).await?;
    sqlx::query("insert into crew_arrivals (plan_id, user_id, arrived_at, method) values (?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch'), ?) on conflict do nothing")
        .bind(key)
        .bind(user_id)
        .bind(now)
        .bind(method)
        .execute(pool)
        .await?;
    Ok(sqlx::query_scalar("select cast(strftime('%s', arrived_at) as integer) from crew_arrivals where plan_id = ? and user_id = ?").bind(key).bind(user_id).fetch_one(pool).await?)
}

/// `(epoch, method)` of this person's arrival for the plan.
pub async fn arrival(pool: &SqlitePool, user_id: i64, key: &str) -> Result<Option<(i64, String)>> {
    let row = sqlx::query("select cast(strftime('%s', arrived_at) as integer) as ts, method from crew_arrivals where plan_id = ? and user_id = ?")
        .bind(key)
        .bind(user_id)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| (r.get("ts"), r.get("method"))))
}

pub async fn clear_arrivals(pool: &SqlitePool, key: &str) -> Result<u64> {
    Ok(sqlx::query("delete from crew_arrivals where plan_id = ?").bind(key).execute(pool).await?.rows_affected())
}

/// The spelling Planning Center suggested for this person's name, if any.
pub async fn suggestion(pool: &SqlitePool, user_id: i64) -> Result<Option<String>> {
    Ok(sqlx::query_scalar::<_, Option<String>>("select suggested_name from person_links where user_id = ? and provider = 'pco'").bind(user_id).fetch_optional(pool).await?.flatten().filter(|n| !n.is_empty()))
}

/// The suggestion was accepted (the account was renamed): clear it, noting who confirmed.
pub async fn clear_suggestion(pool: &SqlitePool, user_id: i64, confirmed_by: i64) -> Result<()> {
    sqlx::query("update person_links set suggested_name = null, confirmed_by = coalesce(?, confirmed_by), at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') where user_id = ? and provider = 'pco'")
        .bind(Some(confirmed_by).filter(|c| *c > 0))
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(())
}

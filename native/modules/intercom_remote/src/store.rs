//! Remote crew's tables (`store.py`, #277): who may connect from outside, and which phones signed in that way. Its sessions are rows of the intercom's
//! `intercom_sessions` with `via = 'remote'` (#529), written by the intercom's socket.

use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

pub const MIGRATIONS: [(&str, &str); 2] = [
    ("0001_remote", include_str!("../../../../app/modules/intercom_remote/migrations/0001_remote.sql")),
    ("0002_sessions_into_intercom", include_str!("../../../../app/modules/intercom_remote/migrations/0002_sessions_into_intercom.sql")),
];

const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%SZ', 'now')";

/// Apply the module's migrations that are not recorded yet, as Python's `db.migrate("intercom_remote", ..)` does. The intercom's tables come first.
pub async fn migrate(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::query("create table if not exists schema_migrations (namespace text not null, version text not null, applied_at text not null default (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')), primary key (namespace, version))")
        .execute(pool)
        .await?;
    // Take the write lock at the start: the intercom is writing as this runs, and a transaction that reads first and writes later is refused with
    // "database is locked" at once, without waiting.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let done: Vec<String> = sqlx::query_scalar("select version from schema_migrations where namespace = 'intercom_remote'").fetch_all(&mut *tx).await?;
    for (version, sql) in MIGRATIONS {
        if done.iter().any(|d| d == version) {
            continue;
        }
        sqlx::raw_sql(sql).execute(&mut *tx).await?;
        sqlx::query("insert into schema_migrations (namespace, version) values ('intercom_remote', ?)").bind(version).execute(&mut *tx).await?;
    }
    tx.commit().await
}

pub async fn allowed(pool: &SqlitePool, user: i64) -> Result<bool, sqlx::Error> {
    let n: i64 = sqlx::query_scalar("select count(*) from intercom_remote_users where user_id = ?").bind(user).fetch_one(pool).await?;
    Ok(n > 0)
}

pub async fn user_exists(pool: &SqlitePool, user: i64) -> Result<bool, sqlx::Error> {
    let n: i64 = sqlx::query_scalar("select count(*) from users where id = ?").bind(user).fetch_one(pool).await?;
    Ok(n > 0)
}

pub async fn set_allowed(pool: &SqlitePool, user: i64, on: bool, actor: Option<i64>) -> Result<(), sqlx::Error> {
    if on {
        sqlx::query(sqlx::AssertSqlSafe(format!("insert into intercom_remote_users (user_id, allowed_at, allowed_by) values (?, {NOW}, ?) on conflict (user_id) do nothing")))
            .bind(user)
            .bind(actor)
            .execute(pool)
            .await?;
    } else {
        sqlx::query("delete from intercom_remote_users where user_id = ?").bind(user).execute(pool).await?;
    }
    Ok(())
}

/// Every user with whether they may connect remotely and how many remote phones they have signed in.
pub async fn people(pool: &SqlitePool) -> Result<Vec<Value>, sqlx::Error> {
    let rows = sqlx::query(
        "select u.id, u.name, u.username, u.role, u.disabled, (r.user_id is not null) as allowed, \
         (select count(*) from intercom_remote_devices rd join intercom_devices d on d.id = rd.device_id where d.user_id = u.id and d.revoked_at is null) as phones \
         from users u left join intercom_remote_users r on r.user_id = u.id order by lower(u.name), u.id",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            json!({"id": r.get::<i64, _>("id"), "name": r.get::<String, _>("name"), "username": r.get::<String, _>("username"), "role": r.get::<String, _>("role"),
                "disabled": r.get::<i64, _>("disabled"), "allowed": r.get::<i64, _>("allowed"), "phones": r.get::<i64, _>("phones")})
        })
        .collect())
}

pub async fn is_remote_device(pool: &SqlitePool, device: i64) -> Result<bool, sqlx::Error> {
    let n: i64 = sqlx::query_scalar("select count(*) from intercom_remote_devices where device_id = ?").bind(device).fetch_one(pool).await?;
    Ok(n > 0)
}

pub async fn add_device(pool: &SqlitePool, device: i64) -> Result<(), sqlx::Error> {
    sqlx::query("insert into intercom_remote_devices (device_id) values (?)").bind(device).execute(pool).await.map(drop)
}

pub async fn sessions(pool: &SqlitePool, limit: i64) -> Result<Vec<Value>, sqlx::Error> {
    let rows = sqlx::query(
        "select s.id, s.user_id, u.name as user_name, s.started_at, s.ended_at, s.end_reason \
         from intercom_sessions s join users u on u.id = s.user_id where s.via = 'remote' order by s.id desc limit ?",
    )
    .bind(limit.clamp(1, 200))
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            json!({"id": r.get::<i64, _>("id"), "user_id": r.get::<i64, _>("user_id"), "user_name": r.get::<String, _>("user_name"),
                "started_at": r.get::<String, _>("started_at"), "ended_at": r.get::<Option<String>, _>("ended_at"), "end_reason": r.get::<Option<String>, _>("end_reason")})
        })
        .collect())
}

/// The remote phones a user has signed in.
pub async fn user_phones(pool: &SqlitePool, user: i64) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar("select rd.device_id from intercom_remote_devices rd join intercom_devices d on d.id = rd.device_id where d.user_id = ? and d.revoked_at is null")
        .bind(user)
        .fetch_all(pool)
        .await
}

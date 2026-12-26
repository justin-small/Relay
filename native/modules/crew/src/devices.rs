//! Wi-Fi check-in devices (`devices.py`, #356): a person's own phones, matched by MAC address or hostname. Each is a part of a core device
//! (`devices`, #528), so forgetting the phone removes both.

use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use crate::store::{Invalid, Result};

pub const LABEL_MAX: usize = 40;
pub const PER_PERSON: i64 = 5;
/// The kind of device part this module holds (`devices.PART`).
pub const PART: &str = "crew_checkin";

/// Which of this module's tables holds the part of a core device being made.
#[derive(Clone, Copy)]
pub(crate) enum Part {
    CheckIn,
    Push,
    App,
}
const UA_MAX: usize = 200;
const NAME_MAX: usize = 60;
const MAX_PER_USER: i64 = 50;

/// `3c:22:fb:5e:90:40` from any spelling of twelve hex digits, else `""`.
pub fn clean_mac(raw: &Value) -> String {
    let Some(text) = raw.as_str() else { return String::new() };
    let hexed: String = text.chars().filter(char::is_ascii_hexdigit).collect::<String>().to_lowercase();
    if hexed.len() != 12 {
        return String::new();
    }
    (0..6).map(|i| &hexed[i * 2..i * 2 + 2]).collect::<Vec<_>>().join(":")
}

/// A network hostname (`^[a-z0-9][a-z0-9.\-_]{0,62}$`), lower-cased, else `""`.
pub fn clean_hostname(raw: &Value) -> String {
    let text = raw.as_str().map_or_default(|s| s.trim().to_lowercase());
    let b = text.as_bytes();
    let ok = !b.is_empty() && b.len() <= 63 && b[0].is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'-' | b'_'));
    if ok { text } else { String::new() }
}

fn label(raw: &Value) -> String {
    raw.as_str().map_or_default(|s| relay_core::text::squeeze(s).chars().take(LABEL_MAX).collect())
}

fn agent(raw: &str) -> String {
    relay_core::text::squeeze(raw).chars().take(UA_MAX).collect()
}

fn default_name(ua: &str) -> &'static str {
    let ua = ua.to_lowercase();
    for (needle, name) in [("iphone", "iPhone"), ("ipad", "iPad"), ("android", "Android phone")] {
        if ua.contains(needle) {
            return name;
        }
    }
    "Browser"
}

fn platform_of(ua: &str) -> &'static str {
    let ua = ua.to_lowercase();
    if ua.contains("iphone") || ua.contains("ipad") {
        "ios"
    } else if ua.contains("android") {
        "android"
    } else {
        "web"
    }
}

/// This person's devices: `{id, kind, value, label, added_at, added_by}` each, oldest first.
pub async fn mine(pool: &SqlitePool, user_id: i64) -> Result<Vec<Value>> {
    let rows = sqlx::query("select id, kind, value, label, added_at, added_by from crew_devices where user_id = ? order by added_at").bind(user_id).fetch_all(pool).await?;
    Ok(rows.iter().map(row).collect())
}

fn row(r: &sqlx::sqlite::SqliteRow) -> Value {
    json!({"id": r.get::<i64, _>("id"), "kind": r.get::<String, _>("kind"), "value": r.get::<String, _>("value"), "label": r.get::<String, _>("label"),
           "added_at": r.get::<String, _>("added_at"), "added_by": r.get::<String, _>("added_by")})
}

/// Everyone's devices with the person's name (`everyone`).
pub async fn everyone(pool: &SqlitePool) -> Result<Vec<Value>> {
    let rows = sqlx::query(
        "select d.id, d.user_id, u.name, d.kind, d.value, d.label, d.added_at, d.added_by from crew_devices d join users u on u.id = d.user_id \
         order by lower(u.name), d.added_at",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let mut v = row(r);
            v["user_id"] = json!(r.get::<i64, _>("user_id"));
            v["name"] = json!(r.get::<String, _>("name"));
            v
        })
        .collect())
}

/// The part that stands for the Relay Crew app on a phone.
pub const APP_PART: &str = "crew_app";

/// Puts the app on this phone on its person's phones list, once. The app's user agent names one install, so
/// forgetting the phone ends that install's sessions and no other.
pub async fn add_app(pool: &SqlitePool, user_id: i64, user_agent: &str) -> Result<()> {
    let ua = agent(user_agent);
    if ua.is_empty() {
        return Err(Invalid::new("That request is not valid."));
    }
    let mut tx = relay_core::db::write(pool).await?;
    let known: Option<i64> = sqlx::query_scalar("select p.id from crew_app_phones p join devices d on d.id = p.device_id where p.user_id = ? and d.user_agent = ?")
        .bind(user_id)
        .bind(&ua)
        .fetch_optional(&mut *tx)
        .await?;
    if known.is_none() {
        let device = for_part(&mut tx, user_id, Part::App, "", &ua).await?;
        sqlx::query("insert into crew_app_phones (user_id, device_id) values (?, ?)").bind(user_id).bind(device).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Note that the app on this phone asked Relay for something. A failure only leaves the old time.
pub async fn app_seen(pool: &SqlitePool, user_id: i64, user_agent: &str) {
    let done = sqlx::query("update devices set last_seen = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') where user_agent = ? and id in (select device_id from crew_app_phones where user_id = ?)")
        .bind(agent(user_agent))
        .bind(user_id)
        .execute(pool)
        .await;
    if let Err(e) = done {
        tracing::warn!("crew: could not note that the app was seen: {e}");
    }
}

/// The core device a new part belongs to: this user's device with the same, non-empty user agent that has no part in `crew_devices` yet, else a new one
/// (`devices.for_part`).
pub(crate) async fn for_part(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>, user_id: i64, part: Part, name: &str, user_agent: &str) -> Result<i64> {
    let ua = agent(user_agent);
    if !ua.is_empty() {
        // plain statements, one per part table, so no SQL is built from a name
        let free: Option<i64> = sqlx::query_scalar(match part {
            Part::CheckIn => "select id from devices where user_id = ? and user_agent = ? and not exists (select 1 from crew_devices c where c.device_id = devices.id) order by id limit 1",
            Part::Push => "select id from devices where user_id = ? and user_agent = ? and not exists (select 1 from crew_push_subs c where c.device_id = devices.id) order by id limit 1",
            Part::App => "select id from devices where user_id = ? and user_agent = ? and not exists (select 1 from crew_app_phones c where c.device_id = devices.id) order by id limit 1",
        })
        .bind(user_id)
        .bind(&ua)
        .fetch_optional(&mut **tx)
        .await?;
        if let Some(id) = free {
            return Ok(id);
        }
    }
    let count: i64 = sqlx::query_scalar("select count(*) from devices where user_id = ?").bind(user_id).fetch_one(&mut **tx).await?;
    if count >= MAX_PER_USER {
        drop_oldest_empty(tx, user_id).await?;
    }
    let shown: String = relay_core::text::squeeze(name).chars().take(NAME_MAX).collect();
    let shown = if shown.is_empty() { default_name(&ua).to_owned() } else { shown };
    Ok(sqlx::query_scalar(
        "insert into devices (user_id, name, platform, user_agent, last_seen, created_at) values (?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), strftime('%Y-%m-%dT%H:%M:%SZ', 'now')) returning id",
    )
    .bind(user_id)
    .bind(shown)
    .bind(platform_of(&ua))
    .bind(&ua)
    .fetch_one(&mut **tx)
    .await?)
}

/// A person at the cap loses their oldest device with no part, if there is one; otherwise the cap holds.
async fn drop_oldest_empty(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>, user_id: i64) -> Result<()> {
    let ids: Vec<i64> = sqlx::query_scalar("select id from devices where user_id = ? order by coalesce(last_seen, created_at), id").bind(user_id).fetch_all(&mut **tx).await?;
    let tables: Vec<String> = sqlx::query_scalar("select name from sqlite_master where type = 'table' and name not like 'sqlite_%'").fetch_all(&mut **tx).await?;
    let mut parts_tables = Vec::new();
    for t in tables {
        let n: i64 = sqlx::query_scalar("select count(*) from pragma_foreign_key_list(?) where \"table\" = 'devices'").bind(&t).fetch_one(&mut **tx).await?;
        if n > 0 {
            parts_tables.push(t);
        }
    }
    for id in ids {
        let mut parts = 0i64;
        for t in &parts_tables {
            // `t` is a table name read from sqlite_master above, never text from a request
            let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("select count(*) from \"{}\" where device_id = ?", t.replace('"', "\"\""))))
                .bind(id)
                .fetch_one(&mut **tx)
                .await?;
            parts += n;
        }
        if parts == 0 {
            sqlx::query("delete from devices where id = ?").bind(id).execute(&mut **tx).await?;
            return Ok(());
        }
    }
    Err(Invalid::new("You have too many devices. Remove one first."))
}

/// Add a device. `by` is `"admin"` or anything else for the person themselves.
pub async fn add(pool: &SqlitePool, user_id: i64, kind: &Value, value: &Value, label_raw: &Value, by: &str, user_agent: &str) -> Result<Value> {
    let (kind, value) = match kind.as_str() {
        Some("mac") => {
            let v = clean_mac(value);
            if v.is_empty() {
                return Err(Invalid::new("That is not a MAC address. It looks like 3c:22:fb:5e:90:40."));
            }
            ("mac", v)
        }
        Some("hostname") => {
            let v = clean_hostname(value);
            if v.is_empty() {
                return Err(Invalid::new("That is not a device name. Use the name the network shows, like justins-iphone."));
            }
            ("hostname", v)
        }
        _ => return Err(Invalid::new("A device is a MAC address or a hostname.")),
    };
    let taken: Option<i64> = sqlx::query_scalar("select user_id from crew_devices where kind = ? and value = ?").bind(kind).bind(&value).fetch_optional(pool).await?;
    if let Some(owner) = taken {
        return Err(Invalid::new(if owner == user_id { "That device is already yours." } else { "That device belongs to someone else. Ask an admin." }));
    }
    let n: i64 = sqlx::query_scalar("select count(*) from crew_devices where user_id = ?").bind(user_id).fetch_one(pool).await?;
    if n >= PER_PERSON {
        return Err(Invalid { status: 400, text: format!("You can add {PER_PERSON} devices. Remove one first.") });
    }
    let shown = label(label_raw);
    let mut tx = relay_core::db::write(pool).await?;
    let core = for_part(&mut tx, user_id, Part::CheckIn, &shown, user_agent).await?;
    sqlx::query(
        "insert into crew_devices (user_id, kind, value, label, added_at, added_by, device_id) values (?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), ?, ?)",
    )
    .bind(user_id)
    .bind(kind)
    .bind(&value)
    .bind(&shown)
    .bind(if by == "admin" { "admin" } else { "self" })
    .bind(core)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let r = sqlx::query("select id, kind, value, label, added_at, added_by from crew_devices where kind = ? and value = ?").bind(kind).bind(&value).fetch_one(pool).await?;
    Ok(row(&r))
}

/// Remove a device; only the owner's own when `user_id` is given. Whether one went.
pub async fn remove(pool: &SqlitePool, device_id: i64, user_id: Option<i64>) -> Result<bool> {
    let done = match user_id {
        None => sqlx::query("delete from crew_devices where id = ?").bind(device_id).execute(pool).await?,
        Some(u) => sqlx::query("delete from crew_devices where id = ? and user_id = ?").bind(device_id).bind(u).execute(pool).await?,
    };
    Ok(done.rows_affected() > 0)
}

/// The people with a device among these network clients (each `{"mac", "hostname", "missing"}`): who is on the church network.
pub async fn present(pool: &SqlitePool, clients: &[Value]) -> Result<Vec<i64>> {
    let seen = |c: &Value| c.get("missing").is_none_or(Value::is_null);
    let macs: Vec<&str> = clients.iter().filter(|c| seen(c)).filter_map(|c| c["mac"].as_str()).filter(|m| !m.is_empty()).collect();
    let names: Vec<&str> = clients.iter().filter(|c| seen(c)).filter_map(|c| c["hostname"].as_str()).filter(|m| !m.is_empty()).collect();
    if macs.is_empty() && names.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query("select user_id, kind, value from crew_devices").fetch_all(pool).await?;
    let mut found: Vec<i64> = rows
        .iter()
        .filter(|r| {
            let (kind, value): (String, String) = (r.get("kind"), r.get("value"));
            (kind == "mac" && macs.contains(&value.as_str())) || (kind == "hostname" && names.contains(&value.as_str()))
        })
        .map(|r| r.get("user_id"))
        .collect();
    found.sort_unstable();
    found.dedup();
    Ok(found)
}

/// What check-in holds for a core device, for the phones list.
pub async fn describe_core(pool: &SqlitePool, core_id: i64) -> Result<Vec<String>> {
    let rows = sqlx::query("select kind, value from crew_devices where device_id = ? order by id").bind(core_id).fetch_all(pool).await?;
    Ok(rows
        .iter()
        .map(|r| format!("{}{}", if r.get::<String, _>("kind") == "mac" { "Wi-Fi check-in by address " } else { "Wi-Fi check-in by name " }, r.get::<String, _>("value")))
        .collect())
}

/// Mark everyone with a device on the network arrived for this plan. Returns who arrived just now.
pub async fn arrive_present(pool: &SqlitePool, clients: &[Value], key: &str, now: f64) -> Result<Vec<i64>> {
    let mut new = Vec::new();
    for uid in present(pool, clients).await? {
        if crate::store::arrival(pool, uid, key).await?.is_none() {
            crate::store::arrive(pool, uid, key, "wifi", now).await?;
            new.push(uid);
        }
    }
    Ok(new)
}

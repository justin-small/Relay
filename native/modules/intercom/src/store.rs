//! Intercom's rows in relay.db (`store.py`, #272): channels, members, each person's choices, the production label and the connection log.
//! The tables are Python's migrations (`app/modules/intercom/migrations`), kept as they are, so a Python install and this one share a file.
//! Times are ISO UTC text (`2026-12-01T09:00:00Z`).

use serde_json::{json, Map, Value};
use sqlx::{Row, SqlitePool};

pub const MODES: [&str; 3] = ["preempt", "party", "queue"];
pub const NAME_MAX: usize = 60;
pub const EVENTS_KEEP_DAYS: i64 = 30;

pub(crate) const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%SZ', 'now')";

/// Why a call did not give what the page asked for: a fixed sentence for the page, with its status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalid {
    pub status: u16,
    pub text: &'static str,
}

impl Invalid {
    pub const fn new(text: &'static str) -> Self {
        Self { status: 400, text }
    }
    pub const fn with(status: u16, text: &'static str) -> Self {
        Self { status, text }
    }
}

/// The database failed: the cause goes to the log, the page gets a sentence.
impl From<sqlx::Error> for Invalid {
    fn from(e: sqlx::Error) -> Self {
        tracing::warn!("intercom: database error: {e}");
        Self { status: 503, text: "The user database is not available." }
    }
}

pub type Result<T> = std::result::Result<T, Invalid>;

/// Intercom's own migrations, in order (`NNNN_name.sql`).
pub const MIGRATIONS: [(&str, &str); 7] = [
    ("0001_intercom", include_str!("../../../../app/modules/intercom/migrations/0001_intercom.sql")),
    ("0002_device_lookup", include_str!("../../../../app/modules/intercom/migrations/0002_device_lookup.sql")),
    ("0003_channel_version", include_str!("../../../../app/modules/intercom/migrations/0003_channel_version.sql")),
    ("0004_watchdog", include_str!("../../../../app/modules/intercom/migrations/0004_watchdog.sql")),
    ("0005_core_device", include_str!("../../../../app/modules/intercom/migrations/0005_core_device.sql")),
    ("0006_browser_session", include_str!("../../../../app/modules/intercom/migrations/0006_browser_session.sql")),
    ("0007_panels", include_str!("../../../../app/modules/intercom/migrations/0007_panels.sql")),
];

/// Make the tables, recording each migration under the namespace `intercom`.
pub async fn migrate(pool: &SqlitePool) -> std::result::Result<(), sqlx::Error> {
    sqlx::query("create table if not exists schema_migrations (namespace text not null, version text not null, applied_at text not null default (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')), primary key (namespace, version))")
        .execute(pool)
        .await?;
    // The write lock at the start: a transaction that reads and then writes is refused with "database is locked" at once.
    let mut tx = relay_core::db::write(pool).await?;
    let done: Vec<String> = sqlx::query_scalar("select version from schema_migrations where namespace = 'intercom'").fetch_all(&mut *tx).await?;
    for (version, sql) in MIGRATIONS {
        if done.iter().any(|d| d == version) {
            continue;
        }
        sqlx::raw_sql(sql).execute(&mut *tx).await?;
        sqlx::query("insert into schema_migrations (namespace, version) values ('intercom', ?)").bind(version).execute(&mut *tx).await?;
    }
    tx.commit().await
}

/// A channel or phone name: spaces squeezed, at least one character, cut at `NAME_MAX`.
fn name_of(v: &Value) -> Result<String> {
    let text = v.as_str().map_or_default(relay_core::text::squeeze);
    if text.is_empty() {
        return Err(Invalid::new("Give the channel a name."));
    }
    Ok(text.chars().take(NAME_MAX).collect())
}

/// A whole number from `low` to `high` (a boolean is not a number), else the sentence for `what`.
fn int_in(v: &Value, low: i64, high: i64, refused: &'static str) -> Result<i64> {
    match v {
        Value::Number(n) => n.as_i64().filter(|i| (low..=high).contains(i)).ok_or(Invalid::new(refused)),
        _ => Err(Invalid::new(refused)),
    }
}

const TALKERS: &str = "Talkers must be a whole number from 1 to 16.";
const LATCH: &str = "Latch limit must be a whole number from 0 to 86400.";
const PRIORITY: &str = "Priority must be a whole number from 1 to 9.";
const BAD_MODE: &str = "Pick Pre-empt, Party line or One at a time.";

fn colour_of(v: &Value) -> String {
    v.as_str().map_or_default(|s| s.chars().take(20).collect())
}

// ---------------------------------------------------------------------------------------------------------- the log

/// Add a row to the connection and permission log. `detail` is plain values; audio, credentials and keys are never written.
pub async fn log_event(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>, kind: &str, user_id: Option<i64>, device_id: Option<i64>, channel_id: Option<i64>, actor_id: Option<i64>, detail: &Value) -> Result<()> {
    // A panel has no account or signed-in phone for the log to point at, so the detail carries it.
    let mut detail = detail.clone();
    if let Some(panel) = user_id.filter(|u| crate::panels::is_panel(*u)) {
        detail["panel"] = json!(panel - crate::panels::BASE);
    }
    let (user_id, device_id) = (user_id.filter(|u| !crate::panels::is_panel(*u)), device_id.filter(|d| !crate::panels::is_panel(*d)));
    sqlx::query(sqlx::AssertSqlSafe(format!("insert into intercom_events (at, kind, user_id, device_id, channel_id, actor_id, detail) values ({NOW}, ?, ?, ?, ?, ?, ?)")))
        .bind(kind)
        .bind(user_id)
        .bind(device_id)
        .bind(channel_id)
        .bind(actor_id)
        .bind(detail.to_string())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The log from `since` (UTC ISO) on, newest first, with the names the page and the export show. `kind` is the start of
/// the kinds wanted (empty for all), matched before `limit` cuts the list.
pub async fn events_since(pool: &SqlitePool, since: &str, kind: &str, limit: i64) -> Result<Vec<Value>> {
    let rows = sqlx::query(
        "select e.at, e.kind, e.detail, u.name as user, d.name as device, c.name as channel, a.name as actor from intercom_events e \
         left join users u on u.id = e.user_id left join intercom_devices d on d.id = e.device_id left join intercom_channels c on c.id = e.channel_id \
         left join users a on a.id = e.actor_id where e.at >= ?1 and substr(e.kind, 1, length(?2)) = ?2 order by e.id desc limit ?3",
    )
    .bind(since)
    .bind(kind)
    .bind(limit.clamp(1, 50000))
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let detail: Value = serde_json::from_str(&r.get::<String, _>("detail")).ok().filter(Value::is_object).unwrap_or_else(|| json!({}));
            json!({"at": r.get::<String, _>("at"), "kind": r.get::<String, _>("kind"), "user": r.get::<Option<String>, _>("user").unwrap_or_default(),
                   "device": r.get::<Option<String>, _>("device").unwrap_or_default(), "channel": r.get::<Option<String>, _>("channel").unwrap_or_default(),
                   "actor": r.get::<Option<String>, _>("actor").unwrap_or_default(), "detail": detail})
        })
        .collect())
}

/// Close the sessions still open from a run that ended without closing them.
pub async fn close_stale_sessions(pool: &SqlitePool) -> Result<()> {
    sqlx::query(sqlx::AssertSqlSafe(format!("update intercom_sessions set ended_at = {NOW}, end_reason = 'restart' where ended_at is null"))).execute(pool).await?;
    Ok(())
}

/// Delete log rows older than `days`. Returns how many went.
pub async fn prune_events(pool: &SqlitePool, days: i64) -> Result<u64> {
    let gone = sqlx::query("delete from intercom_events where at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?)").bind(format!("-{days} days")).execute(pool).await?;
    Ok(gone.rows_affected())
}

// ---------------------------------------------------------------------------------------------------------- channels

fn channel_row(r: &sqlx::sqlite::SqliteRow) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("id".into(), json!(r.get::<i64, _>("id")));
    m.insert("org_id".into(), json!(r.get::<i64, _>("org_id")));
    m.insert("name".into(), json!(r.get::<String, _>("name")));
    m.insert("colour".into(), json!(r.get::<String, _>("colour")));
    m.insert("sort".into(), json!(r.get::<i64, _>("sort")));
    m.insert("mode".into(), json!(r.get::<String, _>("mode")));
    m.insert("max_talkers".into(), json!(r.get::<i64, _>("max_talkers")));
    m.insert("latch_seconds".into(), json!(r.get::<i64, _>("latch_seconds")));
    m.insert("created_at".into(), json!(r.get::<String, _>("created_at")));
    m.insert("updated_at".into(), json!(r.get::<String, _>("updated_at")));
    m.insert("version".into(), json!(r.get::<i64, _>("version")));
    m
}

/// Every channel in the order phones show them, each with its member count (`channel_table`).
pub async fn channel_table(pool: &SqlitePool) -> Result<Vec<Value>> {
    let rows = sqlx::query("select c.*, (select count(*) from intercom_channel_members m where m.channel_id = c.id) + (select count(*) from intercom_panel_members p where p.channel_id = c.id) as members from intercom_channels c order by c.sort, c.id")
        .fetch_all(pool)
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let mut m = channel_row(r);
            m.insert("members".into(), json!(r.get::<i64, _>("members")));
            Value::Object(m)
        })
        .collect())
}

pub async fn channel_exists(pool: &SqlitePool, id: i64) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, i64>("select count(*) from intercom_channels where id = ?").bind(id).fetch_one(pool).await? > 0)
}

/// A channel with its members and their names, for the Edit panel. `version` is what a save must send back.
pub async fn channel_view(pool: &SqlitePool, id: i64) -> Result<Option<Value>> {
    let Some(row) = sqlx::query("select * from intercom_channels where id = ?").bind(id).fetch_optional(pool).await? else { return Ok(None) };
    let mut ch = channel_row(&row);
    let members = sqlx::query(
        "select m.user_id, u.name, u.username, m.can_talk, m.can_listen, m.priority from intercom_channel_members m join users u on u.id = m.user_id \
         where m.channel_id = ? order by lower(u.name), u.id",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    ch.insert(
        "members".into(),
        Value::Array(
            members
                .iter()
                .map(|r| {
                    json!({"user_id": r.get::<i64, _>("user_id"), "name": r.get::<String, _>("name"), "username": r.get::<String, _>("username"),
                           "can_talk": r.get::<i64, _>("can_talk"), "can_listen": r.get::<i64, _>("can_listen"), "priority": r.get::<i64, _>("priority")})
                })
                .collect(),
        ),
    );
    ch.insert("panels".into(), Value::Array(crate::panels::of_channel(pool, id).await?));
    Ok(Some(Value::Object(ch)))
}

/// The form's settings, checked: `(name, colour, mode, max talkers, latch seconds)`.
fn settings_of(name: &Value, mode: &Value, max_talkers: &Value, latch: &Value, colour: &Value) -> Result<(String, String, &'static str, i64, i64)> {
    let mode = MODES.iter().copied().find(|m| mode.as_str() == Some(m)).ok_or(Invalid::new(BAD_MODE))?;
    Ok((name_of(name)?, colour_of(colour), mode, int_in(max_talkers, 1, 16, TALKERS)?, int_in(latch, 0, 86400, LATCH)?))
}

/// A channel from the New channel form. Defaults: Party line, 8 talkers (1 for One at a time), 60 s latch.
pub async fn new_channel(pool: &SqlitePool, form: &Value, actor: Option<i64>) -> Result<Value> {
    let mode = form.get("mode").cloned().unwrap_or_else(|| json!("party"));
    let talkers = match form.get("max_talkers") {
        Some(v) if !v.is_null() => v.clone(),
        _ => json!(if mode == "queue" { 1 } else { 8 }),
    };
    let latch = form.get("latch_seconds").cloned().unwrap_or_else(|| json!(60));
    let (name, colour, mode, talkers, latch) = settings_of(form.get("name").unwrap_or(&Value::Null), &mode, &talkers, &latch, form.get("colour").unwrap_or(&Value::Null))?;
    let mut tx = relay_core::db::write(pool).await?;
    let made = sqlx::query(sqlx::AssertSqlSafe(format!(
        "insert into intercom_channels (name, colour, sort, mode, max_talkers, latch_seconds, created_at, updated_at) values (?, ?, (select coalesce(max(sort), 0) + 1 from intercom_channels), ?, ?, ?, {NOW}, {NOW}) returning *"
    )))
    .bind(&name)
    .bind(colour)
    .bind(mode)
    .bind(talkers)
    .bind(latch)
    .fetch_one(&mut *tx)
    .await;
    let row = match made {
        Ok(r) => r,
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => return Err(Invalid::with(409, "A channel with that name already exists.")),
        Err(e) => return Err(e.into()),
    };
    let channel = channel_row(&row);
    let id = row.get::<i64, _>("id");
    log_event(&mut tx, "channel_created", None, None, Some(id), actor, &json!({"name": name})).await?;
    tx.commit().await?;
    Ok(Value::Object(channel))
}

/// A member in a save: `(user id, can talk, can listen, priority)`.
type Member = (i64, i64, i64, i64);

fn members_of(raw: &Value) -> Result<Vec<Member>> {
    let list = raw.as_array().ok_or(Invalid::new("The member list is missing."))?;
    let mut want: Vec<Member> = Vec::new();
    for m in list {
        let user_id = m.get("user_id").filter(|v| !v.is_boolean()).and_then(Value::as_i64).ok_or(Invalid::new("A member is missing."))?;
        let truthy = |k: &str| m.get(k).is_some_and(|v| v.as_bool().unwrap_or_else(|| v.as_i64().is_some_and(|i| i != 0) || v.as_str().is_some_and(|s| !s.is_empty())));
        let (talk, listen) = (truthy("can_talk"), truthy("can_listen"));
        if !(talk || listen) {
            return Err(Invalid::new("A member must be able to talk or listen. Remove them instead."));
        }
        let priority = int_in(m.get("priority").unwrap_or(&json!(5)), 1, 9, PRIORITY)?;
        want.retain(|w| w.0 != user_id);
        want.push((user_id, i64::from(talk), i64::from(listen), priority));
    }
    Ok(want)
}

/// What a save changed, so the caller can tell the phones: `touched` members, and whether the channel's own settings changed.
pub struct Saved {
    pub channel: Value,
    pub touched: Vec<i64>,
    pub settings_changed: bool,
    pub members: Vec<i64>,
}

/// Save a channel's settings and its whole member list in one transaction. `version` is the version the editor loaded; a different one means
/// someone else saved meanwhile and nothing is written. One `permission_change` event is logged per member added, changed or removed.
pub async fn update_channel(pool: &SqlitePool, id: i64, form: &Value, actor: Option<i64>) -> Result<Saved> {
    save_channel(pool, id, form, None, actor).await
}

/// [`update_channel`] with the channel's panels too; `None` leaves them as they are.
pub async fn save_channel(pool: &SqlitePool, id: i64, form: &Value, panel_list: Option<&[crate::panels::Wanted]>, actor: Option<i64>) -> Result<Saved> {
    let (name, colour, mode, talkers, latch) = settings_of(
        form.get("name").unwrap_or(&Value::Null),
        form.get("mode").unwrap_or(&Value::Null),
        form.get("max_talkers").unwrap_or(&Value::Null),
        form.get("latch_seconds").unwrap_or(&Value::Null),
        form.get("colour").unwrap_or(&Value::Null),
    )?;
    let want = members_of(form.get("members").unwrap_or(&Value::Null))?;
    let mut tx = relay_core::db::write(pool).await?;
    let Some(cur) = sqlx::query("select * from intercom_channels where id = ?").bind(id).fetch_optional(&mut *tx).await? else {
        return Err(Invalid::with(404, "That channel does not exist."));
    };
    if form.get("version").and_then(Value::as_i64) != Some(cur.get::<i64, _>("version")) {
        return Err(Invalid::with(409, "This channel was changed by someone else. Reload it and try again."));
    }
    let conflict = Invalid::with(409, "A channel with that name already exists, or a member no longer exists.");
    let changed = sqlx::query(sqlx::AssertSqlSafe(format!(
        "update intercom_channels set name = ?, colour = ?, mode = ?, max_talkers = ?, latch_seconds = ?, updated_at = {NOW}, version = version + 1 where id = ?"
    )))
    .bind(&name)
    .bind(&colour)
    .bind(mode)
    .bind(talkers)
    .bind(latch)
    .bind(id)
    .execute(&mut *tx)
    .await;
    match changed {
        Ok(_) => {}
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => return Err(conflict),
        Err(e) => return Err(e.into()),
    }
    let have: Vec<Member> = sqlx::query("select user_id, can_talk, can_listen, priority from intercom_channel_members where channel_id = ?")
        .bind(id)
        .fetch_all(&mut *tx)
        .await?
        .iter()
        .map(|r| (r.get("user_id"), r.get("can_talk"), r.get("can_listen"), r.get("priority")))
        .collect();
    let mut touched: Vec<i64> = Vec::new();
    for (uid, ..) in &have {
        if want.iter().any(|w| w.0 == *uid) {
            continue;
        }
        sqlx::query("delete from intercom_channel_members where channel_id = ? and user_id = ?").bind(id).bind(uid).execute(&mut *tx).await?;
        sqlx::query("delete from intercom_user_choices where channel_id = ? and user_id = ?").bind(id).bind(uid).execute(&mut *tx).await?;
        log_event(&mut tx, "permission_change", Some(*uid), None, Some(id), actor, &json!({"removed": true})).await?;
        touched.push(*uid);
    }
    for (uid, talk, listen, prio) in &want {
        let existing = have.iter().find(|h| h.0 == *uid);
        if existing.is_some_and(|h| (h.1, h.2, h.3) == (*talk, *listen, *prio)) {
            continue;
        }
        let put = sqlx::query(sqlx::AssertSqlSafe(format!(
            "insert into intercom_channel_members (channel_id, user_id, can_talk, can_listen, priority, added_by, added_at) values (?, ?, ?, ?, ?, ?, {NOW}) \
             on conflict (channel_id, user_id) do update set can_talk = excluded.can_talk, can_listen = excluded.can_listen, priority = excluded.priority"
        )))
        .bind(id)
        .bind(uid)
        .bind(talk)
        .bind(listen)
        .bind(prio)
        .bind(actor)
        .execute(&mut *tx)
        .await;
        match put {
            Ok(_) => {}
            Err(sqlx::Error::Database(e)) if e.is_foreign_key_violation() || e.is_unique_violation() => return Err(conflict),
            Err(e) => return Err(e.into()),
        }
        log_event(&mut tx, "permission_change", Some(*uid), None, Some(id), actor, &json!({"talk": *talk != 0, "listen": *listen != 0, "priority": prio, "added": existing.is_none()})).await?;
        touched.push(*uid);
    }
    let settings_changed = (cur.get::<String, _>("name"), cur.get::<String, _>("colour"), cur.get::<String, _>("mode"), cur.get::<i64, _>("max_talkers"), cur.get::<i64, _>("latch_seconds"))
        != (name.clone(), colour, mode.to_owned(), talkers, latch);
    if settings_changed {
        log_event(&mut tx, "channel_changed", None, None, Some(id), actor, &json!({"name": name})).await?;
    }
    let mut on: Vec<i64> = want.iter().map(|w| w.0).collect();
    if let Some(list) = panel_list {
        let (changed, there) = crate::panels::save(&mut tx, id, list).await?;
        for panel in &changed {
            log_event(&mut tx, "permission_change", Some(*panel), None, Some(id), actor, &json!({"added": there.contains(panel), "removed": !there.contains(panel)})).await?;
        }
        touched.extend(changed);
        on.extend(there);
    }
    tx.commit().await?;
    let channel = channel_view(pool, id).await?.unwrap_or(Value::Null);
    Ok(Saved { channel, touched, settings_changed, members: on })
}

/// Set the order phones show channels in. `ids` must be every channel, once.
pub async fn reorder_channels(pool: &SqlitePool, ids: &Value, actor: Option<i64>) -> Result<()> {
    let have: Vec<i64> = sqlx::query_scalar("select id from intercom_channels").fetch_all(pool).await?;
    let mut given: Vec<i64> = ids.as_array().map_or_default(|a| a.iter().filter_map(Value::as_i64).collect());
    let (mut have_sorted, listed) = (have, ids.as_array().map_or(0, Vec::len));
    have_sorted.sort_unstable();
    let order = given.clone();
    given.sort_unstable();
    if !ids.is_array() || listed != given.len() || given != have_sorted {
        return Err(Invalid::with(409, "The channel list is out of date. Reload it."));
    }
    let mut tx = relay_core::db::write(pool).await?;
    for (pos, cid) in order.iter().enumerate() {
        sqlx::query("update intercom_channels set sort = ? where id = ?").bind(i64::try_from(pos + 1).unwrap_or(i64::MAX)).bind(cid).execute(&mut *tx).await?;
    }
    log_event(&mut tx, "channels_reordered", None, None, None, actor, &json!({})).await?;
    tx.commit().await?;
    Ok(())
}

/// Delete a channel (its members and choices go with it). Returns the users who were on it, or `None` when there was no such channel.
pub async fn remove_channel(pool: &SqlitePool, id: i64, actor: Option<i64>) -> Result<Option<Vec<i64>>> {
    let mut tx = relay_core::db::write(pool).await?;
    let Some(name) = sqlx::query_scalar::<_, String>("select name from intercom_channels where id = ?").bind(id).fetch_optional(&mut *tx).await? else { return Ok(None) };
    let users: Vec<i64> = sqlx::query_scalar("select user_id from intercom_channel_members where channel_id = ?1 union all select ?2 + n from intercom_panel_members where channel_id = ?1")
        .bind(id)
        .bind(crate::panels::BASE)
        .fetch_all(&mut *tx)
        .await?;
    sqlx::query("delete from intercom_channels where id = ?").bind(id).execute(&mut *tx).await?;
    log_event(&mut tx, "channel_deleted", None, None, None, actor, &json!({"name": name})).await?;
    tx.commit().await?;
    Ok(Some(users))
}

/// A line in the log that is nobody's: the server starting, LiveKit restarted, an operator's override.
pub async fn note(pool: &SqlitePool, kind: &str, user_id: Option<i64>, channel_id: Option<i64>, actor_id: Option<i64>, detail: &Value) -> Result<()> {
    let mut tx = relay_core::db::write(pool).await?;
    log_event(&mut tx, kind, user_id, None, channel_id, actor_id, detail).await?;
    tx.commit().await?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------- the label

pub async fn production(pool: &SqlitePool) -> Result<String> {
    Ok(sqlx::query_scalar::<_, String>("select label from intercom_production where org_id = 1").fetch_optional(pool).await?.unwrap_or_default())
}

/// Set the production label ("Sunday 9:00"): spaces squeezed, cut at 80. It never changes who is on which channel.
pub async fn set_production(pool: &SqlitePool, label: &Value, actor: Option<i64>) -> Result<String> {
    let text: String = label.as_str().map_or_default(relay_core::text::squeeze).chars().take(80).collect();
    let mut tx = relay_core::db::write(pool).await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "insert into intercom_production (org_id, label, set_by, set_at) values (1, ?, ?, {NOW}) on conflict (org_id) do update set label = excluded.label, set_by = excluded.set_by, set_at = excluded.set_at"
    )))
    .bind(&text)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    log_event(&mut tx, "production_label", None, None, None, actor, &json!({"label": text})).await?;
    tx.commit().await?;
    Ok(text)
}

/// What the intercom offers core as `gear.intercom`: one talk channel per intercom channel (`gear_list`).
pub async fn gear_list(pool: &SqlitePool) -> Result<Value> {
    let rows = sqlx::query("select id, name from intercom_channels order by sort, id").fetch_all(pool).await?;
    let items: Vec<Value> =
        rows.iter().map(|r| json!({"key": format!("ch{}", r.get::<i64, _>("id")), "kind": "talk", "direction": "source", "number": r.get::<i64, _>("id"), "gear_name": r.get::<String, _>("name")})).collect();
    Ok(json!({"channels": [{"items": items}]}))
}

// ---------------------------------------------------------------------------------------------------------- what the live side reads

/// How a channel works, as the talk leases need it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelInfo {
    pub mode: String,
    pub max_talkers: i64,
    pub latch_seconds: i64,
}

pub async fn channel(pool: &SqlitePool, id: i64) -> Result<Option<ChannelInfo>> {
    let row = sqlx::query("select mode, max_talkers, latch_seconds from intercom_channels where id = ?").bind(id).fetch_optional(pool).await?;
    Ok(row.map(|r| ChannelInfo { mode: r.get("mode"), max_talkers: r.get("max_talkers"), latch_seconds: r.get("latch_seconds") }))
}

pub async fn channel_ids(pool: &SqlitePool) -> Result<Vec<i64>> {
    Ok(sqlx::query_scalar("select id from intercom_channels order by sort, id").fetch_all(pool).await?)
}

/// A channel's members: `(user id, can talk, can listen)`.
pub async fn members(pool: &SqlitePool, channel_id: i64) -> Result<Vec<(i64, bool, bool)>> {
    let rows = sqlx::query(
        "select user_id, can_talk, can_listen, priority from intercom_channel_members where channel_id = ?1 \
         union all select ?2 + n, can_talk, can_listen, priority from intercom_panel_members where channel_id = ?1 order by priority, user_id",
    )
    .bind(channel_id)
    .bind(crate::panels::BASE)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(|r| (r.get("user_id"), r.get::<i64, _>("can_talk") != 0, r.get::<i64, _>("can_listen") != 0)).collect())
}

/// A phone connected: one `intercom_sessions` row and a log line. Returns the session id.
pub async fn open_session(pool: &SqlitePool, device_id: i64, user_id: i64, via: &str) -> Result<i64> {
    if crate::panels::is_panel(user_id) {
        record(pool, "device_connected", user_id, device_id, None, &json!({})).await?;
        return Ok(0); // the history table is of accounts' phones
    }
    let mut tx = relay_core::db::write(pool).await?;
    let id: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("insert into intercom_sessions (device_id, user_id, via, started_at) values (?, ?, ?, {NOW}) returning id")))
        .bind(device_id)
        .bind(user_id)
        .bind(via)
        .fetch_one(&mut *tx)
        .await?;
    log_event(&mut tx, "device_connected", Some(user_id), Some(device_id), None, None, &json!({})).await?;
    tx.commit().await?;
    Ok(id)
}

/// The phone's socket closed: the session ends with its reason, and the log says so unless the phone was signed out meanwhile.
pub async fn close_session(pool: &SqlitePool, session_id: i64, device_id: i64, user_id: i64, reason: &str) -> Result<()> {
    let mut tx = relay_core::db::write(pool).await?;
    sqlx::query(sqlx::AssertSqlSafe(format!("update intercom_sessions set ended_at = {NOW}, end_reason = ? where id = ?"))).bind(reason).bind(session_id).execute(&mut *tx).await?;
    let there: i64 = sqlx::query_scalar("select count(*) from intercom_devices where id = ?").bind(device_id).fetch_one(&mut *tx).await?;
    if there > 0 {
        log_event(&mut tx, "device_disconnected", Some(user_id), Some(device_id), None, None, &json!({"reason": reason})).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// One line in the log from the live side (a talk lease preempted, a phone rate limited).
pub async fn record(pool: &SqlitePool, kind: &str, user_id: i64, device_id: i64, channel_id: Option<i64>, detail: &Value) -> Result<()> {
    let mut tx = relay_core::db::write(pool).await?;
    log_event(&mut tx, kind, Some(user_id), Some(device_id), channel_id, None, detail).await?;
    tx.commit().await?;
    Ok(())
}

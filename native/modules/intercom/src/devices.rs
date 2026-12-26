//! Signed-in phones and their device credentials (`devices.py`, #273).
//!
//! A phone is one `intercom_devices` row per user per phone. Its credential is 32 random bytes (base64url) shown once, kept on the phone and stored
//! here only as a SHA-256 (the credential is random, so a fast hash is enough). It rotates after 30 days of use: the phone gets a new one over the
//! socket and the old hash stays valid for 10 minutes (`previous_hash`), so a reply that never arrived cannot lock it out. A phone unused for 30 days
//! expires. Texts are fixed sentences.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::digest::{digest, SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use crate::store::{log_event, Invalid, Result};

pub const ROTATE_DAYS: i64 = 30;
pub const EXPIRE_DAYS: i64 = 30;
pub const GRACE_S: i64 = 600;
pub const NAME_MAX: usize = 60;
pub const UA_MAX: usize = 200;
pub const PLATFORMS: [&str; 3] = ["web", "ios", "android"];
/// The kind of device part this module holds (`devices.PART`).
pub const PART: &str = "intercom";
const MAX_PER_USER: i64 = 50;

const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%SZ', 'now')";

/// The SHA-256 of a credential, as hex.
pub fn hash(credential: &str) -> String {
    digest(&SHA256, credential.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// 32 random bytes, base64url.
pub fn new_credential() -> String {
    let mut bytes = [0u8; 32];
    // A machine with no randomness cannot make a credential, and the sign-in then fails like any other.
    SystemRandom::new().fill(&mut bytes).ok();
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn default_name(user_agent: &str) -> &'static str {
    let ua = user_agent.to_lowercase();
    for (needle, name) in [("iphone", "iPhone"), ("ipad", "iPad"), ("android", "Android phone")] {
        if ua.contains(needle) {
            return name;
        }
    }
    "Browser"
}

fn squeeze(v: &str, limit: usize) -> String {
    relay_core::text::squeeze(v).chars().take(limit).collect()
}

/// The core device a new credential belongs to: `device` when the phone says which it is (and it is this user's), else this user's device with the
/// same non-empty user agent that has no intercom part yet, else a new one (`core_devices.for_part`).
async fn for_part(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>, user_id: i64, device: Option<i64>, name: &str, platform: &str, user_agent: &str) -> Result<i64> {
    if let Some(id) = device {
        let own: Option<i64> = sqlx::query_scalar("select id from devices where id = ? and user_id = ?").bind(id).bind(user_id).fetch_optional(&mut **tx).await?;
        if let Some(id) = own {
            return Ok(id);
        }
    }
    if !user_agent.is_empty() {
        let free: Option<i64> = sqlx::query_scalar(
            "select id from devices where user_id = ? and user_agent = ? and not exists (select 1 from intercom_devices c where c.device_id = devices.id and c.revoked_at is null) order by id limit 1",
        )
        .bind(user_id)
        .bind(user_agent)
        .fetch_optional(&mut **tx)
        .await?;
        if let Some(id) = free {
            return Ok(id);
        }
    }
    let count: i64 = sqlx::query_scalar("select count(*) from devices where user_id = ?").bind(user_id).fetch_one(&mut **tx).await?;
    if count >= MAX_PER_USER {
        return Err(Invalid::new("You have too many devices. Remove one first."));
    }
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!("insert into devices (user_id, name, platform, user_agent, last_seen, created_at) values (?, ?, ?, ?, {NOW}, {NOW}) returning id")))
        .bind(user_id)
        .bind(name)
        .bind(platform)
        .bind(user_agent)
        .fetch_one(&mut **tx)
        .await?)
}

/// Make a device for `user_id`. Returns `(credential, row)`; the credential is not kept and not shown again.
pub async fn create(pool: &SqlitePool, user_id: i64, name: &Value, user_agent: &str, platform: &Value, device: Option<i64>) -> Result<(String, Value)> {
    let user_agent = squeeze(user_agent, UA_MAX);
    let named = name.as_str().map_or_default(|n| squeeze(n, NAME_MAX));
    let name = if named.is_empty() { default_name(&user_agent).to_owned() } else { named };
    let platform = PLATFORMS.iter().copied().find(|p| platform.as_str() == Some(p)).unwrap_or("web");
    let credential = new_credential();
    let mut tx = relay_core::db::write(pool).await?;
    let core = for_part(&mut tx, user_id, device, &name, platform, &user_agent).await?;
    let id: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "insert into intercom_devices (user_id, name, platform, user_agent, credential_hash, issued_at, rotates_at, last_seen_at, device_id) \
         values (?, ?, ?, ?, ?, {NOW}, strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+{ROTATE_DAYS} days'), {NOW}, ?) returning id"
    )))
    .bind(user_id)
    .bind(&name)
    .bind(platform)
    .bind(&user_agent)
    .bind(hash(&credential))
    .bind(core)
    .fetch_one(&mut *tx)
    .await?;
    log_event(&mut tx, "device_signed_in", Some(user_id), Some(id), None, None, &json!({"platform": platform})).await?;
    tx.commit().await?;
    Ok((credential, json!({"id": id, "name": name, "org_id": 1})))
}

/// What a phone that signed in with a valid credential is: the device, its user and a new credential if this connect rotated it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Authenticated {
    pub device_id: i64,
    pub user_id: i64,
    pub name: String,
    /// The account's name, shown to the other phones as who is talking.
    pub user_name: String,
    pub fresh: Option<String>,
}

/// The device, its user and a new credential if this connect rotated it; `None` for anything not valid.
///
/// Not valid: unknown, revoked, unused for 30 days, or the user is turned off. A credential that was replaced less than 10 minutes ago still works,
/// and is replaced again so the phone ends up holding a live one.
pub async fn authenticate(pool: &SqlitePool, credential: &Value) -> Result<Option<Authenticated>> {
    let Some(credential) = credential.as_str().filter(|c| (20..=200).contains(&c.chars().count())) else { return Ok(None) };
    if let Some((panel, key)) = crate::panels::parts(credential) {
        return crate::panels::authenticate(pool, panel, key).await;
    }
    let h = hash(credential);
    let mut tx = relay_core::db::write(pool).await?;
    let found = sqlx::query(sqlx::AssertSqlSafe(format!(
        "select * from intercom_devices where revoked_at is null and (credential_hash = ?1 or (previous_hash = ?1 and previous_valid_until > {NOW}))"
    )))
    .bind(&h)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = found else { return Ok(None) };
    let (id, user_id): (i64, i64) = (row.get("id"), row.get("user_id"));
    let account: Option<(i64, String)> = sqlx::query_as("select disabled, name from users where id = ?").bind(user_id).fetch_optional(&mut *tx).await?;
    let Some((_, user_name)) = account.filter(|(disabled, _)| *disabled == 0) else { return Ok(None) };
    let expired: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "select coalesce(last_seen_at, issued_at) < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-{EXPIRE_DAYS} days') from intercom_devices where id = ?"
    )))
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if expired != 0 {
        sqlx::query(sqlx::AssertSqlSafe(format!("update intercom_devices set revoked_at = {NOW} where id = ?"))).bind(id).execute(&mut *tx).await?;
        log_event(&mut tx, "device_expired", Some(user_id), Some(id), None, None, &json!({})).await?;
        tx.commit().await?;
        return Ok(None);
    }
    let due: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("select rotates_at is not null and rotates_at <= {NOW} from intercom_devices where id = ?"))).bind(id).fetch_one(&mut *tx).await?;
    let fresh = if row.get::<String, _>("credential_hash") != h || due != 0 {
        let fresh = new_credential();
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "update intercom_devices set credential_hash = ?, previous_hash = ?, previous_valid_until = strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+{GRACE_S} seconds'), \
             rotates_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+{ROTATE_DAYS} days'), last_seen_at = {NOW} where id = ?"
        )))
        .bind(hash(&fresh))
        .bind(&h)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        log_event(&mut tx, "device_rotated", Some(user_id), Some(id), None, None, &json!({})).await?;
        Some(fresh)
    } else {
        sqlx::query(sqlx::AssertSqlSafe(format!("update intercom_devices set last_seen_at = {NOW} where id = ?"))).bind(id).execute(&mut *tx).await?;
        None
    };
    if let Some(core) = row.get::<Option<i64>, _>("device_id") {
        sqlx::query(sqlx::AssertSqlSafe(format!("update devices set last_seen = {NOW} where id = ?"))).bind(core).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Some(Authenticated { device_id: id, user_id, name: row.get("name"), user_name, fresh }))
}

/// Rename a phone; `user_id` limits it to that user's own.
pub async fn rename(pool: &SqlitePool, device_id: i64, name: &Value, user_id: Option<i64>) -> Result<()> {
    let name = name.as_str().map_or_default(|n| squeeze(n, NAME_MAX));
    if name.is_empty() {
        return Err(Invalid::new("Give the phone a name."));
    }
    let done = sqlx::query("update intercom_devices set name = ? where id = ? and revoked_at is null and (? is null or user_id = ?)").bind(name).bind(device_id).bind(user_id).bind(user_id).execute(pool).await?;
    if done.rows_affected() == 0 {
        return Err(Invalid::with(404, "That phone is not signed in any more."));
    }
    Ok(())
}

/// Sign a phone out. Returns its `(device id, user id)`, or `None` when it was not signed in (or is not `user_id`'s).
pub async fn revoke(pool: &SqlitePool, device_id: i64, user_id: Option<i64>, actor: Option<i64>) -> Result<Option<(i64, i64)>> {
    let mut tx = relay_core::db::write(pool).await?;
    let row = sqlx::query("select user_id from intercom_devices where id = ? and revoked_at is null and (? is null or user_id = ?)").bind(device_id).bind(user_id).bind(user_id).fetch_optional(&mut *tx).await?;
    let Some(row) = row else { return Ok(None) };
    let owner: i64 = row.get("user_id");
    sqlx::query(sqlx::AssertSqlSafe(format!("update intercom_devices set revoked_at = {NOW} where id = ?"))).bind(device_id).execute(&mut *tx).await?;
    log_event(&mut tx, "device_revoked", Some(owner), Some(device_id), None, actor, &json!({})).await?;
    tx.commit().await?;
    Ok(Some((device_id, owner)))
}

/// Remember which browser session a phone is used from. A phone belongs to one session at a time.
pub async fn bind_session(pool: &SqlitePool, device_id: i64, session_key: &str) -> Result<()> {
    sqlx::query("update intercom_devices set session_key = ? where id = ? and revoked_at is null").bind(session_key).bind(device_id).execute(pool).await?;
    Ok(())
}

/// Sign a phone out because its browser did, or somebody else signed in there: it may sign itself in again for whoever is there (#863).
pub async fn revoke_browser(pool: &SqlitePool, device_id: i64) -> Result<Option<(i64, i64)>> {
    let gone = revoke(pool, device_id, None, None).await?;
    if gone.is_some() {
        sqlx::query("update intercom_devices set revoked_by_browser = 1 where id = ?").bind(device_id).execute(pool).await?;
    }
    Ok(gone)
}

/// The phones bound to a browser session that is still signed in to the intercom.
pub async fn of_session(pool: &SqlitePool, session_key: &str) -> Result<Vec<i64>> {
    Ok(sqlx::query_scalar("select id from intercom_devices where session_key = ? and revoked_at is null").bind(session_key).fetch_all(pool).await?)
}

/// Whether this credential belongs to a phone somebody chose to sign out (an admin, its user, a password change), not one that expired or whose
/// browser signed out. Such a phone must not sign itself in again.
pub async fn signed_out_by_choice(pool: &SqlitePool, credential: &Value) -> Result<bool> {
    let Some(credential) = credential.as_str().filter(|c| (20..=200).contains(&c.chars().count())) else { return Ok(false) };
    let found: i64 = sqlx::query_scalar(
        "select count(*) from intercom_devices d where (d.credential_hash = ?1 or d.previous_hash = ?1) and d.revoked_at is not null and d.revoked_by_browser = 0 \
         and not exists (select 1 from intercom_events e where e.device_id = d.id and e.kind = 'device_expired')",
    )
    .bind(hash(credential))
    .fetch_one(pool)
    .await?;
    Ok(found > 0)
}

/// Sign every phone of a user out (`reason` goes in the log). Returns the device ids.
pub async fn revoke_user(pool: &SqlitePool, user_id: i64, actor: Option<i64>, reason: &str) -> Result<Vec<i64>> {
    let mut tx = relay_core::db::write(pool).await?;
    let ids: Vec<i64> = sqlx::query_scalar("select id from intercom_devices where user_id = ? and revoked_at is null").bind(user_id).fetch_all(&mut *tx).await?;
    for id in &ids {
        sqlx::query(sqlx::AssertSqlSafe(format!("update intercom_devices set revoked_at = {NOW} where id = ?"))).bind(id).execute(&mut *tx).await?;
        let detail = if reason.is_empty() { json!({}) } else { json!({"reason": reason}) };
        log_event(&mut tx, "device_revoked", Some(user_id), Some(*id), None, actor, &detail).await?;
    }
    tx.commit().await?;
    Ok(ids)
}

/// Sign every phone out. Returns `(device id, user id)` pairs.
pub async fn revoke_all(pool: &SqlitePool, actor: Option<i64>) -> Result<Vec<(i64, i64)>> {
    let mut tx = relay_core::db::write(pool).await?;
    let rows = sqlx::query("select id, user_id from intercom_devices where revoked_at is null").fetch_all(&mut *tx).await?;
    let mut gone = Vec::new();
    for r in &rows {
        let (id, user): (i64, i64) = (r.get("id"), r.get("user_id"));
        sqlx::query(sqlx::AssertSqlSafe(format!("update intercom_devices set revoked_at = {NOW} where id = ?"))).bind(id).execute(&mut *tx).await?;
        log_event(&mut tx, "device_revoked", Some(user), Some(id), None, actor, &json!({})).await?;
        gone.push((id, user));
    }
    tx.commit().await?;
    Ok(gone)
}

/// Sign out the intercom part of a core device that is being forgotten. Returns the `(device id, user id)` pairs, so their sockets can be cut.
pub async fn revoke_core(pool: &SqlitePool, core_id: i64) -> Result<Vec<(i64, i64)>> {
    let ids: Vec<i64> = sqlx::query_scalar("select id from intercom_devices where device_id = ? and revoked_at is null").bind(core_id).fetch_all(pool).await?;
    let mut out = Vec::new();
    for id in ids {
        out.extend(revoke(pool, id, None, None).await?);
    }
    Ok(out)
}

/// What the intercom holds for a core device, for the phones list.
pub async fn describe_core(pool: &SqlitePool, core_id: i64) -> Result<Vec<String>> {
    let rows = sqlx::query("select last_seen_at from intercom_devices where device_id = ? and revoked_at is null").bind(core_id).fetch_all(pool).await?;
    Ok(rows
        .iter()
        .map(|r| format!("Signed in to the intercom{}", r.get::<Option<String>, _>("last_seen_at").filter(|s| !s.is_empty()).map_or_default(|s| format!(", last heard {s}"))))
        .collect())
}

/// Phones still signed in, with their user's name. Credentials and hashes never leave this file.
pub async fn listing(pool: &SqlitePool, user_id: Option<i64>) -> Result<Vec<Value>> {
    let rows = sqlx::query(
        "select d.id, d.user_id, u.name as user_name, d.name, d.platform, d.issued_at, d.last_seen_at, d.rotates_at, \
         coalesce(d.last_seen_at, d.issued_at) < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-30 days') as stale \
         from intercom_devices d join users u on u.id = d.user_id where d.revoked_at is null and (? is null or d.user_id = ?) order by d.last_seen_at desc, d.id",
    )
    .bind(user_id)
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            json!({"id": r.get::<i64, _>("id"), "user_id": r.get::<i64, _>("user_id"), "user": r.get::<String, _>("user_name"), "name": r.get::<String, _>("name"),
                   "platform": r.get::<String, _>("platform"), "signed_in": r.get::<String, _>("issued_at"), "last_seen": r.get::<Option<String>, _>("last_seen_at"),
                   "renews_at": r.get::<Option<String>, _>("rotates_at"), "stale": r.get::<i64, _>("stale") != 0})
        })
        .collect())
}

/// What a phone is told it may use: the user's channels with their rights and their own choices.
pub async fn phone_config(pool: &SqlitePool, user_id: i64) -> Result<Vec<Value>> {
    if crate::panels::is_panel(user_id) {
        return crate::panels::config(pool, user_id).await;
    }
    let rows = sqlx::query(
        "select c.id, c.name, c.colour, c.mode, m.can_talk, m.can_listen, m.priority, coalesce(u.talk_selected, 0) as talk_selected, coalesce(u.listen_selected, 0) as listen_selected, \
         coalesce(u.volume, 100) as volume from intercom_channel_members m join intercom_channels c on c.id = m.channel_id \
         left join intercom_user_choices u on u.channel_id = c.id and u.user_id = m.user_id where m.user_id = ? order by c.sort, c.id",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            json!({"id": r.get::<i64, _>("id"), "name": r.get::<String, _>("name"), "colour": r.get::<String, _>("colour"), "mode": r.get::<String, _>("mode"),
                   "can_talk": r.get::<i64, _>("can_talk"), "can_listen": r.get::<i64, _>("can_listen"), "priority": r.get::<i64, _>("priority"),
                   "talk_selected": r.get::<i64, _>("talk_selected"), "listen_selected": r.get::<i64, _>("listen_selected"), "volume": r.get::<i64, _>("volume")})
        })
        .collect())
}

/// Remember what the user picked on a channel, so it follows them to another phone.
pub async fn set_choice(pool: &SqlitePool, user_id: i64, channel_id: i64, talk_selected: bool, listen_selected: bool, volume: &Value) -> Result<()> {
    if crate::panels::is_panel(user_id) {
        return Ok(()); // a panel has no choices to keep
    }
    let member: i64 = sqlx::query_scalar("select count(*) from intercom_channel_members where user_id = ? and channel_id = ?").bind(user_id).bind(channel_id).fetch_one(pool).await?;
    if member == 0 {
        return Err(Invalid::with(403, "You are not on that channel."));
    }
    let volume = volume.as_i64().filter(|v| !volume.is_boolean() && (0..=100).contains(v)).ok_or(Invalid::new("Volume is a whole number from 0 to 100."))?;
    sqlx::query(
        "insert into intercom_user_choices (user_id, channel_id, talk_selected, listen_selected, volume) values (?, ?, ?, ?, ?) \
         on conflict (user_id, channel_id) do update set talk_selected = excluded.talk_selected, listen_selected = excluded.listen_selected, volume = excluded.volume",
    )
    .bind(user_id)
    .bind(channel_id)
    .bind(i64::from(talk_selected))
    .bind(i64::from(listen_selected))
    .bind(volume)
    .execute(pool)
    .await?;
    Ok(())
}

/// What a user may do on a channel, with whether they have Talk selected there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rights {
    pub can_talk: bool,
    pub can_listen: bool,
    pub priority: i64,
    pub talk_selected: bool,
}

/// A user's rights on a channel (`None` when not a member).
pub async fn rights(pool: &SqlitePool, user_id: i64, channel_id: i64) -> Result<Option<Rights>> {
    if crate::panels::is_panel(user_id) {
        return crate::panels::rights(pool, user_id, channel_id).await;
    }
    let row = sqlx::query(
        "select m.can_talk, m.can_listen, m.priority, coalesce(u.talk_selected, 0) as talk_selected from intercom_channel_members m \
         left join intercom_user_choices u on u.channel_id = m.channel_id and u.user_id = m.user_id where m.user_id = ? and m.channel_id = ?",
    )
    .bind(user_id)
    .bind(channel_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| Rights { can_talk: r.get::<i64, _>("can_talk") != 0, can_listen: r.get::<i64, _>("can_listen") != 0, priority: r.get("priority"), talk_selected: r.get::<i64, _>("talk_selected") != 0 }))
}

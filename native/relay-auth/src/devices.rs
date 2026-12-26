//! Trusted devices (app/users.py "trusted devices", app/devices.py): a browser an admin marked as trusted holds a token, and
//! only from there may a PIN sign in. Trusting makes the sign-in part of a core device owned by the admin who trusted it.

use sqlx::sqlite::SqliteRow;
use sqlx::{Row, Sqlite, Transaction};

use crate::db::{later, now, Auth};
use crate::error::{Refusal, Result};
use crate::perms::User;
use crate::shared::{agent, clean_name, hash_token, random_token, valid_token};

const NAME_MAX: usize = 60;
const MAX_PER_USER: i64 = 50;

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

/// The trusted device a cookie belongs to.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Device {
    pub id: i64,
    pub name: String,
}

/// One line of the Users page.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct TrustedDevice {
    pub id: i64,
    pub name: String,
    pub created: String,
    pub created_by: Option<String>,
    pub last_used: Option<String>,
}

const LIST: &str = "select d.id, d.name, d.created_at as created, u.name as created_by, d.last_used \
                    from trusted_devices d left join users u on u.id = d.created_by";

fn trusted(r: &SqliteRow) -> TrustedDevice {
    TrustedDevice {
        id: r.get("id"),
        name: r.get("name"),
        created: r.get("created"),
        created_by: r.get("created_by"),
        last_used: r.get("last_used"),
    }
}

/// Every table with a foreign key to `devices`: each holds a part of a device, in core or in a module that is switched off.
async fn part_tables(tx: &mut Transaction<'_, Sqlite>) -> Result<Vec<String>> {
    let tables: Vec<String> =
        sqlx::query_scalar("select name from sqlite_master where type = 'table' and name not like 'sqlite_%'").fetch_all(&mut **tx).await?;
    let mut out = Vec::new();
    for t in tables {
        let n: i64 = sqlx::query_scalar("select count(*) from pragma_foreign_key_list(?) where \"table\" = 'devices'")
            .bind(&t)
            .fetch_one(&mut **tx)
            .await?;
        if n > 0 {
            out.push(t);
        }
    }
    Ok(out)
}

/// A person at the cap loses their oldest device with no part, if there is one; otherwise the cap holds.
async fn drop_oldest_empty(tx: &mut Transaction<'_, Sqlite>, user_id: i64) -> Result<()> {
    let ids: Vec<i64> = sqlx::query_scalar("select id from devices where user_id = ? order by coalesce(last_seen, created_at), id")
        .bind(user_id)
        .fetch_all(&mut **tx)
        .await?;
    let tables = part_tables(tx).await?;
    for id in ids {
        let mut parts = 0i64;
        for t in &tables {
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
    Err(Refusal::NotAllowed.into())
}

/// The core device a new sign-in part belongs to: this user's device with the same user agent that has no sign-in part yet,
/// or a new one.
async fn signin_device(tx: &mut Transaction<'_, Sqlite>, user_id: i64, name: &str, user_agent: &str) -> Result<i64> {
    let ua = agent(user_agent);
    if !ua.is_empty() {
        let free: Option<i64> = sqlx::query_scalar(
            "select id from devices where user_id = ? and user_agent = ? \
             and not exists (select 1 from trusted_devices t where t.device_id = devices.id) order by id limit 1",
        )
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
    let label: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(NAME_MAX).collect();
    let label = if label.trim().is_empty() { default_name(&ua).to_string() } else { label.trim().to_string() };
    Ok(sqlx::query_scalar(
        "insert into devices (user_id, name, platform, user_agent, last_seen, created_at) values (?, ?, ?, ?, ?, ?) returning id",
    )
    .bind(user_id)
    .bind(label)
    .bind(platform_of(&ua))
    .bind(&ua)
    .bind(now())
    .bind(now())
    .fetch_one(&mut **tx)
    .await?)
}

impl Auth {
    /// Trust this browser. Returns the cookie token (shown once; only its sha256 is stored) and the new line.
    pub async fn trust_device(&self, name: &str, actor: &User, user_agent: &str) -> Result<(String, TrustedDevice)> {
        let name = clean_name(name, Refusal::BadDeviceName)?;
        let token = random_token();
        let mut tx = relay_core::db::write(&self.pool).await?;
        let core = signin_device(&mut tx, actor.id, &name, user_agent).await?;
        let id: i64 = sqlx::query_scalar(
            "insert into trusted_devices (name, token_hash, created_by, device_id) values (?, ?, ?, ?) returning id",
        )
        .bind(&name)
        .bind(hash_token(&token))
        .bind(actor.id)
        .bind(core)
        .fetch_one(&mut *tx)
        .await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!("{LIST} where d.id = ?"))).bind(id).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok((token, trusted(&row)))
    }

    /// The trusted device a cookie token belongs to, noting that it was used. The note is refreshed at most every ten minutes:
    /// this runs on every admin page load from a trusted browser, and a read should not cost a write each time.
    pub async fn device_for(&self, token: &str) -> Result<Option<Device>> {
        if !valid_token(token) {
            return Ok(None);
        }
        let row = sqlx::query(
            "select id, name, device_id, (last_used is null or last_used < ?) as stale from trusted_devices where token_hash = ?",
        )
        .bind(later(-600))
        .bind(hash_token(token))
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else { return Ok(None) };
        let id: i64 = row.get("id");
        if row.get::<i64, _>("stale") != 0 {
            sqlx::query("update trusted_devices set last_used = ? where id = ?").bind(now()).bind(id).execute(&self.pool).await?;
            if let Some(core) = row.get::<Option<i64>, _>("device_id") {
                sqlx::query("update devices set last_seen = ? where id = ?").bind(now()).bind(core).execute(&self.pool).await?;
            }
        }
        Ok(Some(Device { id, name: row.get("name") }))
    }

    /// What the sign-in page needs: the trusted device a cookie token belongs to ([`Auth::device_for`]) and, only on such a device,
    /// the people who can pick their name and type a PIN.
    pub async fn pin_picker(&self, token: &str) -> Result<(Option<Device>, Vec<(i64, String)>)> {
        let device = self.device_for(token).await?;
        let people = if device.is_some() { self.pin_users().await? } else { Vec::new() };
        Ok((device, people))
    }

    pub async fn list_devices(&self) -> Result<Vec<TrustedDevice>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!("{LIST} order by d.created_at, d.id"))).fetch_all(&self.pool).await?;
        Ok(rows.iter().map(trusted).collect())
    }

    /// Forget a device; the PIN sessions that came from it end with it (cascade).
    pub async fn revoke_device(&self, id: i64) -> Result<()> {
        let n = sqlx::query("delete from trusted_devices where id = ?").bind(id).execute(&self.pool).await?.rows_affected();
        if n == 0 { Err(Refusal::NotFound.into()) } else { Ok(()) }
    }
}

// -- phones (app/devices.py): every core device with its owner, for the Phones page ---------------------------------

/// A phone change that cannot be made (`devices.REFUSALS`, word for word).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhoneRefusal {
    Name,
    NoDevice,
    MergeSelf,
    MergeUser,
}

impl PhoneRefusal {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::NoDevice => "no_device",
            Self::MergeSelf => "merge_self",
            Self::MergeUser => "merge_user",
        }
    }

    pub const fn message(self) -> &'static str {
        match self {
            Self::Name => "Give the phone a name.",
            Self::NoDevice => "That phone does not exist.",
            Self::MergeSelf => "Choose another phone to join it with.",
            Self::MergeUser => "Only one person's phones can be joined together.",
        }
    }

    pub const fn status(self) -> u16 {
        if matches!(self, Self::NoDevice) { 404 } else { 400 }
    }
}

/// One core device: what the phones list shows before the modules add their parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phone {
    pub id: i64,
    pub user_id: i64,
    pub user: String,
    pub name: String,
    pub platform: String,
    pub last_seen: Option<String>,
    pub created: String,
    /// It holds a sign-in part (a trusted device).
    pub pin_sign_in: bool,
    /// Its owner is signed in with a password in this browser (a session of theirs with the same user agent).
    pub signed_in: bool,
}

const PHONES: &str = "select d.id, d.user_id, u.name as user, d.name, d.platform, d.last_seen, d.created_at as created, \
    exists (select 1 from trusted_devices t where t.device_id = d.id) as pin_sign_in, \
    (d.user_agent != '' and exists (select 1 from sessions s where s.user_id = d.user_id and s.user_agent = d.user_agent and s.expires_at > ?)) as signed_in \
    from devices d join users u on u.id = d.user_id";

fn phone(r: &SqliteRow) -> Phone {
    Phone {
        id: r.get("id"),
        user_id: r.get("user_id"),
        user: r.get("user"),
        name: r.get("name"),
        platform: r.get("platform"),
        last_seen: r.get("last_seen"),
        created: r.get("created"),
        pin_sign_in: r.get::<i64, _>("pin_sign_in") != 0,
        signed_in: r.get::<i64, _>("signed_in") != 0,
    }
}

/// `Ok(Err(why))` is a refusal; `Err` is the database.
pub type Phoned<T> = Result<std::result::Result<T, PhoneRefusal>>;

impl Auth {
    /// Every device (or one user's), by owner, then most recently seen.
    pub async fn list_phones(&self, user_id: Option<i64>) -> Result<Vec<Phone>> {
        let filter = if user_id.is_some() { " where d.user_id = ?" } else { "" };
        let sql = format!("{PHONES}{filter} order by lower(u.name), coalesce(d.last_seen, d.created_at) desc, d.id");
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(now());
        if let Some(u) = user_id {
            q = q.bind(u);
        }
        Ok(q.fetch_all(&self.pool).await?.iter().map(phone).collect())
    }

    /// The phone, or `None` when there is none (or it is not `user_id`'s).
    pub async fn phone_of(&self, id: i64, user_id: Option<i64>) -> Result<Option<Phone>> {
        Ok(self.list_phones(user_id).await?.into_iter().find(|p| p.id == id))
    }

    pub async fn rename_phone(&self, id: i64, name: &str, user_id: Option<i64>) -> Phoned<()> {
        let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(NAME_MAX).collect();
        let name = name.trim();
        if name.is_empty() {
            return Ok(Err(PhoneRefusal::Name));
        }
        let n = sqlx::query("update devices set name = ? where id = ? and (? is null or user_id = ?)")
            .bind(name)
            .bind(id)
            .bind(user_id)
            .bind(user_id)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(if n == 0 { Err(PhoneRefusal::NoDevice) } else { Ok(()) })
    }

    /// Forget a phone: its sign-in trust, the owner's password sessions from the same browser, then the device and every part row (the foreign keys
    /// cascade). Returns the phone, or `None` when there is none (or it is not `user_id`'s).
    pub async fn revoke_phone(&self, id: i64, user_id: Option<i64>) -> Result<Option<Phone>> {
        let Some(row) = self.phone_of(id, user_id).await? else { return Ok(None) };
        let ua: String = sqlx::query_scalar("select user_agent from devices where id = ?").bind(id).fetch_one(&self.pool).await?;
        let mut tx = relay_core::db::write(&self.pool).await?;
        sqlx::query("delete from trusted_devices where device_id = ?").bind(id).execute(&mut *tx).await?;
        if !ua.is_empty() {
            sqlx::query("delete from sessions where user_id = ? and user_agent = ?").bind(row.user_id).bind(&ua).execute(&mut *tx).await?;
        }
        sqlx::query("delete from devices where id = ?").bind(id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(Some(row))
    }

    /// Join `other` into `keep`: its parts become the keeper's and `other` goes. Both must be one person's.
    pub async fn merge_phones(&self, keep: i64, other: i64, user_id: Option<i64>) -> Phoned<()> {
        if keep == other {
            return Ok(Err(PhoneRefusal::MergeSelf));
        }
        let mut tx = relay_core::db::write(&self.pool).await?;
        let mut rows = Vec::new();
        for id in [keep, other] {
            rows.push(sqlx::query("select user_id, user_agent, last_seen from devices where id = ?").bind(id).fetch_optional(&mut *tx).await?);
        }
        let (Some(a), Some(b)) = (&rows[0], &rows[1]) else { return Ok(Err(PhoneRefusal::NoDevice)) };
        let (ua, ub): (i64, i64) = (a.get("user_id"), b.get("user_id"));
        if user_id.is_some_and(|u| ua != u || ub != u) {
            return Ok(Err(PhoneRefusal::NoDevice));
        }
        if ua != ub {
            return Ok(Err(PhoneRefusal::MergeUser));
        }
        for t in part_tables(&mut tx).await? {
            // `t` is a table name read from sqlite_master, never text from a request
            let t = t.replace('"', "\"\"");
            // `or ignore`: a part the keeper already holds, in a table that allows one per device, stays where it is and goes with `other`.
            sqlx::query(sqlx::AssertSqlSafe(format!("update or ignore \"{t}\" set device_id = ? where device_id = ?")))
                .bind(keep)
                .bind(other)
                .execute(&mut *tx)
                .await?;
            sqlx::query(sqlx::AssertSqlSafe(format!("delete from \"{t}\" where device_id = ?"))).bind(other).execute(&mut *tx).await?;
        }
        let seen: String = b.get::<Option<String>, _>("last_seen").unwrap_or_default();
        sqlx::query("update devices set user_agent = case when user_agent = '' then ? else user_agent end, last_seen = nullif(max(coalesce(last_seen, ''), ?), '') where id = ?")
            .bind(b.get::<String, _>("user_agent"))
            .bind(seen)
            .bind(keep)
            .execute(&mut *tx)
            .await?;
        sqlx::query("delete from devices where id = ?").bind(other).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(Ok(()))
    }
}

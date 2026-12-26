//! Accounts (app/users.py "accounts"): create, list, change, delete, passwords and PINs, and the two ways to prove who you
//! are. The rules that protect the system (the rank rule, the last owner, no self-delete) live here, not in the web layer.
//! An `actor` of `None` is the system itself (first-run setup, the lock-out tool) and is bound by no rank rule.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use sqlx::{Row, Sqlite, Transaction};

use crate::db::{later, now, Auth};
use crate::error::{Error, Refusal, Result};
use crate::hash;
use crate::perms::{rank, User, BUILDING_ROLES, ROLES};
use crate::shared::{clean_name, user_of, COLS, PIN_ATTEMPTS, TOKEN_MIN_ROLE};

/// One line of the Users page (`list_users`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct UserRow {
    pub id: i64,
    pub username: String,
    pub name: String,
    pub role: String,
    pub disabled: bool,
    pub must_change_password: bool,
    pub pin_set: bool,
    pub last_login: Option<String>,
    pub created: String,
    /// The roles held in buildings on top of `role`, by building ref (#1024).
    pub building_roles: BTreeMap<String, String>,
}

pub struct NewUser<'a> {
    pub username: &'a str,
    pub name: &'a str,
    pub role: &'a str,
    pub password: &'a str,
    /// The person must choose their own password at first sign-in.
    pub temporary: bool,
}

#[derive(Default)]
pub struct UserChanges<'a> {
    pub name: Option<&'a str>,
    pub role: Option<&'a str>,
    pub disabled: Option<bool>,
}

// ---------------------------------------------------------------- validation

pub(crate) fn clean_username(v: &str) -> Result<String> {
    let v = v.trim().to_lowercase();
    let ok = (3..=32).contains(&v.chars().count())
        && v.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
    if ok { Ok(v) } else { Err(Refusal::BadUsername.into()) }
}

fn check_password(v: &str) -> Result<()> {
    if (8..=200).contains(&v.chars().count()) { Ok(()) } else { Err(Refusal::BadPassword.into()) }
}

fn check_pin(v: &str) -> Result<()> {
    if (4..=8).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_digit()) { Ok(()) } else { Err(Refusal::BadPin.into()) }
}

fn check_role(v: &str) -> Result<()> {
    if ROLES.contains(&v) { Ok(()) } else { Err(Refusal::BadRole.into()) }
}

impl Auth {
    pub(crate) async fn hash(&self, secret: &str) -> String {
        let (secret, cost) = (secret.to_string(), self.cost);
        tokio::task::spawn_blocking(move || hash::hash_secret(&secret, cost)).await.unwrap_or_default()
    }

    pub(crate) async fn verify(&self, secret: &str, stored: Option<&str>) -> bool {
        let (secret, stored) = (secret.to_string(), stored.map(str::to_string));
        tokio::task::spawn_blocking(move || hash::verify_secret(&secret, stored.as_deref())).await.unwrap_or(false)
    }

    /// Spend the time a real check would, so an unknown username answers as slowly as a wrong password.
    async fn burn(&self) {
        static DUMMY: OnceLock<String> = OnceLock::new();
        let dummy = DUMMY.get_or_init(|| hash::hash_secret("not a real password", self.cost)).clone();
        self.verify("x", Some(&dummy)).await;
    }

    // ------------------------------------------------------------ reading

    /// Note a sign-in that checked no password (first-run setup signs the new Owner straight in).
    pub async fn stamp_sign_in(&self, id: i64) -> Result<()> {
        sqlx::query("update users set last_login = ? where id = ?").bind(now()).bind(id).execute(&self.pool).await?;
        Ok(())
    }

    pub async fn count_users(&self) -> Result<i64> {
        Ok(sqlx::query_scalar("select count(*) from users").fetch_one(&self.pool).await?)
    }

    pub async fn list_users(&self) -> Result<Vec<UserRow>> {
        let rows = sqlx::query(
            "select id, username, name, role, disabled, must_change_password, (pin_hash is not null) as pin_set,\
             last_login, created_at as created from users order by lower(name), id",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut held = self.building_roles().await?;
        Ok(rows
            .iter()
            .map(|r| UserRow {
                id: r.get("id"),
                username: r.get("username"),
                name: r.get("name"),
                role: r.get("role"),
                disabled: r.get::<i64, _>("disabled") != 0,
                must_change_password: r.get::<i64, _>("must_change_password") != 0,
                pin_set: r.get::<i64, _>("pin_set") != 0,
                last_login: r.get("last_login"),
                created: r.get("created"),
                building_roles: held.remove(&r.get("id")).unwrap_or_default(),
            })
            .collect())
    }

    /// Everyone's building roles: user id, then building ref to role.
    pub async fn building_roles(&self) -> Result<BTreeMap<i64, BTreeMap<String, String>>> {
        let rows = sqlx::query("select r.user_id, b.uid, r.role from building_roles r join buildings b on b.id = r.building_id")
            .fetch_all(&self.pool)
            .await?;
        let mut all: BTreeMap<i64, BTreeMap<String, String>> = BTreeMap::new();
        for r in &rows {
            all.entry(r.get("user_id")).or_default().insert(format!("building:relay:{}", r.get::<String, _>("uid")), r.get("role"));
        }
        Ok(all)
    }

    /// The buildings, oldest first: `(ref, name)`.
    pub async fn buildings(&self) -> Result<Vec<(String, String)>> {
        let rows = sqlx::query("select uid, name from buildings order by id").fetch_all(&self.pool).await?;
        Ok(rows.iter().map(|r| (format!("building:relay:{}", r.get::<String, _>("uid")), r.get("name"))).collect())
    }

    /// The buildings `user_id` belongs to (all of them), each as `(ref, name, role)` with the higher of the church-wide and the
    /// building role.
    pub async fn my_buildings(&self, user_id: i64, church_role: &str) -> Result<Vec<(String, String, String)>> {
        let mut held = self.building_roles().await?.remove(&user_id).unwrap_or_default();
        Ok(self
            .buildings()
            .await?
            .into_iter()
            .map(|(id, name)| {
                let role = held.remove(&id).filter(|r| rank(r) > rank(church_role)).unwrap_or_else(|| church_role.to_owned());
                (id, name, role)
            })
            .collect())
    }

    /// Replace a person's building roles (building ref to role; a building left out has none). Returns what they held before.
    /// The rank rule applies: nobody changes someone above them or gives a role above their own.
    pub async fn set_building_roles(&self, id: i64, wanted: &BTreeMap<String, String>, actor: Option<&User>) -> Result<BTreeMap<String, String>> {
        for role in wanted.values() {
            if !BUILDING_ROLES.contains(&role.as_str()) {
                return Err(Refusal::BadRole.into());
            }
            if actor.is_some_and(|a| rank(role) > rank(&a.role)) {
                return Err(Refusal::RoleTooHigh.into());
            }
        }
        let before = self.building_roles().await?.remove(&id).unwrap_or_default();
        let mut tx = relay_core::db::write(&self.pool).await?;
        target(&mut tx, id, actor).await?;
        sqlx::query("delete from building_roles where user_id = ?").bind(id).execute(&mut *tx).await?;
        for (building, role) in wanted {
            let uid = building.strip_prefix("building:relay:").unwrap_or("");
            let added = sqlx::query("insert into building_roles (user_id, building_id, role) select ?, id, ? from buildings where uid = ?")
                .bind(id)
                .bind(role)
                .bind(uid)
                .execute(&mut *tx)
                .await?;
            if added.rows_affected() == 0 {
                return Err(Refusal::NotFound.into());
            }
        }
        tx.commit().await?;
        Ok(before)
    }

    pub async fn get_user(&self, id: i64) -> Result<Option<User>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!("select {COLS} from users where id = ?"))).bind(id).fetch_optional(&self.pool).await?;
        Ok(row.as_ref().map(user_of))
    }

    pub async fn get_by_username(&self, username: &str) -> Result<Option<User>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!("select {COLS} from users where username = ?")))
            .bind(username.trim().to_lowercase())
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.as_ref().map(user_of))
    }

    // ------------------------------------------------------------ changing

    pub async fn create_user(&self, new: NewUser<'_>, actor: Option<&User>) -> Result<User> {
        let username = clean_username(new.username)?;
        let name = clean_name(new.name, Refusal::BadName)?;
        check_role(new.role)?;
        check_password(new.password)?;
        if actor.is_some_and(|a| rank(new.role) > rank(&a.role)) {
            return Err(Refusal::RoleTooHigh.into());
        }
        let pw = self.hash(new.password).await;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "insert into users (username, name, role, password_hash, must_change_password) values (?, ?, ?, ?, ?)\
             on conflict (username) do nothing returning {COLS}"
        )))
        .bind(username)
        .bind(name)
        .bind(new.role)
        .bind(pw)
        .bind(i64::from(new.temporary))
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(user_of).ok_or(Refusal::UsernameTaken.into())
    }

    /// Take back the Owner first run just made, when the rest of setup could not be saved. It is the only Owner, which
    /// [`Auth::delete_user`] rightly refuses to remove.
    pub async fn discard_first_owner(&self, id: i64) -> Result<()> {
        sqlx::query("delete from users where id = ?").bind(id).execute(&self.pool).await?;
        Ok(())
    }

    pub async fn update_user(&self, id: i64, changes: UserChanges<'_>, actor: Option<&User>) -> Result<User> {
        let new_name = changes.name.map(|n| clean_name(n, Refusal::BadName)).transpose()?;
        if let Some(r) = changes.role {
            check_role(r)?;
        }
        // Immediate wherever a transaction reads before it writes: a deferred one fails at once with "busy" when another writes between.
        let mut tx = relay_core::db::write(&self.pool).await?;
        let cur = target(&mut tx, id, actor).await?;
        if let Some(a) = actor {
            if changes.role.is_some_and(|r| rank(r) > rank(&a.role)) {
                return Err(Refusal::RoleTooHigh.into());
            }
            if changes.disabled == Some(true) && a.id == cur.id {
                return Err(Refusal::SelfAction.into());
            }
        }
        let final_role = changes.role.unwrap_or(&cur.role).to_string();
        let final_disabled = changes.disabled.unwrap_or(cur.disabled);
        if cur.role == "owner" && !cur.disabled && (final_role != "owner" || final_disabled) && !other_owner(&mut tx, cur.id).await? {
            return Err(Refusal::LastOwner.into());
        }
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "update users set name = ?, role = ?, disabled = ?, updated_at = ? where id = ? returning {COLS}"
        )))
        .bind(new_name.unwrap_or_else(|| cur.name.clone()))
        .bind(&final_role)
        .bind(i64::from(final_disabled))
        .bind(now())
        .bind(cur.id)
        .fetch_one(&mut *tx)
        .await?;
        if final_disabled {
            sqlx::query("delete from sessions where user_id = ?").bind(cur.id).execute(&mut *tx).await?;
        }
        if rank(&final_role) < rank(TOKEN_MIN_ROLE) {
            sqlx::query("delete from api_tokens where user_id = ?").bind(cur.id).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        if final_disabled {
            self.signed_out(cur.id);
        }
        Ok(user_of(&row))
    }

    pub async fn delete_user(&self, id: i64, actor: Option<&User>) -> Result<()> {
        let mut tx = relay_core::db::write(&self.pool).await?;
        let cur = target(&mut tx, id, actor).await?;
        if actor.is_some_and(|a| a.id == cur.id) {
            return Err(Refusal::SelfAction.into());
        }
        if cur.role == "owner" && !cur.disabled && !other_owner(&mut tx, cur.id).await? {
            return Err(Refusal::LastOwner.into());
        }
        sqlx::query("delete from users where id = ?").bind(cur.id).execute(&mut *tx).await?;
        tx.commit().await?;
        self.signed_out(cur.id);
        Ok(())
    }

    /// Reset a password and end every session of that user. A temporary one must be changed at next sign-in, and also clears
    /// the PIN (a forgotten or exposed password is no reason to keep the quicker way in).
    pub async fn set_password(&self, id: i64, new: &str, temporary: bool, actor: Option<&User>) -> Result<()> {
        check_password(new)?;
        let pw = self.hash(new).await;
        let mut tx = relay_core::db::write(&self.pool).await?;
        let cur = target(&mut tx, id, actor).await?;
        let t =i64::from(temporary);
        sqlx::query(
            "update users set password_hash = ?, must_change_password = ?, updated_at = ?,\
             pin_hash = case when ? then null else pin_hash end,\
             pin_failures = case when ? then 0 else pin_failures end where id = ?",
        )
        .bind(pw)
        .bind(t)
        .bind(now())
        .bind(t)
        .bind(t)
        .bind(cur.id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("delete from sessions where user_id = ?").bind(cur.id).execute(&mut *tx).await?;
        tx.commit().await?;
        self.signed_out(cur.id);
        Ok(())
    }

    /// The user changes their own password. Their other sessions end; `keep_token` (the cookie making this request) stays.
    pub async fn change_own_password(&self, user: &User, current: &str, new: &str, keep_token: Option<&str>) -> Result<()> {
        check_password(new)?;
        let stored: Option<String> =
            sqlx::query_scalar("select password_hash from users where id = ?").bind(user.id).fetch_optional(&self.pool).await?;
        let Some(stored) = stored else { return Err(Refusal::NotFound.into()) };
        if !self.verify(current, Some(&stored)).await {
            return Err(Refusal::WrongPassword.into());
        }
        if new == current {
            return Err(Refusal::SamePassword.into());
        }
        let pw = self.hash(new).await;
        let mut tx = relay_core::db::write(&self.pool).await?;
        // Only over the password that was just proved: an admin's reset made meanwhile wins.
        let changed = sqlx::query("update users set password_hash = ?, must_change_password = 0, updated_at = ? where id = ? and password_hash = ?")
            .bind(pw)
            .bind(now())
            .bind(user.id)
            .bind(&stored)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if changed == 0 {
            return Err(Refusal::WrongPassword.into());
        }
        crate::sessions::end_sessions_in(&mut tx, user.id, keep_token).await?;
        tx.commit().await?;
        self.signed_out(user.id);
        Ok(())
    }

    pub async fn set_pin(&self, user: &User, password: &str, pin: &str) -> Result<()> {
        check_pin(pin)?;
        let stored: Option<String> =
            sqlx::query_scalar("select password_hash from users where id = ?").bind(user.id).fetch_optional(&self.pool).await?;
        let Some(stored) = stored else { return Err(Refusal::NotFound.into()) };
        if !self.verify(password, Some(&stored)).await {
            return Err(Refusal::WrongPassword.into());
        }
        let h = self.hash(pin).await;
        // As above: no PIN is left behind by a password that was reset while this one was being made.
        let changed = sqlx::query("update users set pin_hash = ?, pin_failures = 0, updated_at = ? where id = ? and password_hash = ?")
            .bind(h)
            .bind(now())
            .bind(user.id)
            .bind(&stored)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if changed == 0 {
            return Err(Refusal::WrongPassword.into());
        }
        Ok(())
    }

    pub async fn clear_pin(&self, id: i64) -> Result<()> {
        let mut tx = relay_core::db::write(&self.pool).await?;
        sqlx::query("update users set pin_hash = null, pin_failures = 0, updated_at = ? where id = ?")
            .bind(now())
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("delete from sessions where user_id = ? and via = 'pin'").bind(id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    // ------------------------------------------------------------ proving who you are

    /// `bad_login` for an unknown user or a wrong password alike; `disabled` only once the password was right, so it tells
    /// nothing to someone guessing.
    pub async fn authenticate(&self, username: &str, password: &str) -> Result<User> {
        let uname = username.trim().to_lowercase();
        let row = if uname.is_empty() {
            None
        } else {
            sqlx::query(sqlx::AssertSqlSafe(format!("select {COLS}, password_hash from users where username = ?")))
                .bind(&uname)
                .fetch_optional(&self.pool)
                .await?
        };
        let Some(row) = row.filter(|_| password.chars().count() <= 200) else {
            self.burn().await;
            return Err(Refusal::BadLogin.into());
        };
        let stored: String = row.get("password_hash");
        if !self.verify(password, Some(&stored)).await {
            return Err(Refusal::BadLogin.into());
        }
        let user = user_of(&row);
        if user.disabled {
            return Err(Refusal::Disabled.into());
        }
        sqlx::query("update users set last_login = ? where id = ?").bind(now()).bind(user.id).execute(&self.pool).await?;
        if hash::needs_rehash(&stored, self.cost) {
            let h = self.hash(password).await;
            sqlx::query("update users set password_hash = ? where id = ? and password_hash = ?")
                .bind(h)
                .bind(user.id)
                .bind(&stored)
                .execute(&self.pool)
                .await?;
        }
        Ok(user)
    }

    /// Sign in with a PIN, only from a trusted device (`device_id` from [`Auth::device_for`]). The fifth wrong PIN in a row
    /// clears the PIN: `pin_cleared`.
    pub async fn authenticate_pin(&self, user_id: i64, pin: &str, device_id: Option<i64>) -> Result<User> {
        let Some(device_id) = device_id else { return Err(Refusal::NoDevice.into()) };
        let known: Option<i64> =
            sqlx::query_scalar("select 1 from trusted_devices where id = ?").bind(device_id).fetch_optional(&self.pool).await?;
        if known.is_none() {
            return Err(Refusal::NoDevice.into());
        }
        let row = sqlx::query(sqlx::AssertSqlSafe(format!("select {COLS}, pin_hash from users where id = ?")))
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await?;
        let stored: Option<String> = row.as_ref().and_then(|r| r.get("pin_hash"));
        let (Some(row), Some(stored)) = (row, stored) else {
            self.burn().await;
            return Err(Refusal::WrongPin.into());
        };
        let user = user_of(&row);
        if user.disabled {
            return Err(Refusal::Disabled.into());
        }
        // Count the try before checking it, so tries in flight together cannot outrun the limit.
        let tries: Option<i64> = sqlx::query_scalar(
            "update users set pin_failures = pin_failures + 1 where id = ? and pin_hash = ? and pin_failures < ? returning pin_failures",
        )
        .bind(user.id)
        .bind(&stored)
        .bind(PIN_ATTEMPTS)
        .fetch_optional(&self.pool)
        .await?;
        let Some(tries) = tries else { return Err(Refusal::PinCleared.into()) };
        if pin.len() <= 16 && self.verify(pin, Some(&stored)).await {
            let kept = sqlx::query("update users set pin_failures = 0, last_login = ? where id = ? and pin_hash = ?")
                .bind(now())
                .bind(user.id)
                .bind(&stored)
                .execute(&self.pool)
                .await?
                .rows_affected();
            return if kept == 0 { Err(Refusal::PinCleared.into()) } else { Ok(user) };
        }
        if tries < PIN_ATTEMPTS {
            return Err(Refusal::WrongPin.into());
        }
        let mut tx = relay_core::db::write(&self.pool).await?;
        sqlx::query("update users set pin_hash = null, pin_failures = 0 where id = ? and pin_hash = ?")
            .bind(user.id)
            .bind(&stored)
            .execute(&mut *tx)
            .await?;
        sqlx::query("delete from sessions where user_id = ? and via = 'pin'").bind(user.id).execute(&mut *tx).await?;
        tx.commit().await?;
        Err(Refusal::PinCleared.into())
    }

    /// People who can pick their name and type a PIN on a trusted device.
    pub(crate) async fn pin_users(&self) -> Result<Vec<(i64, String)>> {
        let rows = sqlx::query("select id, name from users where not disabled and pin_hash is not null order by lower(name), id")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(|r| (r.get("id"), r.get("name"))).collect())
    }
}

/// The row being changed, after the actor's rank rule. `not_found` / `account_above_you`.
async fn target(tx: &mut Transaction<'_, Sqlite>, id: i64, actor: Option<&User>) -> Result<User> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("select {COLS} from users where id = ?"))).bind(id).fetch_optional(&mut **tx).await?;
    let Some(row) = row else { return Err(Refusal::NotFound.into()) };
    let cur = user_of(&row);
    if actor.is_some_and(|a| rank(&cur.role) > rank(&a.role)) {
        return Err(Refusal::AccountAboveYou.into());
    }
    Ok(cur)
}

async fn other_owner(tx: &mut Transaction<'_, Sqlite>, id: i64) -> Result<bool> {
    let any: Option<i64> =
        sqlx::query_scalar("select 1 from users where role = 'owner' and not disabled and id <> ? limit 1")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?;
    Ok(any.is_some())
}

#[allow(dead_code, reason = "a helper that not every test uses")]
fn _unused(_: Error) {
    let _ = later(0);
}

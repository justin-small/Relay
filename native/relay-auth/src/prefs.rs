//! A person's own preferences (`app/prefs.py`): read with who is signed in (`/api/admin/me`), written through
//! `/api/admin/me/prefs`. A value is untrusted: whoever reads one checks its type and range before using it.

use serde_json::{Map, Value};
use sqlx::Row;

use crate::db::{now, Auth};
use crate::error::Result;

/// Bytes of JSON one value may be, and how many preferences one person may hold across all scopes.
pub const MAX_VALUE: usize = 4000;
pub const MAX_PER_USER: i64 = 200;

pub const BAD_SCOPE: &str = "That is not a valid preference scope.";
pub const BAD_NAME: &str = "That is not a valid preference name.";

/// `^[a-z][a-z0-9_]{0,39}$`
fn word(s: &str) -> bool {
    s.len() <= 40 && s.starts_with(|c: char| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn check(scope: &str, name: &str) -> std::result::Result<(), &'static str> {
    if !word(scope) {
        return Err(BAD_SCOPE);
    }
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() > 3 || !parts.iter().all(|p| word(p)) {
        return Err(BAD_NAME);
    }
    Ok(())
}

impl Auth {
    /// Every preference this user has, as `{scope: {name: value}}`. A value that is not valid JSON reads as null.
    pub async fn all_prefs(&self, user_id: i64) -> Result<Value> {
        let rows = sqlx::query("select scope, name, value from user_prefs where user_id = ? order by scope, name")
            .bind(user_id)
            .fetch_all(&self.pool)
            .await?;
        let mut out = Map::new();
        for r in rows {
            let scope: String = r.get("scope");
            let name: String = r.get("name");
            let value: String = r.get("value");
            let entry = out.entry(scope).or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(m) = entry {
                m.insert(name, serde_json::from_str(&value).unwrap_or(Value::Null));
            }
        }
        Ok(Value::Object(out))
    }

    /// Store one preference, replacing what was there; a null value removes it. The inner error is a fixed sentence.
    pub async fn set_pref(&self, user_id: i64, scope: &str, name: &str, value: &Value) -> Result<std::result::Result<(), String>> {
        if let Err(why) = check(scope, name) {
            return Ok(Err(why.to_owned()));
        }
        if value.is_null() {
            self.delete_row(user_id, scope, name).await?;
            return Ok(Ok(()));
        }
        let text = value.to_string();
        if text.len() > MAX_VALUE {
            return Ok(Err(format!("A preference can be at most {MAX_VALUE} bytes.")));
        }
        let mut tx = self.pool.begin_with("begin immediate").await?;
        if sqlx::query("select 1 from users where id = ?").bind(user_id).fetch_optional(&mut *tx).await?.is_none() {
            return Ok(Err("That user does not exist.".to_owned()));
        }
        let exists = sqlx::query("select 1 from user_prefs where user_id = ? and scope = ? and name = ?").bind(user_id).bind(scope).bind(name).fetch_optional(&mut *tx).await?;
        if exists.is_none() {
            let held: i64 = sqlx::query("select count(*) as n from user_prefs where user_id = ?").bind(user_id).fetch_one(&mut *tx).await?.get("n");
            if held >= MAX_PER_USER {
                return Ok(Err(format!("A person can keep at most {MAX_PER_USER} preferences.")));
            }
        }
        sqlx::query("insert into user_prefs (user_id, scope, name, value, updated_at) values (?, ?, ?, ?, ?) on conflict (user_id, scope, name) do update set value = excluded.value, updated_at = excluded.updated_at")
            .bind(user_id)
            .bind(scope)
            .bind(name)
            .bind(text)
            .bind(now())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Ok(()))
    }

    async fn delete_row(&self, user_id: i64, scope: &str, name: &str) -> Result<bool> {
        let done = sqlx::query("delete from user_prefs where user_id = ? and scope = ? and name = ?").bind(user_id).bind(scope).bind(name).execute(&self.pool).await?;
        Ok(done.rows_affected() > 0)
    }

    /// Remove one preference; `true` when there was one.
    pub async fn delete_pref(&self, user_id: i64, scope: &str, name: &str) -> Result<std::result::Result<bool, &'static str>> {
        match check(scope, name) {
            Ok(()) => Ok(Ok(self.delete_row(user_id, scope, name).await?)),
            Err(why) => Ok(Err(why)),
        }
    }
}

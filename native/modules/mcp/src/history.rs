//! Each person's conversations, in the database. Bounded: only the newest are kept, and a long one forgets its start.

use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

/// The most conversations one person keeps.
pub const KEPT: i64 = 50;
/// The most messages of a conversation given back to the model, and lines shown on the page.
pub const MESSAGES_MAX: usize = 60;
pub const LOG_MAX: usize = 200;
/// The most bytes of messages sent with one request.
pub const BYTES_MAX: usize = 300 * 1024;

const MIGRATIONS: [(&str, &str); 1] = [("0001_conversations", include_str!("../../../../app/modules/mcp/migrations/0001_conversations.sql"))];

pub async fn migrate(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::query("create table if not exists schema_migrations (namespace text not null, version text not null, applied_at text not null default (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')), primary key (namespace, version))")
        .execute(pool)
        .await?;
    // The write lock at the start: a transaction that reads and then writes is refused with "database is locked" at once.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let done: Vec<String> = sqlx::query_scalar("select version from schema_migrations where namespace = 'mcp'").fetch_all(&mut *tx).await?;
    for (version, sql) in MIGRATIONS {
        if done.iter().any(|d| d == version) {
            continue;
        }
        sqlx::raw_sql(sql).execute(&mut *tx).await?;
        sqlx::query("insert into schema_migrations (namespace, version) values ('mcp', ?)").bind(version).execute(&mut *tx).await?;
    }
    tx.commit().await
}

/// One conversation.
#[derive(Clone, Default, Debug)]
pub struct Conversation {
    /// 0 until first saved.
    pub id: i64,
    pub title: String,
    /// What the model is told, in the chat-completions shape, without the system prompt.
    pub messages: Vec<Value>,
    /// What the page shows.
    pub log: Vec<Value>,
    /// The calls waiting for a yes.
    pub pending: Vec<Value>,
}

impl Conversation {
    /// Drop the oldest exchanges until what is left fits, always starting at something a person said: a tool's answer without
    /// the call it answers is refused by the model.
    pub fn trim(&mut self) {
        let size = |m: &[Value]| m.iter().map(|v| v.to_string().len()).sum::<usize>();
        while self.messages.len() > MESSAGES_MAX || size(&self.messages) > BYTES_MAX {
            let next = self.messages.iter().skip(1).position(|m| m["role"] == "user").map(|i| i + 1);
            let Some(next) = next else { break };
            self.messages.drain(..next);
        }
        let over = self.log.len().saturating_sub(LOG_MAX);
        self.log.drain(..over);
    }
}

const DROPPED: &str = r#"{"dropped":"An older answer, left out to keep the request small. Read it again if you need it."}"#;

/// The messages one request sends: [`Conversation::trim`] cannot cut inside a turn, so a long one gives up its oldest tool
/// answers until it fits.
pub fn fitted(messages: &[Value]) -> Vec<Value> {
    let mut out = messages.to_vec();
    let mut size: usize = out.iter().map(|v| v.to_string().len()).sum();
    for message in out.iter_mut().filter(|m| m["role"] == "tool") {
        if size <= BYTES_MAX {
            break;
        }
        let before = message.to_string().len();
        message["content"] = json!(DROPPED);
        size = size.saturating_sub(before).saturating_add(message.to_string().len());
    }
    out
}

pub async fn list(pool: &SqlitePool, user: i64) -> Result<Vec<Value>, sqlx::Error> {
    let rows = sqlx::query("select id, title, updated_at from mcp_conversations where user_id = ? order by updated_at desc, id desc").bind(user).fetch_all(pool).await?;
    rows.iter().map(|r| Ok(json!({"id": r.try_get::<i64, _>("id")?, "title": r.try_get::<String, _>("title")?, "updated_at": r.try_get::<String, _>("updated_at")?}))).collect()
}

/// This person's conversation; someone else's is not found.
pub async fn get(pool: &SqlitePool, user: i64, id: i64) -> Result<Option<Conversation>, sqlx::Error> {
    let Some(row) = sqlx::query("select title, body from mcp_conversations where id = ? and user_id = ?").bind(id).bind(user).fetch_optional(pool).await? else { return Ok(None) };
    let body: Value = serde_json::from_str(&row.try_get::<String, _>("body")?).unwrap_or_default();
    let list = |key: &str| body[key].as_array().cloned().unwrap_or_default();
    Ok(Some(Conversation { id, title: row.try_get("title")?, messages: list("messages"), log: list("log"), pending: list("pending") }))
}

/// Keep it, and forget this person's oldest beyond [`KEPT`].
pub async fn save(pool: &SqlitePool, user: i64, conversation: &mut Conversation) -> Result<(), sqlx::Error> {
    conversation.trim();
    let body = json!({"messages": conversation.messages, "log": conversation.log, "pending": conversation.pending}).to_string();
    if conversation.id == 0 {
        let done = sqlx::query("insert into mcp_conversations (user_id, title, body) values (?, ?, ?)").bind(user).bind(&conversation.title).bind(&body).execute(pool).await?;
        conversation.id = done.last_insert_rowid();
        sqlx::query("delete from mcp_conversations where user_id = ? and id not in (select id from mcp_conversations where user_id = ? order by id desc limit ?)")
            .bind(user)
            .bind(user)
            .bind(KEPT)
            .execute(pool)
            .await?;
    } else {
        sqlx::query("update mcp_conversations set body = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') where id = ? and user_id = ?").bind(&body).bind(conversation.id).bind(user).execute(pool).await?;
    }
    Ok(())
}

pub async fn delete(pool: &SqlitePool, user: i64, id: i64) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("delete from mcp_conversations where id = ? and user_id = ?").bind(id).bind(user).execute(pool).await?;
    Ok(done.rows_affected() > 0)
}

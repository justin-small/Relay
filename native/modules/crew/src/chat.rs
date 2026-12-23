//! Crew team chat (`chat.py`, #230): a team channel and a channel per crew role. History is kept 30 days and a client is shown the newest 100 of a
//! channel. A new message reaches phones that have the chat open over server-sent events (a one-way stream; posting is an ordinary request).
//!
//! A channel is `team` (everyone who may use chat) or `role:<role>` (the free-text role an admin set, lowercased), readable by the people who hold that role
//! and by moderators, who may also delete any message. The quiet push for a message is not here yet.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Mutex, PoisonError};

use relay_core::access::Caller;
use relay_core::Host;
use relay_core::text::fold;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use tokio::sync::mpsc;

use crate::store::{self, Invalid, Namer, Result};

pub const KEEP_DAYS: i64 = 30;
pub const MIRROR: i64 = 100;
pub const BODY_MAX: usize = 500;
pub const RATE_COUNT: usize = 5;
pub const RATE_S: f64 = 10.0;
pub const TEAM: &str = "team";
/// A stream that falls this many events behind is closed, so its phone reconnects and reloads instead of the host holding the memory.
pub const QUEUE: usize = 200;

pub fn role_channel(role: &str) -> Option<String> {
    let text = fold(role);
    (!text.is_empty()).then(|| format!("role:{text}"))
}

pub fn clean_body(raw: &Value) -> Result<String> {
    let refused = |t: &str| Invalid::with(400, t);
    let Some(text) = raw.as_str() else { return Err(refused("Write a message as text.")) };
    if text.chars().any(|c| ((c as u32) < 32 && c != '\n') || c as u32 == 127) {
        return Err(refused("Write a message as text."));
    }
    let mut text = text.trim().lines().map(str::trim_end).collect::<Vec<_>>().join("\n");
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    if text.is_empty() {
        return Err(refused("Write a message first."));
    }
    if text.chars().count() > BODY_MAX {
        return Err(refused(&format!("A message is at most {BODY_MAX} characters.")));
    }
    Ok(text)
}

/// The channel of this person's own crew role, if they have one.
pub async fn own_channel(pool: &SqlitePool, user_id: i64, current: &Namer) -> Result<Option<String>> {
    Ok(role_channel(&store::crew_role(pool, user_id, current).await?))
}

pub async fn can_read(pool: &SqlitePool, user: &Caller, channel: &Value, current: &Namer) -> Result<bool> {
    let Some(channel) = channel.as_str() else { return Ok(false) };
    if channel == TEAM {
        return Ok(true);
    }
    if !channel.starts_with("role:") || channel.chars().count() > 50 {
        return Ok(false);
    }
    Ok(user.can("crew.moderate") || own_channel(pool, user.id, current).await?.as_deref() == Some(channel))
}

/// The channels this person sees: team, their own role's, and for a moderator every role in use.
pub async fn channels_for(pool: &SqlitePool, user: &Caller, current: &Namer) -> Result<Vec<Value>> {
    let on: BTreeSet<String> = sqlx::query_scalar("select channel from crew_chat_push where user_id = ?").bind(user.id).fetch_all(pool).await?.into_iter().collect();
    let mut out = vec![json!({"id": TEAM, "title": "Team", "push": on.contains(TEAM)})];
    let mine_role = store::crew_role(pool, user.id, current).await?;
    let mut wanted: Vec<(Option<String>, String)> = Vec::new();
    if let Some(c) = role_channel(&mine_role) {
        wanted.push((Some(c), mine_role));
    }
    if user.can("crew.moderate") {
        let roles: BTreeSet<String> = store::people_list(pool, current).await?.into_iter().filter_map(|p| p["crew_role"].as_str().filter(|r| !r.is_empty()).map(str::to_owned)).collect();
        wanted.extend(roles.into_iter().map(|r| (role_channel(&r), r)));
    }
    let mut seen = BTreeSet::new();
    for (cid, title) in wanted {
        if let Some(cid) = cid.filter(|c| seen.insert(c.clone())) {
            out.push(json!({"id": cid, "title": title, "push": on.contains(&cid)}));
        }
    }
    Ok(out)
}

/// The channel's own title: the team's, or the role's as someone holds it. The writer's role is not it (a moderator writes in every channel).
pub async fn title_of(pool: &SqlitePool, channel: &str, current: &Namer) -> Result<String> {
    if channel == TEAM {
        return Ok("Team".to_owned());
    }
    let people = store::people_list(pool, current).await?;
    let role = people.iter().filter_map(|p| p["crew_role"].as_str()).find(|r| role_channel(r).as_deref() == Some(channel));
    Ok(role.unwrap_or("Chat").to_owned())
}

fn row(r: &sqlx::sqlite::SqliteRow) -> Value {
    json!({"id": r.get::<i64, _>("id"), "channel": r.get::<String, _>("channel"), "user_id": r.get::<Option<i64>, _>("user_id"), "author": r.get::<String, _>("author"),
           "role": r.get::<String, _>("role"), "body": r.get::<String, _>("body"), "ts": r.get::<i64, _>("ts")})
}

const COLS: &str = "id, channel, user_id, author, role, body, cast(strftime('%s', created_at) as integer) as ts";

/// The newest `limit` messages of a channel, oldest first; with `after`, only those newer than that id.
pub async fn history(pool: &SqlitePool, channel: &str, limit: i64, after: i64) -> Result<Vec<Value>> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!("select {COLS} from crew_chat_messages where channel = ? and id > ? order by id desc limit ?")))
        .bind(channel)
        .bind(after)
        .bind(limit.clamp(1, MIRROR))
        .fetch_all(pool)
        .await?;
    Ok(rows.iter().rev().map(row).collect())
}

/// The longest key a phone may give a message, and how many messages are remembered by theirs.
const KEY_MAX: usize = 64;
const SENT_MAX: usize = 256;

/// Messages lately taken from phones, by the key each gave: a resend (the line dropped before the answer arrived) is
/// answered without posting it twice. In memory only.
#[derive(Default)]
pub struct Sent(Mutex<VecDeque<(i64, String, Value)>>);

impl Sent {
    #[must_use]
    pub fn find(&self, user_id: i64, key: &str) -> Option<Value> {
        let sent = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        sent.iter().find(|(u, k, _)| *u == user_id && k == key).map(|(_, _, m)| m.clone())
    }

    pub fn keep(&self, user_id: i64, key: &str, message: &Value) {
        if key.is_empty() || key.len() > KEY_MAX {
            return;
        }
        let mut sent = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if sent.len() >= SENT_MAX {
            sent.pop_front();
        }
        sent.push_back((user_id, key.to_owned(), message.clone()));
    }
}

/// Who has posted lately, so one person cannot flood the chat.
#[derive(Default)]
pub struct Rate(Mutex<HashMap<i64, VecDeque<f64>>>);

impl Rate {
    pub fn ok(&self, user_id: i64, now: f64) -> bool {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let q = all.entry(user_id).or_default();
        while q.front().is_some_and(|t| *t <= now - RATE_S) {
            q.pop_front();
        }
        if q.len() >= RATE_COUNT {
            return false;
        }
        q.push_back(now);
        true
    }
}

pub async fn post(pool: &SqlitePool, rate: &Rate, user: &Caller, channel: &Value, body: &Value, current: &Namer, now: f64) -> Result<Value> {
    let text = clean_body(body)?;
    if !can_read(pool, user, channel, current).await? {
        return Err(Invalid::with(403, "You cannot post in that channel."));
    }
    if !rate.ok(user.id, now) {
        return Err(Invalid::with(429, "Slow down: a few messages at a time."));
    }
    let role = store::crew_role(pool, user.id, current).await?;
    let id: i64 = sqlx::query_scalar("insert into crew_chat_messages (channel, user_id, author, role, body, created_at) values (?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch')) returning id")
        .bind(channel.as_str())
        .bind(user.id)
        .bind(user.shown())
        .bind(&role)
        .bind(&text)
        .bind(now)
        .fetch_one(pool)
        .await?;
    sqlx::query("delete from crew_chat_messages where created_at < strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch')").bind(now - (KEEP_DAYS * 86400) as f64).execute(pool).await?;
    let r = sqlx::query(sqlx::AssertSqlSafe(format!("select {COLS} from crew_chat_messages where id = ?"))).bind(id).fetch_one(pool).await?;
    Ok(row(&r))
}

/// Delete a message: its author may, and so may a moderator. Returns it (for telling the open chats).
pub async fn remove(pool: &SqlitePool, user: &Caller, message_id: i64, current: &Namer) -> Result<Value> {
    let found = sqlx::query(sqlx::AssertSqlSafe(format!("select {COLS} from crew_chat_messages where id = ?"))).bind(message_id).fetch_optional(pool).await?;
    let Some(found) = found else { return Err(Invalid::with(404, "No such message.")) };
    let msg = row(&found);
    let mine = msg["user_id"].as_i64() == Some(user.id);
    if !(mine || user.can("crew.moderate")) || !can_read(pool, user, &msg["channel"], current).await? {
        return Err(Invalid::with(403, "You cannot delete that message."));
    }
    sqlx::query("delete from crew_chat_messages where id = ?").bind(message_id).execute(pool).await?;
    Ok(msg)
}

/// The accounts this person blocked in chat.
pub async fn blocked(pool: &SqlitePool, user_id: i64) -> Result<BTreeSet<i64>> {
    Ok(sqlx::query_scalar("select blocked_id from crew_chat_blocks where user_id = ?").bind(user_id).fetch_all(pool).await?.into_iter().collect())
}

/// A history as one person sees it: nothing from someone they blocked, and for a moderator how many reported each message.
pub async fn for_viewer(pool: &SqlitePool, user: &Caller, mut messages: Vec<Value>) -> Result<Vec<Value>> {
    let hidden = blocked(pool, user.id).await?;
    messages.retain(|m| !m["user_id"].as_i64().is_some_and(|id| hidden.contains(&id)));
    if user.can("crew.moderate") {
        let counts: HashMap<i64, i64> = sqlx::query_as("select message_id, count(*) from crew_chat_reports group by message_id").fetch_all(pool).await?.into_iter().collect();
        for m in &mut messages {
            if let (Some(n), Some(o)) = (m["id"].as_i64().and_then(|id| counts.get(&id).copied()), m.as_object_mut()) {
                o.insert("reports".into(), n.into());
            }
        }
    }
    Ok(messages)
}

/// Someone else's message that this person can read, for reporting it or blocking who wrote it.
async fn readable_from_another(pool: &SqlitePool, user: &Caller, message_id: i64, current: &Namer) -> Result<Value> {
    let found = sqlx::query(sqlx::AssertSqlSafe(format!("select {COLS} from crew_chat_messages where id = ?"))).bind(message_id).fetch_optional(pool).await?;
    let Some(found) = found else { return Err(Invalid::with(404, "No such message.")) };
    let msg = row(&found);
    if !can_read(pool, user, &msg["channel"], current).await? {
        return Err(Invalid::with(404, "No such message."));
    }
    if msg["user_id"].as_i64() == Some(user.id) {
        return Err(Invalid::new("That is your own message."));
    }
    Ok(msg)
}

/// Flag a message for the moderators. Reporting it twice counts once.
pub async fn report(pool: &SqlitePool, user: &Caller, message_id: i64, current: &Namer) -> Result<Value> {
    let msg = readable_from_another(pool, user, message_id, current).await?;
    sqlx::query("insert into crew_chat_reports (message_id, user_id) values (?, ?) on conflict do nothing").bind(message_id).bind(user.id).execute(pool).await?;
    Ok(msg)
}

/// A moderator looked and is keeping the message.
pub async fn dismiss(pool: &SqlitePool, user: &Caller, message_id: i64) -> Result<()> {
    if !user.can("crew.moderate") {
        return Err(Invalid::with(403, "You cannot clear reports."));
    }
    sqlx::query("delete from crew_chat_reports where message_id = ?").bind(message_id).execute(pool).await?;
    Ok(())
}

/// Stop seeing what the author of this message writes.
pub async fn block(pool: &SqlitePool, user: &Caller, message_id: i64, current: &Namer) -> Result<()> {
    let msg = readable_from_another(pool, user, message_id, current).await?;
    let Some(other) = msg["user_id"].as_i64() else { return Err(Invalid::new("That account is gone.")) };
    sqlx::query("insert into crew_chat_blocks (user_id, blocked_id, name) values (?, ?, ?) on conflict do nothing")
        .bind(user.id)
        .bind(other)
        .bind(msg["author"].as_str().unwrap_or(""))
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn unblock(pool: &SqlitePool, user_id: i64, other: i64) -> Result<()> {
    sqlx::query("delete from crew_chat_blocks where user_id = ? and blocked_id = ?").bind(user_id).bind(other).execute(pool).await?;
    Ok(())
}

/// Who this person blocked: `[{"user_id", "name"}]`.
pub async fn blocks(pool: &SqlitePool, user_id: i64) -> Result<Vec<Value>> {
    let rows: Vec<(i64, String)> = sqlx::query_as("select blocked_id, name from crew_chat_blocks where user_id = ? order by name").bind(user_id).fetch_all(pool).await?;
    Ok(rows.into_iter().map(|(id, name)| json!({"user_id": id, "name": name})).collect())
}

/// Lower case, with everything but letters and digits as one space, and a space at each end.
fn words(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut out = String::from(" ");
    for w in lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        out.push_str(w);
        out.push(' ');
    }
    out
}

/// Whether a message has a word or phrase the church does not allow, matched whole.
pub fn objectionable(body: &str, not_allowed: &[String]) -> bool {
    let body = words(body);
    not_allowed.iter().map(|w| words(w)).any(|w| w.len() > 1 && body.contains(&w))
}

pub async fn set_push(pool: &SqlitePool, user: &Caller, channel: &Value, on: &Value, current: &Namer) -> Result<()> {
    let (Some(on), true) = (on.as_bool(), can_read(pool, user, channel, current).await?) else { return Err(Invalid::new("Choose a channel you can read, and on or off.")) };
    let channel = channel.as_str().unwrap_or("");
    if on {
        sqlx::query("insert into crew_chat_push (user_id, channel) values (?, ?) on conflict do nothing").bind(user.id).bind(channel).execute(pool).await?;
    } else {
        sqlx::query("delete from crew_chat_push where user_id = ? and channel = ?").bind(user.id).bind(channel).execute(pool).await?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------------- the open chats
struct Sub {
    id: u64,
    user_id: i64,
    moderator: bool,
    role_chan: Option<String>,
    blocked: BTreeSet<i64>,
    tx: mpsc::Sender<Value>,
}

impl Sub {
    fn sees(&self, channel: &str) -> bool {
        channel == TEAM || self.moderator || self.role_chan.as_deref() == Some(channel)
    }
}

/// The streams open right now. One that falls [`QUEUE`] events behind is closed, so its phone reconnects and reloads.
#[derive(Default)]
pub struct Hub {
    subs: Mutex<(u64, Vec<Sub>)>,
}

impl Hub {
    fn lock(&self) -> std::sync::MutexGuard<'_, (u64, Vec<Sub>)> {
        self.subs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Open a stream for this person: its id (to close it later) and the events they may see.
    pub fn subscribe(&self, user: &Caller, role_chan: Option<String>) -> (u64, mpsc::Receiver<Value>) {
        let (tx, rx) = mpsc::channel(QUEUE);
        let mut g = self.lock();
        g.0 += 1;
        let id = g.0;
        g.1.push(Sub { id, user_id: user.id, moderator: user.can("crew.moderate"), role_chan, blocked: BTreeSet::new(), tx });
        (id, rx)
    }

    /// Keep what these accounts write off one stream.
    pub fn hide(&self, id: u64, blocked: BTreeSet<i64>) {
        if let Some(s) = self.lock().1.iter_mut().find(|s| s.id == id) {
            s.blocked = blocked;
        }
    }

    /// Tell the moderators' open chats to look again (a message was reported, or a report cleared).
    pub fn tell_moderators(&self, event: &Value) {
        self.lock().1.retain(|s| !s.moderator || s.tx.try_send(event.clone()).is_ok());
    }

    pub fn unsubscribe(&self, id: u64) {
        self.lock().1.retain(|s| s.id != id);
    }

    /// Who has the chat open.
    pub fn watching(&self) -> BTreeSet<i64> {
        self.lock().1.iter().map(|s| s.user_id).collect()
    }

    pub fn publish(&self, channel: &str, event: &Value) {
        // A full queue drops the stream (its sender goes with it, so the phone's stream ends and it reconnects).
        let author = event["message"]["user_id"].as_i64();
        self.lock().1.retain(|s| !s.sees(channel) || author.is_some_and(|a| s.blocked.contains(&a)) || s.tx.try_send(event.clone()).is_ok());
    }

    /// A person signed out, was turned off, or changed role: end their streams so they reconnect fresh.
    pub fn drop_user(&self, user_id: i64) {
        self.lock().1.retain(|s| s.user_id != user_id);
    }

    pub fn drop_all(&self) {
        self.lock().1.clear();
    }

    pub fn len(&self) -> usize {
        self.lock().1.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

// ------------------------------------------------------------------------------------------------------- quiet notifications
/// A person's own channel and whether they may read `channel`, from what is stored about them (not from a request).
async fn may_read(pool: &SqlitePool, host: &Host, user_id: i64, channel: &str, current: &Namer) -> Result<bool> {
    if channel == TEAM {
        return Ok(true);
    }
    if !channel.starts_with("role:") || channel.chars().count() > 50 {
        return Ok(false);
    }
    Ok(host.user_can(user_id, "crew.moderate").await || own_channel(pool, user_id, current).await?.as_deref() == Some(channel))
}

/// Who gets a quiet notification: opted in for this channel, allowed to read it, not the author, and not already looking at the chat.
pub async fn push_targets(pool: &SqlitePool, host: &Host, channel: &str, author_id: Option<i64>, watching: &BTreeSet<i64>, current: &Namer) -> Result<Vec<i64>> {
    let ids: Vec<i64> = sqlx::query_scalar("select p.user_id from crew_chat_push p join users u on u.id = p.user_id where p.channel = ? and u.disabled = 0 and not exists (select 1 from crew_chat_blocks b where b.user_id = p.user_id and b.blocked_id = ?)")
        .bind(channel)
        .bind(author_id)
        .fetch_all(pool)
        .await?;
    let mut out = Vec::new();
    for uid in ids {
        if Some(uid) == author_id || watching.contains(&uid) {
            continue;
        }
        if host.user_can(uid, "crew.chat").await && may_read(pool, host, uid, channel, current).await? {
            out.push(uid);
        }
    }
    Ok(out)
}

/// Send the quiet pushes for one message. Returns how many people took it.
pub async fn notify(pool: &SqlitePool, host: &Host, message: &Value, watching: &BTreeSet<i64>, sender: &crate::webpush::Sender, current: &Namer, now: u64) -> Result<usize> {
    let channel = message["channel"].as_str().unwrap_or("");
    let ids = push_targets(pool, host, channel, message["user_id"].as_i64(), watching, current).await?;
    if ids.is_empty() {
        return Ok(0);
    }
    let secrets = host.using::<relay_core::caps::SecretsCap>(relay_core::caps::SECRETS);
    let key = crate::notifications::vapid_key(pool, secrets.as_ref().map(|s| &*s.0)).await?;
    let title = title_of(pool, channel, current).await?;
    let body: String = message["body"].as_str().unwrap_or("").chars().take(80).collect();
    let tag: String = channel.chars().take(40).collect();
    let payload = json!({"title": title, "body": format!("{}: {body}", message["author"].as_str().unwrap_or("")), "url": "/crew#chat", "tag": format!("chat-{tag}"), "quiet": true});
    let mut took = 0;
    for uid in ids {
        if crate::notifications::push_user(pool, &key, sender, uid, &payload, now).await {
            took += 1;
        }
    }
    Ok(took)
}

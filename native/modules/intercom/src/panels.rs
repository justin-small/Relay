//! Caption panels on intercom channels.
//!
//! A panel speaks the phones' own protocol: it opens `/intercom/ws` and says hello with `panel:<panel id>:<key>`, where
//! the key is 32 hex digits it made itself. A panel Relay does not know waits in [`Pending`]; the channel editor lists
//! it with a pairing code made from the key and Relay's certificate, which the panel shows too. Saving the channel with
//! that code pairs it. From then on it is a member like any other, under an id no account has ([`BASE`]).

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sqlx::{Row, Sqlite, SqlitePool, Transaction};

use crate::devices::{self, Authenticated, Rights};
use crate::store::{Invalid, Result};

/// A panel's user id and device id are `BASE + n`. Accounts count up from 1, and a LiveKit identity allows nine digits.
pub const BASE: i64 = 900_000_000;
pub const PENDING_FOR: Duration = Duration::from_secs(60);
pub const PENDING_MAX: usize = 64;
const PREFIX: &str = "panel:";

#[must_use]
pub fn is_panel(id: i64) -> bool {
    id >= BASE
}

/// `(panel id, key)` from a panel's credential; `None` for a phone's, or one that is not well formed.
#[must_use]
pub fn parts(credential: &str) -> Option<(&str, &str)> {
    let (panel, key) = credential.strip_prefix(PREFIX)?.rsplit_once(':')?;
    let id_ok = (1..=64).contains(&panel.len()) && panel.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    let key_ok = key.len() == 32 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    (id_ok && key_ok).then_some((panel, key))
}

/// Panels that asked and are not paired yet, newest key per panel. Forgotten when they stop asking.
#[derive(Default)]
pub struct Pending(Mutex<BTreeMap<String, (String, Instant)>>);

impl Pending {
    fn alive(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, (String, Instant)>> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, (_, at)| at.elapsed() < PENDING_FOR);
        all
    }

    pub fn ask(&self, panel: &str, key: &str) {
        let mut all = self.alive();
        if all.len() < PENDING_MAX || all.contains_key(panel) {
            all.insert(panel.to_owned(), (key.to_owned(), Instant::now()));
        }
    }

    #[must_use]
    pub fn all(&self) -> Vec<(String, String)> {
        self.alive().iter().map(|(p, (k, _))| (p.clone(), k.clone())).collect()
    }

    fn forget(&self, panel: &str) {
        self.alive().remove(panel);
    }
}

/// The paired panel whose key this is.
pub async fn authenticate(pool: &SqlitePool, panel: &str, key: &str) -> Result<Option<Authenticated>> {
    let row = sqlx::query("select n, name from intercom_panels where panel = ? and key_sha = ?").bind(panel).bind(devices::hash(key)).fetch_optional(pool).await?;
    Ok(row.map(|r| {
        let (id, name) = (BASE + r.get::<i64, _>("n"), r.get::<String, _>("name"));
        Authenticated { device_id: id, user_id: id, name: name.clone(), user_name: name, fresh: None }
    }))
}

/// What the panel is told it may use, shaped as a phone's (`devices::phone_config`). A panel has no choices of its
/// own to keep: it hears every channel it may listen to and can talk on every one it may talk on.
pub async fn config(pool: &SqlitePool, id: i64) -> Result<Vec<Value>> {
    let rows = sqlx::query(
        "select c.id, c.name, c.colour, c.mode, m.can_talk, m.can_listen, m.priority from intercom_panel_members m \
         join intercom_channels c on c.id = m.channel_id where m.n = ? order by c.sort, c.id",
    )
    .bind(id - BASE)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let (talk, listen) = (r.get::<i64, _>("can_talk"), r.get::<i64, _>("can_listen"));
            json!({"id": r.get::<i64, _>("id"), "name": r.get::<String, _>("name"), "colour": r.get::<String, _>("colour"), "mode": r.get::<String, _>("mode"),
                   "can_talk": talk, "can_listen": listen, "priority": r.get::<i64, _>("priority"), "talk_selected": talk, "listen_selected": listen, "volume": 100})
        })
        .collect())
}

pub async fn rights(pool: &SqlitePool, id: i64, channel_id: i64) -> Result<Option<Rights>> {
    let row = sqlx::query("select can_talk, can_listen, priority from intercom_panel_members where n = ? and channel_id = ?").bind(id - BASE).bind(channel_id).fetch_optional(pool).await?;
    Ok(row.map(|r| {
        let talk = r.get::<i64, _>("can_talk") != 0;
        Rights { can_talk: talk, can_listen: r.get::<i64, _>("can_listen") != 0, priority: r.get("priority"), talk_selected: talk }
    }))
}

/// A channel's panels, as the editor shows them: `n` is what the live side calls `BASE + n`.
pub async fn of_channel(pool: &SqlitePool, channel_id: i64) -> Result<Vec<Value>> {
    let rows = sqlx::query(
        "select p.n, p.panel, p.name, m.can_talk, m.can_listen, m.priority from intercom_panel_members m join intercom_panels p on p.n = m.n \
         where m.channel_id = ? order by lower(p.name), p.n",
    )
    .bind(channel_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            json!({"panel": r.get::<String, _>("panel"), "name": r.get::<String, _>("name"), "user_id": BASE + r.get::<i64, _>("n"),
                   "can_talk": r.get::<i64, _>("can_talk"), "can_listen": r.get::<i64, _>("can_listen"), "priority": r.get::<i64, _>("priority")})
        })
        .collect())
}

/// Every panel ever paired: `(panel id, name)`.
pub async fn known(pool: &SqlitePool) -> Result<Vec<(String, String)>> {
    let rows = sqlx::query("select panel, name from intercom_panels order by lower(name), n").fetch_all(pool).await?;
    Ok(rows.iter().map(|r| (r.get("panel"), r.get("name"))).collect())
}

/// A panel in a channel save. `pair` is the key of a waiting panel whose code the operator saw.
#[derive(Debug, Clone)]
pub struct Wanted {
    pub panel: String,
    pub name: String,
    pub can_talk: bool,
    pub can_listen: bool,
    pub priority: i64,
    pub pair: Option<String>,
}

/// Puts exactly `want` on the channel, inside the caller's transaction. Returns the ids whose rights changed and the
/// ids now on the channel. A key that changes is written only when the save carries it.
pub async fn save(tx: &mut Transaction<'_, Sqlite>, channel_id: i64, want: &[Wanted]) -> Result<(Vec<i64>, Vec<i64>)> {
    let have: Vec<(i64, i64, i64, i64)> = sqlx::query("select n, can_talk, can_listen, priority from intercom_panel_members where channel_id = ?")
        .bind(channel_id)
        .fetch_all(&mut **tx)
        .await?
        .iter()
        .map(|r| (r.get("n"), r.get("can_talk"), r.get("can_listen"), r.get("priority")))
        .collect();
    let (mut touched, mut on) = (Vec::new(), Vec::new());
    for w in want {
        if !(w.can_talk || w.can_listen) {
            return Err(Invalid::new("A panel must be able to talk or listen. Remove it instead."));
        }
        if let Some(key) = &w.pair {
            sqlx::query("insert into intercom_panels (panel, name, key_sha) values (?, ?, ?) on conflict (panel) do update set name = excluded.name, key_sha = excluded.key_sha")
                .bind(&w.panel)
                .bind(&w.name)
                .bind(devices::hash(key))
                .execute(&mut **tx)
                .await?;
        }
        let Some(n) = sqlx::query_scalar::<_, i64>("select n from intercom_panels where panel = ?").bind(&w.panel).fetch_optional(&mut **tx).await? else {
            return Err(Invalid::with(409, "That panel is not waiting to be added. Open its intercom screen and try again."));
        };
        on.push(BASE + n);
        let row = (n, i64::from(w.can_talk), i64::from(w.can_listen), w.priority);
        if have.contains(&row) && w.pair.is_none() {
            continue;
        }
        sqlx::query(
            "insert into intercom_panel_members (channel_id, n, can_talk, can_listen, priority) values (?, ?, ?, ?, ?) \
             on conflict (channel_id, n) do update set can_talk = excluded.can_talk, can_listen = excluded.can_listen, priority = excluded.priority",
        )
        .bind(channel_id)
        .bind(n)
        .bind(row.1)
        .bind(row.2)
        .bind(row.3)
        .execute(&mut **tx)
        .await?;
        touched.push(BASE + n);
    }
    for (n, ..) in have {
        if on.contains(&(BASE + n)) {
            continue;
        }
        sqlx::query("delete from intercom_panel_members where channel_id = ? and n = ?").bind(channel_id).bind(n).execute(&mut **tx).await?;
        touched.push(BASE + n);
    }
    Ok((touched, on))
}

/// Drop a panel that is now paired from the waiting list.
pub fn paired(pending: &Pending, want: &[Wanted]) {
    for w in want.iter().filter(|w| w.pair.is_some()) {
        pending.forget(&w.panel);
    }
}

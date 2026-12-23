//! The Intercom live page (`live.py`, #241): one snapshot of who is on and who is talking. The operator's overrides are in `routes.rs`.
//!
//! The page keeps one stream open and is sent the whole state whenever something changes, and every couple of seconds anyway so loss and jitter move.
//! Nothing here is stored: mutes live in the arbiter and clear on restart.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use crate::arbiter::Arbiter;
use crate::presence::Presence;
use crate::store;
use crate::watchdog::Watchdog;

pub const REFRESH_S: f64 = 2.0;
/// A press and its release arrive together.
pub const COALESCE_S: f64 = 0.1;

fn level(t: &Value, value: Option<f64>, warn: &str, error: &str) -> &'static str {
    let Some(v) = value else { return "" };
    if t[error].as_f64().is_some_and(|l| v > l) {
        "bad"
    } else if t[warn].as_f64().is_some_and(|l| v > l) {
        "warn"
    } else {
        "ok"
    }
}

/// Everything the page draws.
pub async fn snapshot(pool: &SqlitePool, presence: &Presence, arbiter: &Arbiter, watchdog: &Watchdog) -> store::Result<Value> {
    let t = watchdog.thresholds();
    let label = store::production(pool).await?;
    let channels = sqlx::query("select id, name, colour, mode from intercom_channels order by sort, id").fetch_all(pool).await?;
    let members = sqlx::query("select user_id, channel_id, can_listen, priority from intercom_channel_members").fetch_all(pool).await?;
    let choices = sqlx::query("select user_id, channel_id from intercom_user_choices where listen_selected != 0").fetch_all(pool).await?;
    let roles: BTreeMap<i64, String> = sqlx::query("select id, role from users").fetch_all(pool).await?.iter().map(|r| (r.get("id"), r.get("role"))).collect();
    let phones: BTreeMap<i64, String> = sqlx::query("select id, name from intercom_devices").fetch_all(pool).await?.iter().map(|r| (r.get("id"), r.get("name"))).collect();

    let conns = presence.connected();
    let (muted_all, muted_channels, muted_users) = arbiter.muted();
    let leases = arbiter.leases();
    let names: BTreeMap<i64, String> = channels.iter().map(|r| (r.get("id"), r.get("name"))).collect();
    let mut listens: BTreeSet<(i64, i64)> = choices.iter().map(|r| (r.get("user_id"), r.get("channel_id"))).collect();
    let mut hears: BTreeSet<(i64, i64)> = members.iter().filter(|r| r.get::<i64, _>("can_listen") != 0).map(|r| (r.get("user_id"), r.get("channel_id"))).collect();
    let mut priority: BTreeMap<i64, i64> = BTreeMap::new();
    for m in &members {
        let p: i64 = m.get("priority");
        let held = priority.entry(m.get("user_id")).or_insert(p);
        *held = (*held).min(p);
    }
    // A panel hears every channel it may listen to; it has no choices of its own.
    for m in sqlx::query("select n, channel_id, can_listen, priority from intercom_panel_members").fetch_all(pool).await? {
        let (id, channel, p): (i64, i64, i64) = (crate::panels::BASE + m.get::<i64, _>("n"), m.get("channel_id"), m.get("priority"));
        let held = priority.entry(id).or_insert(p);
        *held = (*held).min(p);
        if m.get::<i64, _>("can_listen") != 0 {
            listens.insert((id, channel));
            hears.insert((id, channel));
        }
    }

    let shown: Vec<Value> = channels
        .iter()
        .map(|c| {
            let id: i64 = c.get("id");
            let on: HashSet<i64> = conns.iter().filter(|x| hears.contains(&(x.user_id, id)) && listens.contains(&(x.user_id, id))).map(|x| x.user_id).collect();
            json!({"id": id, "name": c.get::<String, _>("name"), "colour": c.get::<String, _>("colour"), "mode": c.get::<String, _>("mode"),
                   "talking": arbiter.talkers(id).into_iter().map(|t| t.1).collect::<Vec<_>>(), "listening": on.len(),
                   "waiting": arbiter.waiting(id), "muted": muted_channels.contains(&id)})
        })
        .collect();

    let mut connected: Vec<(String, i64, Value)> = conns
        .iter()
        .map(|x| {
            let (loss, jitter) = watchdog.phone(x.device_id);
            let talking: Vec<&String> = leases.iter().filter(|(_, l)| l.device_id == x.device_id).filter_map(|(c, _)| names.get(c)).collect();
            let listening: Vec<&String> = listens.iter().filter(|(u, c)| *u == x.user_id && hears.contains(&(*u, *c))).filter_map(|(_, c)| names.get(c)).collect();
            let panel = crate::panels::is_panel(x.user_id);
            let phone = if panel { "Caption panel".to_owned() } else { phones.get(&x.device_id).cloned().unwrap_or_default() };
            let row = json!({
                "user_id": x.user_id, "device_id": x.device_id, "user": x.name, "role": roles.get(&x.user_id).cloned().unwrap_or_default(), "panel": panel,
                "priority": priority.get(&x.user_id), "phone": phone,
                "where": if x.remote() { "Remote" } else { "Local" }, "talking": talking, "listening": listening,
                "loss_pct": loss, "loss_level": level(&t, loss, "loss_warn_pct", "loss_error_pct"),
                "jitter_ms": jitter, "jitter_level": level(&t, jitter, "jitter_warn_ms", "jitter_error_ms"),
                "muted": muted_all || muted_users.contains(&x.user_id), "user_muted": muted_users.contains(&x.user_id)});
            (x.name.to_lowercase(), x.device_id, row)
        })
        .collect();
    connected.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));

    Ok(json!({"label": label, "connected_count": conns.len(), "muted_all": muted_all, "channels": shown,
              "connected": connected.into_iter().map(|c| c.2).collect::<Vec<_>>(), "note": "Mutes are live state: they clear when Relay restarts."}))
}

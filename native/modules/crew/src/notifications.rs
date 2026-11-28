//! Crew notifications that buzz until read (`notifications.py`, #228): who one reaches, how it is stored and what each person has confirmed. Sending the
//! push itself (the signed web push to a phone) is not here yet; a notification is stored and its recipients wait.

use relay_core::caps::{LinkTrack, PCO};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use crate::plan::{active_members, holds};
use crate::store::{self, Invalid, Result};

/// Seconds after sending that each push is made; the last is at two minutes.
pub const SCHEDULE_S: [i64; 7] = [0, 5, 10, 20, 40, 70, 120];
pub const MESSAGE_MAX: usize = 140;
pub const MAX_RECIPIENTS: usize = 100;
pub const KEEP_DAYS: i64 = 30;
pub const RECENT: i64 = 10;

pub fn clean_message(raw: &Value) -> Result<String> {
    let Some(text) = raw.as_str() else { return Err(Invalid::new("Write the notification as text.")) };
    if text.chars().any(|c| ((c as u32) < 32 && c != '\n') || c as u32 == 127) {
        return Err(Invalid::new("Write the notification as text."));
    }
    let text = relay_core::text::squeeze(text);
    if text.is_empty() {
        return Err(Invalid::new("Write what the notification says."));
    }
    if text.chars().count() > MESSAGE_MAX {
        return Err(Invalid::new(&format!("A notification is at most {MESSAGE_MAX} characters.")));
    }
    Ok(text)
}

fn member_row(m: &Value) -> Value {
    json!({"person": m["person"], "name": m["name"]})
}

/// Today's plan people by Planning Center team name: `[{"person", "name"}]`, declined answers left out.
pub fn serving(tracks: &[LinkTrack], time_id: Option<&str>) -> std::collections::BTreeMap<String, Vec<Value>> {
    let mut out: std::collections::BTreeMap<String, Vec<Value>> = std::collections::BTreeMap::new();
    for m in active_members(tracks, time_id) {
        let rows = out.entry(m["team"].as_str().unwrap_or("").to_owned()).or_default();
        let row = member_row(m);
        if !rows.contains(&row) {
            rows.push(row);
        }
    }
    out
}

/// The people on today's plan who are on one saved team or position.
pub fn serving_for(tracks: &[LinkTrack], reference: &str, name: &str, time_id: Option<&str>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for m in active_members(tracks, time_id) {
        let row = member_row(m);
        if holds(m, reference, name) && !out.contains(&row) {
            out.push(row);
        }
    }
    out
}

/// What the admin page offers: crew accounts, and the teams serving today with how many have accounts.
pub async fn targets(pool: &SqlitePool, tracks: &[LinkTrack], current: &store::Namer) -> Result<Value> {
    let linked: std::collections::BTreeSet<String> =
        sqlx::query_scalar("select external_id from person_links where provider = ?").bind(PCO).fetch_all(pool).await?.into_iter().collect();
    let subs: std::collections::BTreeSet<i64> = sqlx::query_scalar("select distinct user_id from crew_push_subs").fetch_all(pool).await?.into_iter().collect();
    let accounts: Vec<Value> = store::people_list(pool, current)
        .await?
        .into_iter()
        .filter(|p| p["disabled"] == false)
        .map(|p| json!({"id": p["id"], "name": p["name"], "role": p["crew_role"], "phone": subs.contains(&p["id"].as_i64().unwrap_or(0))}))
        .collect();
    let teams: Vec<Value> = serving(tracks, None)
        .into_iter()
        .map(|(name, rows)| json!({"name": name, "people": rows.len(), "reachable": rows.iter().filter(|r| linked.contains(r["person"].as_str().unwrap_or(""))).count()}))
        .collect();
    Ok(json!({"people": accounts, "teams": teams}))
}

/// The accounts to notify, and the names of Planning Center people with no matched account.
pub async fn resolve(pool: &SqlitePool, user_ids: &Value, teams: &Value, tracks: &[LinkTrack], time_id: Option<&str>) -> Result<(Vec<i64>, Vec<String>)> {
    let mut want: Vec<i64> = Vec::new();
    for u in user_ids.as_array().into_iter().flatten().filter(|u| !u.is_boolean()).filter_map(Value::as_i64) {
        if !want.contains(&u) {
            want.push(u);
        }
    }
    let mut unmatched: Vec<String> = Vec::new();
    if let Some(list) = teams.as_array().filter(|t| !t.is_empty()) {
        let linked: std::collections::BTreeMap<String, i64> =
            sqlx::query("select external_id, user_id from person_links where provider = ?").bind(PCO).fetch_all(pool).await?.iter().map(|r| (r.get("external_id"), r.get("user_id"))).collect();
        for t in list {
            let (reference, name) = match t {
                Value::Object(_) => (t["ref"].as_str().unwrap_or(""), &t["name"]),
                other => ("", other),
            };
            let Some(name) = name.as_str() else { continue };
            for row in serving_for(tracks, reference, name, time_id) {
                match linked.get(row["person"].as_str().unwrap_or("")) {
                    None => {
                        let n = row["name"].as_str().unwrap_or("").to_owned();
                        if !unmatched.contains(&n) {
                            unmatched.push(n);
                        }
                    }
                    Some(uid) if !want.contains(uid) => want.push(*uid),
                    Some(_) => {}
                }
            }
        }
    }
    let live: std::collections::BTreeSet<i64> = sqlx::query_scalar("select id from users where disabled = 0").fetch_all(pool).await?.into_iter().collect();
    Ok((want.into_iter().filter(|u| live.contains(u)).collect(), unmatched))
}

/// Store a notification and one recipient row (with its own confirm token) per person. Returns its id.
pub async fn create(pool: &SqlitePool, message: &Value, sender_id: Option<i64>, user_ids: &[i64], now: f64) -> Result<i64> {
    let text = clean_message(message)?;
    if user_ids.is_empty() {
        return Err(Invalid::new("Choose who to notify."));
    }
    if user_ids.len() > MAX_RECIPIENTS {
        return Err(Invalid::new(&format!("A notification goes to at most {MAX_RECIPIENTS} people.")));
    }
    let mut tx = pool.begin().await?;
    sqlx::query("delete from crew_notifications where created_at < strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch')").bind(now - (KEEP_DAYS * 86400) as f64).execute(&mut *tx).await?;
    let id: i64 = sqlx::query_scalar("insert into crew_notifications (message, sent_by, created_at) values (?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch')) returning id")
        .bind(&text)
        .bind(sender_id.filter(|s| *s > 0))
        .bind(now)
        .fetch_one(&mut *tx)
        .await?;
    for u in user_ids {
        sqlx::query("insert into crew_notification_recipients (notification_id, user_id, token) values (?, ?, lower(hex(randomblob(24))))").bind(id).bind(u).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(id)
}

/// A person's own confirm link's notification: `{notification_id, user_id, confirmed_at, message, sender, sent_ts}`.
pub async fn by_token(pool: &SqlitePool, token: &str) -> Result<Option<Value>> {
    if !(20..=60).contains(&token.len()) {
        return Ok(None);
    }
    let row = sqlx::query(
        "select r.notification_id, r.user_id, r.confirmed_at, p.message, cast(strftime('%s', p.created_at) as integer) as sent_ts, u.name as sender \
         from crew_notification_recipients r join crew_notifications p on p.id = r.notification_id left join users u on u.id = p.sent_by where r.token = ?",
    )
    .bind(token)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| {
        json!({"notification_id": r.get::<i64, _>("notification_id"), "user_id": r.get::<i64, _>("user_id"), "confirmed_at": r.get::<Option<String>, _>("confirmed_at"),
               "message": r.get::<String, _>("message"), "sender": r.get::<Option<String>, _>("sender"), "sent_ts": r.get::<i64, _>("sent_ts")})
    }))
}

/// Confirm on a person's own link; the push stops for them. A second confirm changes nothing.
pub async fn confirm(pool: &SqlitePool, token: &str) -> Result<Option<Value>> {
    let Some(mut row) = by_token(pool, token).await? else { return Ok(None) };
    if row["confirmed_at"].is_null() {
        sqlx::query("update crew_notification_recipients set confirmed_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') where notification_id = ? and user_id = ? and confirmed_at is null")
            .bind(row["notification_id"].as_i64())
            .bind(row["user_id"].as_i64())
            .execute(pool)
            .await?;
        row["confirmed_at"] = json!("now");
    }
    Ok(Some(row))
}

/// The last notifications with each person's state: confirmed, waiting, or no phone. Tokens are never included.
pub async fn recent(pool: &SqlitePool, now: f64) -> Result<Vec<Value>> {
    let notes = sqlx::query(
        "select p.id, p.message, cast(strftime('%s', p.created_at) as integer) as sent, u.name as sender from crew_notifications p left join users u on u.id = p.sent_by order by p.id desc limit ?",
    )
    .bind(RECENT)
    .fetch_all(pool)
    .await?;
    let mut out = Vec::new();
    for p in &notes {
        let id: i64 = p.get("id");
        let rec = sqlx::query(
            "select r.user_id, u.name, r.confirmed_at, (select count(*) from crew_push_subs s where s.user_id = r.user_id) as phones from crew_notification_recipients r \
             join users u on u.id = r.user_id where r.notification_id = ? order by lower(u.name)",
        )
        .bind(id)
        .fetch_all(pool)
        .await?;
        let who: Vec<Value> = rec
            .iter()
            .map(|r| {
                let state = if r.get::<Option<String>, _>("confirmed_at").is_some() {
                    "confirmed"
                } else if r.get::<i64, _>("phones") == 0 {
                    "no_phone"
                } else {
                    "waiting"
                };
                json!({"id": r.get::<i64, _>("user_id"), "name": r.get::<String, _>("name"), "state": state})
            })
            .collect();
        let waiting = who.iter().filter(|w| w["state"] == "waiting").count();
        let sent: i64 = p.get("sent");
        out.push(json!({"id": id, "message": p.get::<String, _>("message"), "sender": p.get::<Option<String>, _>("sender").unwrap_or_default(), "sent_ts": sent,
                        "buzzing": waiting > 0 && now < (sent + SCHEDULE_S[SCHEDULE_S.len() - 1] + 1) as f64, "people": who}));
    }
    Ok(out)
}

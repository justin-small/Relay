//! Crew notifications that buzz until read (`notifications.py`, #228): who one reaches, how it is stored and what each person has confirmed. Sending the
//! push itself (the signed web push to a phone) is not here yet; a notification is stored and its recipients wait.

use std::sync::Arc;

use relay_core::caps::{LinkTrack, Secrets, PCO};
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
    let apps = app_phones(pool).await?;
    let accounts: Vec<Value> = store::people_list(pool, current)
        .await?
        .into_iter()
        .filter(|p| p["disabled"] == false)
        .map(|p| {
            let id = p["id"].as_i64().unwrap_or(0);
            json!({"id": p["id"], "name": p["name"], "role": p["crew_role"], "phone": subs.contains(&id) || apps.contains(&id), "app": apps.contains(&id)})
        })
        .collect();
    let teams: Vec<Value> = serving(tracks, None)
        .into_iter()
        .map(|(name, rows)| json!({"name": name, "people": rows.len(), "reachable": rows.iter().filter(|r| linked.contains(r["person"].as_str().unwrap_or(""))).count()}))
        .collect();
    Ok(json!({"people": accounts, "teams": teams}))
}

/// An app phone counts for this long after the app last asked Relay for its notifications.
const APP_SEEN_DAYS: i64 = 30;

/// The people whose Relay Crew app has been heard from lately: it fetches notifications itself, with no push subscription.
async fn app_phones(pool: &SqlitePool) -> Result<std::collections::BTreeSet<i64>> {
    let rows: Vec<i64> = sqlx::query_scalar(
        "select distinct p.user_id from crew_app_phones p join devices d on d.id = p.device_id where d.last_seen > strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?)",
    )
    .bind(format!("-{APP_SEEN_DAYS} days"))
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().collect())
}

/// The account numbers for what a caller of the command list chose (numbers, numbers as text, or names, #324), and the named teams with nobody
/// serving. A person Relay does not know is refused, so no one is believed told who was not.
pub async fn chosen(pool: &SqlitePool, users: &Value, teams: &Value, tracks: &[LinkTrack]) -> Result<(Value, Vec<String>)> {
    let accounts: Vec<(i64, String, String)> = sqlx::query("select id, name, username from users where disabled = 0")
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| (r.get("id"), r.get("name"), r.get("username")))
        .collect();
    let mut ids: Vec<i64> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    for u in users.as_array().into_iter().flatten() {
        if let Some(id) = u.as_i64() {
            ids.push(id);
            continue;
        }
        let Some(text) = u.as_str() else { continue };
        if let Some(a) = text.trim().parse::<i64>().ok().and_then(|n| accounts.iter().find(|a| a.0 == n)) {
            ids.push(a.0);
            continue;
        }
        let named: Vec<i64> = accounts.iter().filter(|a| relay_core::text::same_name(&a.1, text) || relay_core::text::same_name(&a.2, text)).map(|a| a.0).collect();
        match named.as_slice() {
            [one] => ids.push(*one),
            _ => unknown.push(text.to_owned()),
        }
    }
    let list = |names: &[String]| names.join(", ").chars().take(200).collect::<String>();
    if !unknown.is_empty() {
        return Err(Invalid::new(&format!("Nothing was sent. No single account is called: {}.", list(&unknown))));
    }
    let mut empty: Vec<String> = Vec::new();
    let mut served = false;
    for t in teams.as_array().into_iter().flatten() {
        let (reference, name) = match t {
            Value::Object(_) => (t["ref"].as_str().unwrap_or(""), &t["name"]),
            other => ("", other),
        };
        let Some(name) = name.as_str() else { continue };
        if serving_for(tracks, reference, name, None).is_empty() {
            empty.push(name.chars().take(80).collect());
        } else {
            served = true;
        }
    }
    if ids.is_empty() && !served && !empty.is_empty() {
        return Err(Invalid::new(&format!("Nothing was sent. Nobody is serving in: {}.", list(&empty))));
    }
    Ok((json!(ids), empty))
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
    let mut tx = relay_core::db::write(pool).await?;
    let id = create_in(&mut tx, message, sender_id, user_ids, now).await?;
    tx.commit().await?;
    Ok(id)
}

/// [`create`] inside the caller's transaction.
pub async fn create_in(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>, message: &Value, sender_id: Option<i64>, user_ids: &[i64], now: f64) -> Result<i64> {
    let text = clean_message(message)?;
    if user_ids.is_empty() {
        return Err(Invalid::new("Choose who to notify."));
    }
    if user_ids.len() > MAX_RECIPIENTS {
        return Err(Invalid::new(&format!("A notification goes to at most {MAX_RECIPIENTS} people.")));
    }
    sqlx::query("delete from crew_notifications where created_at < strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch')").bind(now - (KEEP_DAYS * 86400) as f64).execute(&mut **tx).await?;
    let id: i64 = sqlx::query_scalar("insert into crew_notifications (message, sent_by, created_at) values (?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch')) returning id")
        .bind(&text)
        .bind(sender_id.filter(|s| *s > 0))
        .bind(now)
        .fetch_one(&mut **tx)
        .await?;
    for u in user_ids {
        sqlx::query("insert into crew_notification_recipients (notification_id, user_id, token) values (?, ?, lower(hex(randomblob(24))))").bind(id).bind(u).execute(&mut **tx).await?;
    }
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

/// How long an unconfirmed notification is still put in front of its person by the phone app.
pub const WAITING_S: i64 = 12 * 3600;

/// One person's unconfirmed notifications of the last [`WAITING_S`] seconds, newest first, each with their own confirm token.
pub async fn waiting_for(pool: &SqlitePool, user_id: i64, now: f64) -> Result<Vec<Value>> {
    let rows = sqlx::query(
        "select r.token, p.message, cast(strftime('%s', p.created_at) as integer) as sent_ts, u.name as sender from crew_notification_recipients r \
         join crew_notifications p on p.id = r.notification_id left join users u on u.id = p.sent_by \
         where r.user_id = ? and r.confirmed_at is null and p.created_at > strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch') order by p.id desc limit ?",
    )
    .bind(user_id)
    .bind(now - WAITING_S as f64)
    .bind(RECENT)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| json!({"token": r.get::<String, _>("token"), "message": r.get::<String, _>("message"), "sender": r.get::<Option<String>, _>("sender"), "sent_ts": r.get::<i64, _>("sent_ts")}))
        .collect())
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

/// The last notifications with each person's state: confirmed, waiting, not delivered (pushes were tried and none was accepted) or no phone. A person
/// with the app is never "not delivered": the app fetches it. Tokens are never included.
pub async fn recent(pool: &SqlitePool, now: f64) -> Result<Vec<Value>> {
    let notes = sqlx::query(
        "select p.id, p.message, cast(strftime('%s', p.created_at) as integer) as sent, u.name as sender from crew_notifications p left join users u on u.id = p.sent_by order by p.id desc limit ?",
    )
    .bind(RECENT)
    .fetch_all(pool)
    .await?;
    let apps = app_phones(pool).await?;
    let mut out = Vec::new();
    for p in &notes {
        let id: i64 = p.get("id");
        let rec = sqlx::query(
            "select r.user_id, u.name, r.confirmed_at, r.pushes, r.delivered, (select count(*) from crew_push_subs s where s.user_id = r.user_id) as phones from crew_notification_recipients r \
             join users u on u.id = r.user_id where r.notification_id = ? order by lower(u.name)",
        )
        .bind(id)
        .fetch_all(pool)
        .await?;
        let who: Vec<Value> = rec
            .iter()
            .map(|r| {
                let app = apps.contains(&r.get::<i64, _>("user_id"));
                let (phones, delivered) = (r.get::<i64, _>("phones"), r.get::<i64, _>("delivered"));
                let state = if r.get::<Option<String>, _>("confirmed_at").is_some() {
                    "confirmed"
                } else if phones == 0 && !app {
                    "no_phone"
                } else if !app && delivered == 0 && r.get::<i64, _>("pushes") > 0 {
                    "not_delivered"
                } else {
                    "waiting"
                };
                json!({"id": r.get::<i64, _>("user_id"), "name": r.get::<String, _>("name"), "state": state, "delivered": delivered})
            })
            .collect();
        let sent: i64 = p.get("sent");
        let going = now < (sent + SCHEDULE_S[SCHEDULE_S.len() - 1] + 1) as f64;
        let has = |state: &str| who.iter().any(|w| w["state"] == state);
        out.push(json!({"id": id, "message": p.get::<String, _>("message"), "sender": p.get::<Option<String>, _>("sender").unwrap_or_default(), "sent_ts": sent,
                        "buzzing": going && has("waiting"), "open": going && (has("waiting") || has("not_delivered")), "people": who}));
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------------------- keys and subscriptions
pub const VAPID_PURPOSE: &str = "crew:vapid-key";

/// The key that signs pushes. relay.db keeps it sealed with the machine key; one stored plain is sealed on first read, and one this computer can no longer
/// open is replaced (phones subscribe again).
pub async fn vapid_key(pool: &SqlitePool, secrets: Option<&dyn Secrets>) -> Result<Arc<crate::webpush::VapidKey>> {
    use crate::webpush::{b64e, VapidKey};
    let unavailable = || Invalid::with(503, "Relay cannot keep the notification key on this computer.");
    let stored: Option<String> = sqlx::query_scalar("select private_pem from crew_vapid where id = 1").fetch_optional(pool).await?;
    if let Some(stored) = stored {
        let plain = match secrets {
            Some(s) => s.unseal(&stored, VAPID_PURPOSE),
            None => Some(stored.clone()).filter(|v| !v.starts_with("enc:")),
        };
        if let Some(key) = plain.as_deref().and_then(VapidKey::from_pem) {
            if let Some(s) = secrets.filter(|s| !s.is_sealed(&stored)) {
                if let Some(sealed) = s.seal(&key.to_pem(), VAPID_PURPOSE) {
                    sqlx::query("update crew_vapid set private_pem = ? where id = 1").bind(sealed).execute(pool).await?;
                }
            }
            return Ok(Arc::new(key));
        }
        sqlx::query("delete from crew_vapid where id = 1").execute(pool).await?;
        // Every subscription was made for that key: a push service refuses them now. Phones subscribe again when their page is next opened.
        sqlx::query("delete from crew_push_subs").execute(pool).await?;
    }
    let key = VapidKey::generate().ok_or_else(unavailable)?;
    let sealed = match secrets {
        Some(s) => s.seal(&key.to_pem(), VAPID_PURPOSE).ok_or_else(unavailable)?,
        None => return Err(unavailable()),
    };
    sqlx::query("insert into crew_vapid (id, private_pem, public_key) values (1, ?, ?) on conflict do nothing").bind(sealed).bind(b64e(&key.public_bytes())).execute(pool).await?;
    // Two first uses at once: the stored one wins, so both read the same key.
    let again: String = sqlx::query_scalar("select private_pem from crew_vapid where id = 1").fetch_one(pool).await?;
    let plain = secrets.and_then(|s| s.unseal(&again, VAPID_PURPOSE));
    plain.as_deref().and_then(VapidKey::from_pem).map(Arc::new).ok_or_else(unavailable)
}

pub async fn public_key(pool: &SqlitePool, secrets: Option<&dyn Secrets>) -> Result<String> {
    Ok(crate::webpush::b64e(&vapid_key(pool, secrets).await?.public_bytes()))
}

/// Keep a browser's push subscription. It is a part of a core device: the user's device with the same `user_agent` when it has no push part yet, else a
/// new one. A browser that subscribes again keeps its device.
pub async fn subscribe(pool: &SqlitePool, user_id: i64, sub: &Value, user_agent: &str) -> Result<()> {
    if !crate::webpush::allowed(&sub["endpoint"]) {
        return Err(Invalid::new("This browser's push service is not supported."));
    }
    let keys = &sub["keys"];
    let (p256, auth) = (keys["p256dh"].as_str().unwrap_or(""), keys["auth"].as_str().unwrap_or(""));
    if crate::webpush::b64d(p256).is_none_or(|k| k.len() != 65) || crate::webpush::b64d(auth).is_none_or(|k| k.len() < 16) {
        return Err(Invalid::new("The subscription's keys are not valid."));
    }
    let endpoint = sub["endpoint"].as_str().unwrap_or("");
    let count: i64 = sqlx::query_scalar("select count(*) from crew_push_subs where user_id = ?").bind(user_id).fetch_one(pool).await?;
    let again: Option<i64> = sqlx::query_scalar("select 1 from crew_push_subs where endpoint = ? and user_id = ?").bind(endpoint).bind(user_id).fetch_optional(pool).await?;
    if count >= 10 && again.is_none() {
        sqlx::query("delete from crew_push_subs where id = (select min(id) from crew_push_subs where user_id = ?)").bind(user_id).execute(pool).await?;
    }
    let mut tx = relay_core::db::write(pool).await?;
    let held = sqlx::query("select user_id, device_id from crew_push_subs where endpoint = ?").bind(endpoint).fetch_optional(&mut *tx).await?;
    let own = held.and_then(|h| (h.get::<i64, _>("user_id") == user_id).then(|| h.get::<Option<i64>, _>("device_id")).flatten());
    let core = match own {
        Some(core) => core,
        None => crate::devices::for_part(&mut tx, user_id, crate::devices::Part::Push, if user_agent.is_empty() { "Browser alerts" } else { "" }, user_agent).await?,
    };
    sqlx::query(
        "insert into crew_push_subs (user_id, endpoint, p256dh, auth, created_at, device_id) values (?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), ?) \
         on conflict (endpoint) do update set user_id = excluded.user_id, p256dh = excluded.p256dh, auth = excluded.auth, device_id = excluded.device_id",
    )
    .bind(user_id)
    .bind(endpoint)
    .bind(p256)
    .bind(auth)
    .bind(core)
    .execute(&mut *tx)
    .await?;
    sqlx::query("update devices set last_seen = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') where id = ?").bind(core).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn unsubscribe(pool: &SqlitePool, user_id: i64, endpoint: &Value) -> Result<()> {
    if let Some(e) = endpoint.as_str() {
        sqlx::query("delete from crew_push_subs where user_id = ? and endpoint = ?").bind(user_id).bind(e).execute(pool).await?;
    }
    Ok(())
}

pub async fn subscribed(pool: &SqlitePool, user_id: i64) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, i64>("select 1 from crew_push_subs where user_id = ? limit 1").bind(user_id).fetch_optional(pool).await?.is_some())
}

// ---------------------------------------------------------------------------------------------------------------- pushing
/// Push `payload` to every phone this person enabled. `true` when at least one accepted it. A phone the push service says is gone is forgotten.
pub async fn push_user(pool: &SqlitePool, key: &Arc<crate::webpush::VapidKey>, sender: &crate::webpush::Sender, user_id: i64, payload: &Value, now: u64) -> bool {
    use crate::webpush::{send, Outcome};
    let Ok(subs) = sqlx::query("select id, endpoint, p256dh, auth from crew_push_subs where user_id = ?").bind(user_id).fetch_all(pool).await else { return false };
    // A person's phones together: one that does not answer must not hold up the others.
    let mut jobs = tokio::task::JoinSet::new();
    for s in &subs {
        let (key, sender, payload) = (Arc::clone(key), Arc::clone(sender), payload.clone());
        let (id, endpoint, p256, auth): (i64, String, String, String) = (s.get("id"), s.get("endpoint"), s.get("p256dh"), s.get("auth"));
        jobs.spawn(async move { (id, send(&key, &endpoint, &p256, &auth, &payload, &sender, now).await) });
    }
    let mut sent = false;
    while let Some(done) = jobs.join_next().await {
        let Ok((id, outcome)) = done else { continue };
        match outcome {
            Outcome::Sent => sent = true,
            Outcome::Gone => {
                let _ = sqlx::query("delete from crew_push_subs where id = ?").bind(id).execute(pool).await;
            }
            Outcome::Failed(why) => tracing::info!("crew: a push was not delivered ({why})"),
        }
    }
    sent
}

/// Fire every push that is due: each person not yet confirmed gets the next push of the schedule, up to two minutes after sending. Returns how many people
/// were pushed.
pub async fn tick(pool: &SqlitePool, key: &Arc<crate::webpush::VapidKey>, sender: &crate::webpush::Sender, now: f64) -> Result<usize> {
    let rows = sqlx::query(
        "select r.notification_id, r.user_id, r.token, r.pushes, p.message, cast(strftime('%s', p.created_at) as integer) as at, \
         (select count(*) from crew_push_subs s where s.user_id = r.user_id) as phones from crew_notification_recipients r \
         join crew_notifications p on p.id = r.notification_id where r.confirmed_at is null and r.pushes >= 0 and r.pushes < ? and p.created_at > strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch')",
    )
    .bind(SCHEDULE_S.len() as i64)
    .bind(now - (SCHEDULE_S[SCHEDULE_S.len() - 1] + 60) as f64)
    .fetch_all(pool)
    .await?;
    let due: Vec<_> = rows.iter().filter(|r| r.get::<i64, _>("at") + SCHEDULE_S[r.get::<i64, _>("pushes") as usize] <= now as i64).collect();
    let mut jobs = tokio::task::JoinSet::new();
    for r in &due {
        let (pool, key, sender) = (pool.clone(), Arc::clone(key), Arc::clone(sender));
        let (uid, nid) = (r.get::<i64, _>("user_id"), r.get::<i64, _>("notification_id"));
        let payload = serde_json::json!({"title": "Notification", "body": r.get::<String, _>("message"), "url": format!("/crew/notification/{}", r.get::<String, _>("token")), "tag": format!("notification-{nid}")});
        let first_to_a_phone = r.get::<i64, _>("pushes") == 0 && r.get::<i64, _>("phones") > 0;
        jobs.spawn(async move {
            let ok = push_user(&pool, &key, &sender, uid, &payload, now as u64).await;
            (nid, uid, ok, first_to_a_phone)
        });
    }
    let mut failed = std::collections::BTreeMap::<i64, u32>::new();
    while let Some(done) = jobs.join_next().await {
        let Ok((nid, uid, ok, first)) = done else { continue };
        if first && !ok {
            *failed.entry(nid).or_default() += 1;
        }
        sqlx::query("update crew_notification_recipients set pushes = pushes + 1, delivered = delivered + ? where notification_id = ? and user_id = ?").bind(i64::from(ok)).bind(nid).bind(uid).execute(pool).await?;
    }
    // Once per notification (its first push), so an internet outage does not fill the log.
    for (nid, people) in failed {
        tracing::warn!("crew: notification {nid} did not reach the phones of {people} people; is this computer online?");
    }
    Ok(due.len())
}

/// The kind of device part paging holds (`notifications.PART`).
pub const PART: &str = "crew_push";

/// What paging holds for a core device, for the phones list.
pub async fn describe_core(pool: &SqlitePool, core_id: i64) -> Result<Vec<String>> {
    let n: i64 = sqlx::query_scalar("select count(*) from crew_push_subs where device_id = ?").bind(core_id).fetch_one(pool).await?;
    Ok(if n > 0 { vec!["Crew notifications on this browser".to_owned()] } else { Vec::new() })
}

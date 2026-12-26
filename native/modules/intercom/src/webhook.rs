//! LiveKit's signed webhook (`webhook.py`, #238): who joined and left which room, written to the intercom's connection log.
//!
//! livekit-server POSTs each event with an `Authorization` header holding a JWT signed with the API secret, whose `sha256` claim is the base64 SHA-256
//! of the body. Nothing is believed until both check out, so a phone on the LAN that finds this URL cannot write to the log. Only ids are kept.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::{jwt, livekit, store};

pub const PATH: &str = "/intercom/livekit-webhook";
pub const MAX_BODY: usize = 64 * 1024;
pub const LEEWAY_S: i64 = 60;
const KINDS: [&str; 6] = ["room_started", "room_finished", "participant_joined", "participant_left", "track_published", "track_unpublished"];

/// An event worth logging.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub kind: &'static str,
    pub channel: i64,
    pub user: Option<i64>,
    pub device: Option<i64>,
    pub detail: Value,
}

/// Whether `authorization` is a token signed with `secret` for `key` that vouches for exactly this body.
pub fn verify(authorization: &str, body: &[u8], key: &str, secret: &str, now: i64) -> bool {
    let mut token = authorization.trim();
    if token.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("bearer ")) {
        token = token[7..].trim();
    }
    let Some(claims) = jwt::claims(token, key, secret) else { return false };
    let digest = STANDARD.encode(ring::digest::digest(&ring::digest::SHA256, body));
    jwt::in_time(&claims, now, LEEWAY_S) && claims["sha256"].as_str().is_some_and(|c| c.trim_end_matches('=') == digest.trim_end_matches('='))
}

fn channel_of(room: &str) -> Option<i64> {
    let digits = room.strip_prefix("ch-")?;
    ((1..=9).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())).then(|| digits.parse().ok()).flatten()
}

/// The event worth logging, or `None` for one to ignore (the rooms are all `ch-<channel id>`).
pub fn parse(body: &[u8]) -> Option<Event> {
    let data: Value = serde_json::from_slice(body).ok()?;
    let kind = KINDS.into_iter().find(|k| data["event"] == *k)?;
    let room = data["room"]["name"].as_str()?;
    let channel = channel_of(room)?;
    let who = data["participant"]["identity"].as_str().and_then(livekit::who);
    let mut detail = json!({"room": room});
    let source = &data["track"]["source"];
    if source == "MICROPHONE" || source == "microphone" || *source == json!(2) {
        detail["source"] = json!("microphone");
    }
    Some(Event { kind, channel, user: who.map(|w| w.0), device: who.map(|w| w.1), detail })
}

async fn known(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>, query: &'static str, id: Option<i64>) -> store::Result<Option<i64>> {
    let Some(id) = id else { return Ok(None) };
    Ok(sqlx::query_scalar(query).bind(id).fetch_optional(&mut **tx).await?)
}

/// Write one parsed event. Ids that no longer exist (a deleted channel, user or phone) are left out, not refused.
pub async fn record(pool: &SqlitePool, event: &Event) -> store::Result<()> {
    let mut tx = relay_core::db::write(pool).await?;
    let channel = known(&mut tx, "select id from intercom_channels where id = ?", Some(event.channel)).await?;
    let user = known(&mut tx, "select id from users where id = ?", event.user).await?;
    let device = known(&mut tx, "select id from intercom_devices where id = ?", event.device).await?;
    store::log_event(&mut tx, event.kind, user, device, channel, None, &event.detail).await?;
    tx.commit().await?;
    Ok(())
}

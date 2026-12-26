//! Devices running the Relay Signage app (#1143, #1144): a phone, tablet or TV that shows whichever screen Relay gives it.
//!
//! A device makes a secret key once and sends it with every hello. While Relay does not know the key, the device is told a short code to
//! show; an admin enters that code on the Signage page and picks a screen. From then on the hello answers with the screen's address, so
//! giving a device another screen needs nobody at the TV. Relay keeps the key's SHA-256, never the key.
//!
//! The key only says which screen a device shows. Screens themselves are public by address, so it protects nothing else.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rand::Rng;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::Row;

use crate::media::hex;
use crate::store::{epoch_secs, gone, invalid, now_iso, row_json, Error, Result, Store, NAME_MAX};

/// Devices showing a code at once. Anyone on the network can ask for one, so there is an end to it.
pub const WAITING_MAX: usize = 100;
/// A device that has said nothing for this long is no longer showing its code.
pub const WAITING_S: i64 = 60;
const CODE_LEN: usize = 6;
/// No I, O, 0 or 1: the code is read off a TV across a room.
const CODE_CHARS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const DETAIL_MAX: usize = 60;

/// What a device says about itself, cut to size.
#[derive(Clone)]
struct About {
    name: String,
    model: String,
    platform: String,
    version: String,
}

fn said(raw: &Value, key: &str, max: usize) -> String {
    let words = raw.get(key).and_then(Value::as_str).unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    words.chars().filter(|c| !c.is_control()).take(max).collect()
}

impl About {
    fn read(raw: &Value) -> Self {
        let name = said(raw, "name", NAME_MAX);
        Self {
            name: if name.is_empty() { "Display".to_owned() } else { name },
            model: said(raw, "model", DETAIL_MAX),
            platform: said(raw, "platform", DETAIL_MAX),
            version: said(raw, "version", DETAIL_MAX),
        }
    }
}

struct Waiting {
    code: String,
    about: About,
    seen: i64,
}

#[derive(Default)]
struct Memory {
    /// Devices showing a code, by the hash of their key.
    waiting: HashMap<String, Waiting>,
    /// When each added device last said hello, by its id.
    seen: HashMap<i64, i64>,
}

#[derive(Default)]
pub struct Devices(Mutex<Memory>);

impl Devices {
    fn lock(&self) -> MutexGuard<'_, Memory> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The code an unknown device shows: the same one for as long as it keeps saying hello. `None` when too many are waiting.
    fn wait(&self, hash: &str, about: About, now: i64) -> Option<String> {
        let mut m = self.lock();
        m.waiting.retain(|_, w| now - w.seen <= WAITING_S);
        if let Some(w) = m.waiting.get_mut(hash) {
            w.seen = now;
            w.about = about;
            return Some(w.code.clone());
        }
        if m.waiting.len() >= WAITING_MAX {
            return None;
        }
        let mut code = new_code();
        while m.waiting.values().any(|w| w.code == code) {
            code = new_code();
        }
        m.waiting.insert(hash.to_owned(), Waiting { code: code.clone(), about, seen: now });
        Some(code)
    }

    fn showing(&self, code: &str, now: i64) -> Option<(String, About)> {
        self.lock().waiting.iter().find(|(_, w)| w.code == code && now - w.seen <= WAITING_S).map(|(h, w)| (h.clone(), w.about.clone()))
    }
}

fn new_code() -> String {
    let mut rng = rand::thread_rng();
    (0..CODE_LEN).filter_map(|_| CODE_CHARS.get(rng.gen_range(0..CODE_CHARS.len())).map(|c| char::from(*c))).collect()
}

/// A code as someone types it: any case, with the space or dash the TV shows it with.
pub fn read_code(typed: &str) -> Option<String> {
    let code: String = typed.chars().filter(|c| !c.is_whitespace() && *c != '-').map(|c| c.to_ascii_uppercase()).take(CODE_LEN + 1).collect();
    (code.len() == CODE_LEN && code.bytes().all(|b| CODE_CHARS.contains(&b))).then_some(code)
}

/// The hash a device's key is kept as, for a key of the shape the app makes (32 to 64 hex digits).
fn key_hash(key: &str) -> Option<String> {
    let shaped = (32..=64).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_hexdigit());
    shaped.then(|| hex(&Sha256::digest(key.to_ascii_lowercase().as_bytes())))
}

fn number(raw: &Value, key: &str) -> Option<i64> {
    raw.get(key).and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())))
}

impl Store {
    /// A device said hello: the screen it shows, or the code to put up until someone gives it one. `viewer_port` is where the app finds
    /// the rest of Relay when it was given an address by hand and is used as a live display.
    pub async fn device_hello(&self, raw: &Value) -> Result<Value> {
        let Some(hash) = raw.get("key").and_then(Value::as_str).and_then(key_hash) else { return invalid("That is not a device key.") };
        let about = About::read(raw);
        let now = epoch_secs();
        let row = sqlx::query("select d.id, d.name, d.model, d.platform, d.app_version, s.slug from signage_devices d left join signage_screens s on s.id = d.screen_id where d.key_hash = ?")
            .bind(&hash)
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else {
            let Some(code) = self.devices.wait(&hash, about, now) else {
                return Err(Error::Invalid("Too many devices are waiting to be added. Try again in a minute.".into(), 503));
            };
            return Ok(json!({"status": "waiting", "code": code, "viewer_port": self.host.viewer_port()}));
        };
        let id: i64 = row.get("id");
        // The name is Relay's once the device is added; the rest can change with an update of the app or the device.
        let kept = |column: &str| row.get::<String, _>(column);
        if kept("model") != about.model || kept("platform") != about.platform || kept("app_version") != about.version {
            sqlx::query("update signage_devices set model = ?, platform = ?, app_version = ? where id = ?").bind(&about.model).bind(&about.platform).bind(&about.version).bind(id).execute(&self.pool).await?;
        }
        self.devices.lock().seen.insert(id, now);
        let slug: Option<String> = row.get("slug");
        Ok(json!({"status": "paired", "name": kept("name"), "path": slug.as_deref().map(Store::player_path), "viewer_port": self.host.viewer_port()}))
    }

    /// The devices that have been added, each with the seconds since it last said hello (`null`: not since Relay started).
    pub async fn devices(&self) -> Result<Vec<Value>> {
        let rows = sqlx::query("select id, name, model, platform, app_version, screen_id, created_at from signage_devices order by name collate nocase, id").fetch_all(&self.pool).await?;
        let now = epoch_secs();
        let memory = self.devices.lock();
        let with_seen = |r| {
            let mut d = row_json(r);
            d["seen_s"] = json!(d["id"].as_i64().and_then(|id| memory.seen.get(&id)).map(|at| (now - at).max(0)));
            d
        };
        Ok(rows.iter().map(with_seen).collect())
    }

    async fn device(&self, id: i64) -> Result<Value> {
        self.devices().await?.into_iter().find(|d| d["id"] == id).map_or_else(|| gone("That device does not exist."), Ok)
    }

    async fn known_screen(&self, raw: &Value) -> Result<i64> {
        let Some(id) = number(raw, "screen_id") else { return invalid("Choose a screen for the device.") };
        if sqlx::query("select id from signage_screens where id = ?").bind(id).fetch_optional(&self.pool).await?.is_none() {
            return gone("That screen does not exist.");
        }
        Ok(id)
    }

    /// Add the device showing `code` and give it a screen.
    pub async fn device_add(&self, raw: &Value) -> Result<Value> {
        let screen = self.known_screen(raw).await?;
        let showing = read_code(raw.get("code").and_then(Value::as_str).unwrap_or("")).and_then(|c| self.devices.showing(&c, epoch_secs()));
        let Some((hash, about)) = showing else { return gone("No device is showing that code now. Check the code on its screen.") };
        let id: i64 = sqlx::query_scalar("insert into signage_devices (key_hash, name, model, platform, app_version, screen_id, created_at) values (?, ?, ?, ?, ?, ?, ?) on conflict (key_hash) do update set screen_id = excluded.screen_id returning id")
            .bind(&hash)
            .bind(&about.name)
            .bind(&about.model)
            .bind(&about.platform)
            .bind(&about.version)
            .bind(screen)
            .bind(now_iso())
            .fetch_one(&self.pool)
            .await?;
        {
            let mut m = self.devices.lock();
            m.waiting.remove(&hash);
            m.seen.insert(id, epoch_secs());
        }
        self.device(id).await
    }

    /// Give a device another screen, another name, or both.
    pub async fn device_save(&self, id: i64, raw: &Value) -> Result<Value> {
        let screen = if raw.get("screen_id").is_some() { Some(self.known_screen(raw).await?) } else { None };
        let name = raw.get("name").map(|_| said(raw, "name", NAME_MAX));
        if name.as_deref() == Some("") {
            return invalid("Give the device a name.");
        }
        if screen.is_none() && name.is_none() {
            return invalid("Nothing to change.");
        }
        sqlx::query("update signage_devices set screen_id = coalesce(?, screen_id), name = coalesce(?, name) where id = ?").bind(screen).bind(name).bind(id).execute(&self.pool).await?;
        self.device(id).await
    }

    /// Forget a device: it shows a code again at its next hello. The answer is the name it had.
    pub async fn device_forget(&self, id: i64) -> Result<String> {
        let name: Option<String> = sqlx::query_scalar("delete from signage_devices where id = ? returning name").bind(id).fetch_optional(&self.pool).await?;
        self.devices.lock().seen.remove(&id);
        name.map_or_else(|| gone("That device does not exist."), Ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_ends_when_its_device_goes_quiet() {
        let devices = Devices::default();
        let about = About::read(&json!({}));
        let start = 1_800_000_000;
        let code = devices.wait("a", about.clone(), start).unwrap();
        assert!(devices.showing(&code, start + WAITING_S).is_some());
        assert!(devices.showing(&code, start + WAITING_S + 1).is_none());
        assert_eq!(devices.wait("a", about.clone(), start + WAITING_S).as_ref(), Some(&code), "each hello keeps it");
        assert!(devices.showing(&code, start + 2 * WAITING_S).is_some());
        devices.wait("b", about, start + 2 * WAITING_S + 1).unwrap();
        assert_eq!(devices.lock().waiting.len(), 1, "a quiet device makes room for another");
    }
}

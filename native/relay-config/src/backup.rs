//! Encrypted database backups (#278), `app/backup.py`'s format byte for byte, so a backup made by either server restores with
//! the other: `RELAYBK1\n`, one JSON header line, then nonce and AES-256-GCM ciphertext of the SQLite file. The header is
//! bound into the tag. The data key of each backup is in the header twice at most: sealed with this computer's at-rest key,
//! and, when the owner set a backup passphrase, wrapped with a key derived from it.
//!
//! [`passphrase_setting`] is what config.json's `backup_key` holds. The passphrase itself is never kept, only its salt, the
//! scrypt cost and the key derived from it (sealed on save).

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};

use crate::secretbox::SecretBox;

pub const MIN_PASSPHRASE: usize = 10;
pub const MAGIC: &[u8] = b"RELAYBK1\n";
const DATA_KEY_PURPOSE: &str = "backup:data-key";
const PASSPHRASE_AAD: &[u8] = b"backup:passphrase";
/// scrypt's cost, as the app writes it: `N = 2^15`, `r = 8`, `p = 1`.
const LOG_N: u8 = 15;
const R: u32 = 8;
const P: u32 = 1;
/// The largest cost a backup's header may ask for (a damaged or hostile file must not take the machine's memory).
const MAX_LOG_N: u8 = 18;

/// A passphrase that is too short, or a key that could not be derived from it.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused;

fn derive(passphrase: &str, salt: &[u8], log_n: u8, r: u32, p: u32) -> Option<[u8; 32]> {
    let params = scrypt::Params::new(log_n, r, p, 32).ok()?;
    let mut key = [0u8; 32];
    scrypt::scrypt(passphrase.as_bytes(), salt, &params, &mut key).ok()?;
    Some(key)
}

/// The `backup_key` setting for `passphrase`: `""` clears it. [`Refused`] for one shorter than [`MIN_PASSPHRASE`] characters.
pub fn passphrase_setting(passphrase: &str) -> Result<String, Refused> {
    if passphrase.is_empty() {
        return Ok(String::new());
    }
    if passphrase.chars().count() < MIN_PASSPHRASE {
        return Err(Refused);
    }
    let salt: [u8; 16] = rand::random();
    let key = derive(passphrase, &salt, LOG_N, R, P).ok_or(Refused)?;
    Ok(json!({"salt": STANDARD.encode(salt), "n": 1u32 << LOG_N, "r": R, "p": P, "key": STANDARD.encode(key)}).to_string())
}

fn seal(key: &[u8; 32], nonce: [u8; 12], data: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    let sealed = Aes256Gcm::new(key.into()).encrypt(Nonce::from_slice(&nonce), Payload { msg: data, aad }).ok()?;
    Some([&nonce[..], &sealed].concat())
}

fn open(key: &[u8], blob: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    let key = <[u8; 32]>::try_from(key).ok()?;
    if blob.len() < 12 {
        return None;
    }
    Aes256Gcm::new((&key).into()).decrypt(Nonce::from_slice(&blob[..12]), Payload { msg: &blob[12..], aad }).ok()
}

/// The `n`, `r`, `p` of a header or a `backup_key` setting, refused when out of reason.
fn cost(v: &Value) -> Option<(u8, u32, u32)> {
    let n = v["n"].as_u64()?;
    let log_n = u8::try_from(n.checked_ilog2()?).ok()?;
    let (r, p) = (u32::try_from(v["r"].as_u64()?).ok()?, u32::try_from(v["p"].as_u64()?).ok()?);
    (n.is_power_of_two() && log_n <= MAX_LOG_N && r <= 16 && p <= 4).then_some((log_n, r, p))
}

/// `plain` (a SQLite file) as an encrypted backup. `passphrase_key` is config's `backup_key` (`""` for none). `None` when
/// there is no machine key to seal with.
pub fn encrypt(plain: &[u8], passphrase_key: &str, secrets: &SecretBox) -> Option<Vec<u8>> {
    let data_key: [u8; 32] = rand::random();
    let machine = secrets.seal(&STANDARD.encode(data_key), DATA_KEY_PURPOSE).ok()?;
    let mut header = json!({"v": 1, "machine": machine});
    let setting: Value = serde_json::from_str(passphrase_key).unwrap_or(Value::Null);
    if let (Some(salt), Some(key), Some(_)) = (setting["salt"].as_str(), setting["key"].as_str(), cost(&setting)) {
        if let Some(kek) = STANDARD.decode(key).ok().and_then(|k| <[u8; 32]>::try_from(k).ok()) {
            let wrapped = seal(&kek, rand::random(), &data_key, PASSPHRASE_AAD)?;
            header["passphrase"] = json!({"salt": salt, "n": setting["n"], "r": setting["r"], "p": setting["p"], "wrapped": STANDARD.encode(wrapped)});
        }
    }
    let head = [MAGIC, header.to_string().as_bytes(), b"\n"].concat();
    let body = seal(&data_key, rand::random(), plain, &head)?;
    Some([head, body].concat())
}

pub fn is_encrypted(blob: &[u8]) -> bool {
    blob.starts_with(MAGIC)
}

/// The SQLite file inside an encrypted backup. Tries `passphrase` (if not empty) and this computer's key. The error is a
/// fixed sentence for people.
pub fn decrypt(blob: &[u8], passphrase: &str, secrets: &SecretBox) -> Result<Vec<u8>, &'static str> {
    const DAMAGED: &str = "The backup is damaged.";
    if !is_encrypted(blob) {
        return Err("This is not an encrypted Relay backup.");
    }
    let end = MAGIC.len() + blob[MAGIC.len()..].iter().position(|b| *b == b'\n').ok_or(DAMAGED)?;
    let (head, body) = blob.split_at(end + 1);
    let header: Value = serde_json::from_slice(&head[MAGIC.len()..]).map_err(|_| DAMAGED)?;
    let wrapped = &header["passphrase"];
    let mut keys = Vec::new();
    if !passphrase.is_empty() && wrapped.is_object() {
        let key = cost(wrapped)
            .and_then(|(n, r, p)| derive(passphrase, &STANDARD.decode(wrapped["salt"].as_str()?).ok()?, n, r, p))
            .and_then(|kek| open(&kek, &STANDARD.decode(wrapped["wrapped"].as_str()?).ok()?, PASSPHRASE_AAD));
        keys.extend(key);
    }
    let machine = header["machine"].as_str().filter(|m| !m.is_empty());
    keys.extend(machine.and_then(|m| secrets.unseal(m, DATA_KEY_PURPOSE)).and_then(|k| STANDARD.decode(k).ok()));
    if let Some(plain) = keys.iter().find_map(|k| open(k, body, head)) {
        return Ok(plain);
    }
    Err(if !passphrase.is_empty() {
        "Neither this computer's key nor that passphrase opens this backup."
    } else if wrapped.is_object() {
        "This computer's key does not open this backup. Give the backup passphrase."
    } else {
        "This computer's key does not open this backup, and it was made without a passphrase."
    })
}

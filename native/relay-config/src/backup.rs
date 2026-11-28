//! The backup passphrase's setting (`app/backup.py`'s `passphrase_setting`): what config.json's `backup_key` holds. The passphrase
//! itself is never kept, only its salt, the scrypt cost and the key derived from it (sealed on save).

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::json;

pub const MIN_PASSPHRASE: usize = 10;
/// scrypt's cost, as the app writes it: `N = 2^15`, `r = 8`, `p = 1`.
const LOG_N: u8 = 15;
const R: u32 = 8;
const P: u32 = 1;

/// A passphrase that is too short, or a key that could not be derived from it.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused;

/// The `backup_key` setting for `passphrase`: `""` clears it. [`Refused`] for one shorter than [`MIN_PASSPHRASE`] characters.
pub fn passphrase_setting(passphrase: &str) -> Result<String, Refused> {
    if passphrase.is_empty() {
        return Ok(String::new());
    }
    if passphrase.chars().count() < MIN_PASSPHRASE {
        return Err(Refused);
    }
    let salt: [u8; 16] = rand::random();
    let params = scrypt::Params::new(LOG_N, R, P, 32).map_err(|_| Refused)?;
    let mut key = [0u8; 32];
    scrypt::scrypt(passphrase.as_bytes(), &salt, &params, &mut key).map_err(|_| Refused)?;
    Ok(json!({"salt": STANDARD.encode(salt), "n": 1u32 << LOG_N, "r": R, "p": P, "key": STANDARD.encode(key)}).to_string())
}

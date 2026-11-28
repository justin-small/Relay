//! The backup passphrase's setting: what `app/backup.py`'s `passphrase_setting` writes and its `derive` reads back.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use relay_config::backup::{passphrase_setting, Refused, MIN_PASSPHRASE};
use serde_json::Value;

#[test]
fn empty_clears_short_is_refused_and_ten_characters_are_enough() {
    assert_eq!(passphrase_setting(""), Ok(String::new()));
    assert_eq!(passphrase_setting("123456789"), Err(Refused));
    assert!(passphrase_setting("1234567890").is_ok());
    assert!(passphrase_setting("ééééééééé").is_err(), "nine characters, eighteen bytes: it counts characters");
    assert!(passphrase_setting(&"é".repeat(MIN_PASSPHRASE)).is_ok());
}

#[test]
fn the_key_is_scrypt_of_the_passphrase_and_the_salt_with_the_apps_cost() {
    let text = passphrase_setting("correct horse battery").unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((v["n"].clone(), v["r"].clone(), v["p"].clone()), (32768.into(), 8.into(), 1.into()));
    let salt = STANDARD.decode(v["salt"].as_str().unwrap()).unwrap();
    assert_eq!(salt.len(), 16);
    let mut key = [0u8; 32];
    scrypt::scrypt(b"correct horse battery", &salt, &scrypt::Params::new(15, 8, 1, 32).unwrap(), &mut key).unwrap();
    assert_eq!(STANDARD.decode(v["key"].as_str().unwrap()).unwrap(), key);
    assert!(!text.contains("correct horse"), "the passphrase is never kept");
    let again: Value = serde_json::from_str(&passphrase_setting("correct horse battery").unwrap()).unwrap();
    assert_ne!(again["salt"], v["salt"], "a fresh salt each time");
}

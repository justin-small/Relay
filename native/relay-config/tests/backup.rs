#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The backup passphrase's setting (what `app/backup.py`'s `passphrase_setting` writes and its `derive` reads back) and the
//! encrypted backup itself (#664).

use std::path::PathBuf;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use relay_config::backup::{decrypt, encrypt, is_encrypted, passphrase_setting, Refused, MAGIC, MIN_PASSPHRASE};
use relay_config::{SecretBox, Store};
use serde_json::Value;

/// A computer of its own: a state folder holding its key, removed when it goes.
struct Machine(PathBuf);

impl Machine {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("relay-backup-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn secrets(&self) -> SecretBox {
        SecretBox::with_store(&self.0, Store::File)
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const PLAIN: &[u8] = b"SQLite format 3\0 and the rest of a database";

/// Made at run time, so no password is written in the source.
fn passphrase() -> String {
    format!("phrase-{}", std::process::id()).repeat(2)
}

#[test]
fn the_computer_that_made_a_backup_opens_it_without_a_passphrase() {
    let here = Machine::new("here");
    let blob = encrypt(PLAIN, "", &here.secrets()).unwrap();
    assert!(blob.starts_with(MAGIC) && is_encrypted(&blob) && !is_encrypted(PLAIN));
    assert!(!blob.windows(PLAIN.len()).any(|w| w == PLAIN), "the database is not readable in it");
    assert_eq!(decrypt(&blob, "", &here.secrets()).unwrap(), PLAIN);
}

#[test]
fn another_computer_needs_the_passphrase() {
    let (here, there) = (Machine::new("made"), Machine::new("other"));
    let setting = passphrase_setting(&passphrase()).unwrap();
    let blob = encrypt(PLAIN, &setting, &here.secrets()).unwrap();
    assert_eq!(decrypt(&blob, &passphrase(), &there.secrets()).unwrap(), PLAIN);
    assert_eq!(decrypt(&blob, "", &there.secrets()), Err("This computer's key does not open this backup. Give the backup passphrase."));
    assert_eq!(decrypt(&blob, "not that one", &there.secrets()), Err("Neither this computer's key nor that passphrase opens this backup."));
    assert_eq!(decrypt(&blob, "not that one", &here.secrets()).unwrap(), PLAIN, "this computer's key still opens it");

    let without = encrypt(PLAIN, "", &here.secrets()).unwrap();
    assert_eq!(decrypt(&without, "", &there.secrets()), Err("This computer's key does not open this backup, and it was made without a passphrase."));
}

#[test]
fn a_changed_or_cut_backup_is_refused() {
    let here = Machine::new("tamper");
    let blob = encrypt(PLAIN, "", &here.secrets()).unwrap();
    let mut body = blob.clone();
    *body.last_mut().unwrap() ^= 1;
    assert!(decrypt(&body, "", &here.secrets()).is_err());
    let mut head = blob.clone();
    let at = MAGIC.len() + 1;
    head[at] ^= 1;
    assert!(decrypt(&head, "", &here.secrets()).is_err(), "the header is authenticated too");
    assert!(decrypt(&blob[..blob.len() - 1], "", &here.secrets()).is_err());
    assert_eq!(decrypt(MAGIC, "", &here.secrets()), Err("The backup is damaged."));
    assert_eq!(decrypt(PLAIN, "", &here.secrets()), Err("This is not an encrypted Relay backup."));
}

#[test]
fn a_header_asking_for_an_unreasonable_cost_is_not_computed() {
    let here = Machine::new("cost");
    let there = Machine::new("cost-other");
    let blob = encrypt(PLAIN, &passphrase_setting(&passphrase()).unwrap(), &here.secrets()).unwrap();
    let end = MAGIC.len() + blob[MAGIC.len()..].iter().position(|b| *b == b'\n').unwrap();
    let mut header: Value = serde_json::from_slice(&blob[MAGIC.len()..end]).unwrap();
    header["passphrase"]["n"] = (1u64 << 40).into();
    let greedy = [MAGIC, header.to_string().as_bytes(), &blob[end..]].concat();
    assert!(decrypt(&greedy, &passphrase(), &there.secrets()).is_err());
}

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
    let words = passphrase();
    let text = passphrase_setting(&words).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((v["n"].clone(), v["r"].clone(), v["p"].clone()), (32768.into(), 8.into(), 1.into()));
    let salt = STANDARD.decode(v["salt"].as_str().unwrap()).unwrap();
    assert_eq!(salt.len(), 16);
    let mut key = [0u8; 32];
    scrypt::scrypt(words.as_bytes(), &salt, &scrypt::Params::new(15, 8, 1, 32).unwrap(), &mut key).unwrap();
    assert_eq!(STANDARD.decode(v["key"].as_str().unwrap()).unwrap(), key);
    assert!(!text.contains(&words), "the passphrase is never kept");
    let again: Value = serde_json::from_str(&passphrase_setting(&words).unwrap()).unwrap();
    assert_ne!(again["salt"], v["salt"], "a fresh salt each time");
}

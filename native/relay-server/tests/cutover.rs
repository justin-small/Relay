#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! What the server took over from the Python app's start-up and tools (#664): the daily database backup and its restore,
//! the rewrite of an older config.json and `--reset-owner`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use relay_auth::{Auth, Cost};
use relay_config::{backup, SecretBox, Settings, Store};
use relay_server::cli::make_owner;
use relay_server::dbbackup::{back_up_if_due, due, hold, list, restore, status, take, KEEP};
use relay_server::upgrade;
use serde_json::{json, Value};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("relay-cutover-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn settings(&self) -> Arc<Settings> {
        Arc::new(Settings::with_secretbox(&self.at("config.json"), SecretBox::with_store(&self.0, Store::File)))
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Made at run time, so no password is written in the source.
fn password(n: u8) -> String {
    format!("pw-{n}-{}", std::process::id()).repeat(2)
}

async fn open(path: &Path) -> Auth {
    Auth::open(path, Cost::fast()).await.expect("open")
}

async fn has_user(db: &Path, name: &str) -> bool {
    let auth = open(db).await;
    let found = auth.get_by_username(name).await.expect("read").is_some();
    auth.pool().close().await;
    found
}

#[tokio::test]
async fn a_backup_restores_the_database_and_keeps_the_one_it_replaced() {
    let dir = Dir::new("restore");
    let (db, backups, settings) = (dir.at("relay.db"), dir.at("backups"), dir.settings());
    let auth = open(&db).await;
    make_owner(&auth, "before", &password(1)).await.unwrap();
    assert!(due(&backups), "none taken yet");
    let file = take(auth.pool(), &settings, &backups).await.unwrap();
    assert!(!due(&backups), "one was just taken");
    make_owner(&auth, "after", &password(2)).await.unwrap();
    auth.pool().close().await;

    assert_eq!(list(&backups), vec![file.clone()]);
    assert!(backup::is_encrypted(&std::fs::read(&file).unwrap()));
    assert_eq!(std::fs::read_dir(&backups).unwrap().count(), 1, "no plain copy is left behind");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions()) & 0o777, 0o600);

    let kept = restore(&file, &db, "", &settings).await.unwrap().expect("the old database is kept");
    assert!(kept.file_name().unwrap().to_str().unwrap().starts_with("relay.db.before-restore-"));
    assert!(has_user(&db, "before").await && !has_user(&db, "after").await);
    assert!(has_user(&kept, "after").await);

    // A second restore keeps both earlier databases.
    let again = restore(&file, &db, "", &settings).await.unwrap().expect("the restored database is kept too");
    assert_ne!(again, kept);
    assert!(has_user(&kept, "after").await && has_user(&again, "before").await);

    let elsewhere = dir.at("copy.db");
    assert_eq!(restore(&file, &elsewhere, "", &settings).await, Ok(None));
    assert!(has_user(&elsewhere, "before").await);
}

#[tokio::test]
async fn a_restore_that_cannot_work_leaves_the_database_alone() {
    let dir = Dir::new("refused");
    let (db, settings) = (dir.at("relay.db"), dir.settings());
    std::fs::write(&db, b"the database in use").unwrap();
    let sealed = |bytes: &[u8]| backup::encrypt(bytes, "", settings.secretbox()).unwrap();
    for (name, bytes, said) in [
        ("text.db", b"not a database".to_vec(), "The backup does not hold a Relay database."),
        ("sealed-text.db.enc", sealed(b"not a database"), "The backup does not hold a Relay database."),
        ("broken.db.enc", sealed(&[&b"SQLite format 3\0"[..], &[7u8; 600]].concat()), "The database inside the backup is damaged."),
    ] {
        std::fs::write(dir.at(name), bytes).unwrap();
        assert_eq!(restore(&dir.at(name), &db, "", &settings).await, Err(said.to_owned()), "{name}");
    }
    assert!(restore(&dir.at("missing.db.enc"), &db, "", &settings).await.unwrap_err().starts_with("Could not restore: "));
    assert_eq!(std::fs::read(&db).unwrap(), b"the database in use");
    let names: Vec<String> = std::fs::read_dir(&dir.0).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(!names.iter().any(|n| n.contains("before-restore") || n.ends_with(".restore.tmp")), "{names:?}");
}

#[tokio::test]
async fn a_restore_is_refused_while_a_server_holds_the_database() {
    const RUNNING: &str = "Relay is running. Quit it, then restore again.";
    let dir = Dir::new("running");
    let (db, settings) = (dir.at("relay.db"), dir.settings());
    std::fs::write(&db, b"the database in use").unwrap();
    std::fs::write(dir.at("plain.db"), b"SQLite format 3\0").unwrap();
    let held = hold(&db).expect("held");
    assert_eq!(restore(&dir.at("plain.db"), &db, "", &settings).await, Err(RUNNING.to_owned()));
    assert_eq!(std::fs::read(&db).unwrap(), b"the database in use");
    drop(held);
    assert_ne!(restore(&dir.at("plain.db"), &db, "", &settings).await, Err(RUNNING.to_owned()));
}

#[tokio::test]
async fn a_backup_from_the_future_counts_for_nothing_and_a_failure_is_remembered() {
    let dir = Dir::new("future");
    let (backups, settings) = (dir.at("backups"), dir.settings());
    std::fs::create_dir_all(&backups).unwrap();
    let ahead = backups.join("relay-29990101-000000.db.enc");
    std::fs::write(&ahead, b"made by a wrong clock").unwrap();
    assert!(due(&backups), "a future stamp is no backup of today");
    assert_eq!(status(&backups), json!({"last": null, "failed": null}));

    // It holds none of the places: the newest KEEP real ones stay beside it.
    for day in 1..=KEEP {
        std::fs::write(backups.join(format!("relay-202001{day:02}-000000.db.enc")), b"old").unwrap();
    }
    assert_eq!(status(&backups)["last"], format!("2020-01-{KEEP:02}T00:00:00Z"));
    let auth = open(&dir.at("relay.db")).await;
    let new = take(auth.pool(), &settings, &backups).await.unwrap();
    let left = list(&backups);
    assert_eq!(left.len(), KEEP + 1);
    assert!(left.contains(&new) && left.contains(&ahead));

    // A folder that cannot be made fails the backup; one that works again clears it.
    let blocked = dir.at("blocked");
    std::fs::write(&blocked, b"a file where the folder goes").unwrap();
    back_up_if_due(auth.pool(), &settings, &blocked).await;
    assert!(status(&blocked)["failed"].is_string(), "{}", status(&blocked));
    std::fs::remove_file(&blocked).unwrap();
    back_up_if_due(auth.pool(), &settings, &blocked).await;
    assert!(status(&blocked)["failed"].is_null() && status(&blocked)["last"].is_string(), "{}", status(&blocked));
    auth.pool().close().await;
}

#[tokio::test]
async fn only_the_newest_stay_and_an_older_plain_copy_is_encrypted() {
    let dir = Dir::new("prune");
    let (backups, settings) = (dir.at("backups"), dir.settings());
    std::fs::create_dir_all(&backups).unwrap();
    for day in 1..=KEEP + 2 {
        std::fs::write(backups.join(format!("relay-202001{day:02}-000000.db.enc")), b"old").unwrap();
    }
    std::fs::write(backups.join("relay-20200120-000000.db"), b"a plain copy").unwrap();
    std::fs::write(backups.join("notes.txt"), b"not a backup").unwrap();
    assert!(due(&backups), "all of them are old");

    let auth = open(&dir.at("relay.db")).await;
    let new = take(auth.pool(), &settings, &backups).await.unwrap();
    auth.pool().close().await;

    let left = list(&backups);
    assert_eq!(left.len(), KEEP);
    assert_eq!(left.last(), Some(&new));
    let encrypted = backups.join("relay-20200120-000000.db.enc");
    assert!(left.contains(&encrypted) && !backups.join("relay-20200120-000000.db").exists());
    assert_eq!(backup::decrypt(&std::fs::read(encrypted).unwrap(), "", settings.secretbox()).unwrap(), b"a plain copy");
    assert!(backups.join("notes.txt").exists());
}

#[tokio::test]
async fn reset_owner_makes_an_account_or_takes_an_existing_one_back() {
    let dir = Dir::new("owner");
    let auth = open(&dir.at("relay.db")).await;
    assert_eq!(make_owner(&auth, "sam", &password(1)).await.unwrap(), "sam");
    let sam = auth.authenticate("sam", &password(1)).await.expect("signs in");
    assert_eq!(sam.role, "owner");

    assert!(make_owner(&auth, "sam", "short").await.is_err());
    assert!(auth.authenticate("sam", &password(1)).await.is_ok(), "a refused password changes nothing");

    make_owner(&auth, "sam", &password(2)).await.unwrap();
    assert!(auth.authenticate("sam", &password(2)).await.is_ok());
    assert!(auth.authenticate("sam", &password(1)).await.is_err());
    auth.pool().close().await;
}

#[test]
fn an_older_config_is_rewritten_once() {
    let dir = Dir::new("upgrade");
    let config = dir.at("config.json");
    std::fs::write(&config, json!({"audio_source": "device", "audio_device": "Scarlett", "input_channel": 1, "blocklist": ["darn", "heck"], "church_name": "Here"}).to_string()).unwrap();
    upgrade::config(&config).unwrap();

    let text = std::fs::read_to_string(&config).unwrap();
    let cfg: Value = serde_json::from_str(&text).unwrap();
    assert!(["audio_source", "audio_device", "input_channel", "blocklist"].iter().all(|k| cfg.get(k).is_none()), "{text}");
    assert_eq!(cfg["audio_bus"]["lanes"], json!([{"lane": 1, "name": "Main input", "source": "device", "device": "Scarlett", "channel": 1}]));
    assert_eq!((&cfg["audio_lane"], &cfg["church_name"]), (&json!(1), &json!("Here")));
    assert_eq!(relay_captions::redact::read_blocklist_file(&dir.at("blocklist.txt")).unwrap(), ["darn", "heck"]);

    upgrade::config(&config).unwrap();
    assert_eq!(std::fs::read_to_string(&config).unwrap(), text, "a second run changes nothing");
}

#[test]
fn an_upgrade_leaves_what_it_does_not_own() {
    let dir = Dir::new("untouched");
    let config = dir.at("config.json");
    upgrade::config(&config).unwrap();
    assert!(!config.exists(), "a missing config is not made");
    for text in ["not json", "[1]", r#"{"church_name":"Here"}"#] {
        std::fs::write(&config, text).unwrap();
        upgrade::config(&config).unwrap();
        assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
    }
    // A blocklist file already there is the newer one.
    std::fs::write(dir.at("words.txt"), "kept\n").unwrap();
    std::fs::write(&config, json!({"blocklist_file": "words.txt", "blocklist": ["old"]}).to_string()).unwrap();
    upgrade::config(&config).unwrap();
    assert_eq!(std::fs::read_to_string(dir.at("words.txt")).unwrap(), "kept\n");
    assert!(!std::fs::read_to_string(&config).unwrap().contains("old"));
}

#[test]
fn a_v2_schedule_becomes_a_named_one_that_still_starts_the_captions() {
    let dir = Dir::new("flat-schedules");
    let config = dir.at("config.json");
    std::fs::write(
        &config,
        r#"{"schedules": [{"id": "60b2a5ce", "name": "", "enabled": true, "repeat": "weekly", "days": [6, 0], "start_time": "09:00", "stop_time": "10:30", "timezone": "America/Chicago"}]}"#,
    )
    .unwrap();
    upgrade::config(&config).unwrap();
    let once = std::fs::read_to_string(&config).unwrap();
    let cfg: serde_json::Value = serde_json::from_str(&once).unwrap();
    let schedule = &cfg["schedules"][0];
    assert_eq!((&schedule["name"], &schedule["windows"][0]["start_time"]), (&serde_json::json!("Every Sun, Sat"), &serde_json::json!("09:00")));
    assert!(schedule.get("start_time").is_none() && schedule.get("timezone").is_none());
    assert_eq!(cfg["timezone"], "America/Chicago");
    assert_eq!(cfg["engine_schedules"], serde_json::json!(["schedule:relay:60b2a5ce"]));
    upgrade::config(&config).unwrap();
    assert_eq!(std::fs::read_to_string(&config).unwrap(), once, "a second run changes nothing");
}

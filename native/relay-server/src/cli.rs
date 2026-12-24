//! The commands a person runs at the keyboard instead of starting the server (#664): lockout recovery
//! (`--reset-owner <username>`, `tools/reset_owner.py`), restoring a backup (`--restore-backup <file>`,
//! `tools/restore_backup.py`), the panel certificate's fingerprint (`--fingerprint`) and ending a pairing on the spare
//! (`--leave-pair`). The server program and the desktop app both take them. Run all but the fingerprint with Relay stopped.

use std::path::PathBuf;

use relay_auth::{Auth, Cost, Error, NewUser, UserChanges};
use relay_core::{paths, Config};

use crate::serve::Net;
use crate::tls::{self, Panel};

/// The command in `args` (the program's own name left out) and its exit code, or `None` to start the server.
pub async fn run(args: &[String]) -> Option<u8> {
    let after = |name: &str| args.iter().position(|a| a == name).map(|i| args.get(i + 1).filter(|v| !v.starts_with('-')).cloned());
    let done = if let Some(username) = after("--reset-owner") {
        match username {
            Some(u) => reset_owner(&u).await,
            None => return usage("--reset-owner <username>"),
        }
    } else if let Some(file) = after("--restore-backup") {
        match file {
            Some(f) => restore(PathBuf::from(f), args.iter().any(|a| a == "--passphrase"), after("--to").flatten()).await,
            None => return usage("--restore-backup <backup file> [--passphrase] [--to <database file>]"),
        }
    } else if args.iter().any(|a| a == "--fingerprint") {
        fingerprint()
    } else if args.iter().any(|a| a == "--leave-pair") {
        leave_pair().await
    } else {
        return None;
    };
    Some(match done {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("  {e}");
            1
        }
    })
}

fn usage(what: &str) -> Option<u8> {
    eprintln!("usage: {what}");
    Some(2)
}

/// Print the panel certificate's fingerprint, minting the certificate if there is none.
fn fingerprint() -> Result<(), String> {
    let cfg = Config::load(&paths::config_path()).map_err(|e| e.to_string())?;
    let net = Net::read(&cfg);
    let settings = crate::app::Settings::read(&cfg);
    let names = tls::names(&settings.admin_fqdn, &crate::netinfo::lan_ips(&net.ports), &[]);
    let panel = Panel::start(&tls::cert_dir(), &settings.admin_fqdn, &names)?;
    println!("{}", panel.fingerprint());
    Ok(())
}

/// Stop being the spare of another Relay (`docs/spare-server.md`).
async fn leave_pair() -> Result<(), String> {
    let settings = std::sync::Arc::new(relay_config::Settings::new(&paths::config_path()));
    let spare = crate::spare::Spare::open(settings, "", &crate::announce::install_name())?;
    println!("{}", spare.leave_stopped().await?);
    Ok(())
}

fn ask(prompt: &str) -> Result<String, String> {
    rpassword::prompt_password(prompt).map_err(|_| "Cancelled. Nothing was changed.".to_owned())
}

fn said(e: Error) -> String {
    match e {
        Error::Refused(r) => r.message().to_owned(),
        Error::Unavailable => "The user database is not available.".to_owned(),
    }
}

async fn reset_owner(username: &str) -> Result<(), String> {
    let password = ask("  New password (8 characters or more): ")?;
    if ask("  Again: ")? != password {
        return Err("The two passwords do not match. Nothing was changed.".into());
    }
    let auth = Auth::open(&crate::app::database_path(), Cost::standard()).await.map_err(|e| format!("The user database is not available: {e}"))?;
    let result = make_owner(&auth, username, &password).await;
    auth.pool().close().await;
    println!("Owner '{}' is ready. Sign in with the password you just chose.", result?);
    Ok(())
}

/// Make `username` an enabled Owner with `password`, creating the account if there is none. A password change ends their
/// sessions, and their PIN is cleared.
pub async fn make_owner(auth: &Auth, username: &str, password: &str) -> Result<String, String> {
    let user = match auth.get_by_username(username).await.map_err(said)? {
        None => auth.create_user(NewUser { username, name: username.trim(), role: "owner", password, temporary: false }, None).await.map_err(said)?,
        Some(u) => {
            // The password first: if it is refused (too short), the account is left exactly as it was.
            auth.set_password(u.id, password, false, None).await.map_err(said)?;
            auth.clear_pin(u.id).await.map_err(said)?;
            auth.update_user(u.id, UserChanges { name: None, role: Some("owner"), disabled: Some(false) }, None).await.map_err(said)?
        }
    };
    Ok(user.username)
}

async fn restore(file: PathBuf, ask_passphrase: bool, to: Option<String>) -> Result<(), String> {
    let dest = to.map_or_else(crate::app::database_path, PathBuf::from);
    let passphrase = if ask_passphrase { ask("Backup passphrase: ")? } else { String::new() };
    let settings = std::sync::Arc::new(relay_config::Settings::new(&paths::config_path()));
    let kept = crate::dbbackup::restore(&file, &dest, &passphrase, &settings).await?;
    let kept = kept.and_then(|k| Some(format!(" The database it replaced is kept as {}.", k.file_name()?.to_string_lossy()))).unwrap_or_default();
    println!("Restored {} to {}.{kept}", file.file_name().unwrap_or_default().to_string_lossy(), dest.display());
    Ok(())
}

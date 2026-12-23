//! Undoing a bad update (#184): before an update is installed, the app and the state folder are copied
//! aside; if the new version does not come up, the copies are put back and the old version starts again.
//!
//! * **Before installing** (`prepare`): the state folder (config, database, certificates; not recordings or
//!   logs) goes to `backups/state`, the installed app to `backups/app`, and `update-pending.json` says what
//!   is being tried.
//! * **Success** is the backend reporting ready (`on_backend`), which clears the marker.
//! * **Failure** is the backend not once ready 30 s after it first failed, or the new version having been
//!   launched three times without ever reaching ready (it crashes before it can say so). Either way the
//!   marker is flagged and Relay restarts; the *next launch* (`on_launch`, first thing in `main`) does the
//!   restoring, while nothing is running and no file is in use. On Windows the app's own folder cannot be
//!   replaced by the program it holds open, so a detached PowerShell script waits for it to exit, copies the
//!   old files back and starts it.
//!
//! Opening Relay again while it runs is not a launch of the update: the running copy holds a lock on
//! `logs/instance.lock`, and a process that cannot take it counts and restores nothing.
//!
//! The first install of a version that has this code cannot protect itself; the next update can.

use std::{
    fs::{File, TryLockError},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, PoisonError,
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

use crate::{backend::Status, paths};

const MAX_LAUNCHES: u32 = 3;
const ERROR_GRACE: Duration = Duration::from_secs(30);
/// Never copied into the backup: large, or the user's recordings, not Relay's settings.
const NOT_BACKED_UP: [&str; 3] = ["recordings", "logs", "backups"];

static PENDING: AtomicBool = AtomicBool::new(false);
static TRIAL: Mutex<Trial> = Mutex::new(Trial { failed_at: None });
static INSTANCE: Mutex<Option<File>> = Mutex::new(None);

/// Take, and keep while this process lives, the lock that says Relay is running. False: another copy has it.
/// Where the lock cannot be made at all, this copy is taken to be the only one.
fn lock_instance() -> bool {
    let mut held = INSTANCE.lock().unwrap_or_else(PoisonError::into_inner);
    if held.is_some() {
        return true;
    }
    // In `logs/`, which is neither backed up nor restored: Windows will not copy a locked file.
    let dir = paths::logs_dir();
    let _ = std::fs::create_dir_all(&dir);
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("instance.lock"))
    else {
        return true;
    };
    match file.try_lock() {
        Ok(()) => {
            *held = Some(file);
            true
        }
        Err(TryLockError::WouldBlock) => false,
        Err(TryLockError::Error(_)) => true,
    }
}

/// Let go of the lock just before another process is started to take over (a restart or a rollback).
pub fn release_instance() {
    INSTANCE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
}

/// The update on trial, as the backend's states go by.
struct Trial {
    /// When it first failed, until it is ready.
    failed_at: Option<Instant>,
}

impl Trial {
    /// Returns true on the first failure: the caller looks again once [`ERROR_GRACE`] has passed. A retry
    /// that is still starting changes nothing, so a start that hangs is timed from its first failure too.
    fn see(&mut self, status: Status, now: Instant) -> bool {
        match status {
            Status::Running | Status::Capturing => self.failed_at = None,
            Status::Error if self.failed_at.is_none() => {
                self.failed_at = Some(now);
                return true;
            }
            _ => {}
        }
        false
    }

    fn overdue(&self, now: Instant) -> bool {
        self.failed_at
            .is_some_and(|at| now.duration_since(at) >= ERROR_GRACE)
    }
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
struct Pending {
    from: String,
    to: String,
    /// The installed app that was backed up (macOS bundle, Windows install folder, Linux AppImage file).
    app_path: Option<PathBuf>,
    launches: u32,
    /// Set when the new version failed: the next launch restores instead of starting.
    rollback: bool,
}

fn marker() -> PathBuf {
    paths::state_dir().join("update-pending.json")
}

fn notice() -> PathBuf {
    paths::state_dir().join("rolled-back.txt")
}

fn load() -> Option<Pending> {
    serde_json::from_slice(&std::fs::read(marker()).ok()?).ok()
}

fn save(p: &Pending) {
    if let Ok(json) = serde_json::to_vec_pretty(p) {
        let _ = std::fs::write(marker(), json);
    }
}

/// The installed app, if this kind of install can be replaced and so backed up.
fn app_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if cfg!(target_os = "macos") {
        exe.ancestors().nth(3).filter(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)
    } else if cfg!(windows) {
        exe.parent().map(Path::to_path_buf)
    } else {
        std::env::var_os("APPIMAGE").map(PathBuf::from)
    }
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let status = cmd.status().map_err(|e| e.to_string())?;
    // robocopy's codes below 8 all mean "copied" (1 = something was copied, 2 = extras, ...).
    let ok = if cfg!(windows) { status.code().is_some_and(|c| c < 8) } else { status.success() };
    if ok { Ok(()) } else { Err(format!("copy failed ({status})")) }
}

/// Copy a folder, or a single file, keeping permissions and links, with what each OS ships for it.
fn copy_app(src: &Path, dst: &Path) -> Result<(), String> {
    if dst.exists() {
        if dst.is_dir() { std::fs::remove_dir_all(dst) } else { std::fs::remove_file(dst) }.map_err(|e| e.to_string())?;
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if cfg!(target_os = "macos") {
        run(Command::new("ditto").arg(src).arg(dst))
    } else if cfg!(windows) {
        run(Command::new("robocopy").arg(src).arg(dst).args(["/MIR", "/NFL", "/NDL", "/NJH", "/NJS", "/NP"]))
    } else {
        run(Command::new("cp").arg("-a").arg(src).arg(dst))
    }
}

fn copy_tree(src: &Path, dst: &Path, skip_top: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if skip_top && NOT_BACKED_UP.iter().any(|n| name == *n) {
            continue;
        }
        let to = dst.join(&name);
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &to, false)?;
        } else {
            std::fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

/// Put the state backup back: what is there now is cleared (except what is never backed up and the marker),
/// then the saved files are copied in.
fn restore_state() -> std::io::Result<()> {
    let saved = paths::backups_dir().join("state");
    if !saved.is_dir() {
        return Ok(());
    }
    let state = paths::state_dir();
    for entry in std::fs::read_dir(&state)? {
        let entry = entry?;
        let name = entry.file_name();
        if NOT_BACKED_UP.iter().any(|n| name == *n) || name == "update-pending.json" {
            continue;
        }
        if entry.file_type()?.is_dir() { std::fs::remove_dir_all(entry.path())? } else { std::fs::remove_file(entry.path())? }
    }
    copy_tree(&saved, &state, false)
}

/// Back everything up and write the marker. Called with the backend stopped, just before the installer runs.
/// An error means nothing was installed and the caller must not install.
pub fn prepare(from: &str, to: &str) -> Result<(), String> {
    let backups = paths::backups_dir();
    let state_copy = backups.join("state");
    if state_copy.exists() {
        std::fs::remove_dir_all(&state_copy).map_err(|e| e.to_string())?;
    }
    let state = paths::state_dir();
    if state.is_dir() {
        copy_tree(&state, &state_copy, true).map_err(|e| format!("The settings could not be backed up: {e}"))?;
    }
    let app = app_path();
    if let Some(app) = &app {
        copy_app(app, &backups.join("app")).map_err(|e| format!("The installed Relay could not be backed up: {e}"))?;
    }
    save(&Pending { from: from.into(), to: to.into(), app_path: app, launches: 0, rollback: false });
    Ok(())
}

/// Back up for an install. If that cannot be done, leave why for after the restart and return false.
pub fn prepare_or_explain(from: &str, to: &str) -> bool {
    prepare(from, to).map_err(|e| not_installed(&e)).is_ok()
}

/// The install did not happen: nothing is on trial, and the reason is shown once Relay has restarted (a
/// dialog put up now would go with this process).
pub fn not_installed(why: &str) {
    let _ = std::fs::remove_file(marker());
    let _ = std::fs::write(
        notice(),
        format!(
            "The update was not installed. {why}\n\nRelay restarted with the version you have."
        ),
    );
}

pub enum Launch {
    Normal,
    /// This process has handed over (a rollback started the old version, or will); exit now.
    Exit,
}

/// First thing in `main`: count this launch of an update on trial, or carry out a rollback.
pub fn on_launch() -> Launch {
    // Already running: this process only hands over to that one (single instance) and is not counted.
    if !lock_instance() {
        return Launch::Normal;
    }
    let Some(mut p) = load() else {
        return Launch::Normal;
    };
    if !p.rollback && p.launches + 1 < MAX_LAUNCHES {
        p.launches += 1;
        save(&p);
        PENDING.store(true, Ordering::SeqCst);
        return Launch::Normal;
    }
    match roll_back(&p) {
        Ok(handover) => if handover { Launch::Exit } else { Launch::Normal },
        Err(e) => {
            // Cannot undo it: say so and keep the new version running, which is all there is left.
            let _ = std::fs::remove_file(marker());
            let _ = std::fs::write(notice(), format!("Relay {} did not start and the automatic rollback to {} failed: {e}\nReinstall {} from the releases page. Your settings are in {}.", p.to, p.from, p.from, paths::backups_dir().display()));
            Launch::Normal
        }
    }
}

/// Returns whether another process now has the job of starting the old version (this one must exit).
fn roll_back(p: &Pending) -> Result<bool, String> {
    restore_state().map_err(|e| format!("settings: {e}"))?;
    let _ = std::fs::remove_file(marker());
    let _ = std::fs::write(notice(), format!("Relay {} did not start, so Relay went back to {}. Your settings were restored from before the update.", p.to, p.from));
    let (Some(app), backup) = (&p.app_path, paths::backups_dir().join("app")) else { return Ok(false) };
    if !backup.exists() {
        return Ok(false);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    release_instance();
    if cfg!(windows) {
        // This program's own files are in use until it exits; a detached script copies them back after.
        let q = |p: &Path| p.display().to_string().replace('\'', "''");
        let script = format!(
            "$p={}; while (Get-Process -Id $p -ErrorAction SilentlyContinue) {{ Start-Sleep -Milliseconds 300 }}; \
             robocopy '{}' '{}' /MIR /NFL /NDL /NJH /NJS /NP | Out-Null; Start-Process '{}'",
            std::process::id(),
            q(&backup),
            q(app),
            q(&exe),
        );
        Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(true);
    }
    copy_app(&backup, app)?;
    Command::new(&exe).args(std::env::args().skip(1)).spawn().map_err(|e| e.to_string())?;
    Ok(true)
}

/// If a rollback happened, tell the operator once (called after start-up, when dialogs work).
pub fn show_notice(app: &AppHandle) {
    if let Ok(text) = std::fs::read_to_string(notice()) {
        let _ = std::fs::remove_file(notice());
        app.dialog()
            .message(text)
            .title("Relay update")
            .show(|_| {});
    }
}

/// Watch the backend while an update is on trial: ready clears it, a failure it does not get over rolls it back.
pub fn on_backend(app: &AppHandle, status: Status) {
    if !PENDING.load(Ordering::SeqCst) {
        return;
    }
    let first_failure = TRIAL
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .see(status, Instant::now());
    if matches!(status, Status::Running | Status::Capturing) {
        PENDING.store(false, Ordering::SeqCst);
        let _ = std::fs::remove_file(marker());
    } else if first_failure {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(ERROR_GRACE).await;
            let overdue = TRIAL
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .overdue(Instant::now());
            // Someone quitting is not a failed update.
            if overdue
                && PENDING.load(Ordering::SeqCst)
                && !crate::shell(&app).quitting.load(Ordering::SeqCst)
            {
                if let Some(mut p) = load() {
                    p.rollback = true;
                    save(&p);
                    app.restart();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test, because it sets RELAY_HOME for the whole process.
    #[test]
    fn settings_are_backed_up_without_recordings_and_put_back() {
        let _env = paths::TEST_ENV.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let home = std::env::temp_dir().join(format!("relay-rollback-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("recordings")).unwrap();
        std::fs::create_dir_all(home.join("certs")).unwrap();
        std::fs::write(home.join("config.json"), "old").unwrap();
        std::fs::write(home.join("certs/panel.pem"), "cert").unwrap();
        std::fs::write(home.join("recordings/a.wav"), "audio").unwrap();
        std::env::set_var("RELAY_HOME", &home);

        let saved = paths::backups_dir().join("state");
        copy_tree(&home, &saved, true).unwrap();
        assert!(saved.join("config.json").exists() && saved.join("certs/panel.pem").exists());
        assert!(!saved.join("recordings").exists() && !saved.join("backups").exists());

        // The new version rewrites the config and adds a file the old one never had.
        std::fs::write(home.join("config.json"), "new").unwrap();
        std::fs::write(home.join("relay.db-new"), "x").unwrap();
        std::fs::write(marker(), "{}").unwrap();
        restore_state().unwrap();
        assert_eq!(std::fs::read_to_string(home.join("config.json")).unwrap(), "old");
        assert!(!home.join("relay.db-new").exists());
        assert!(home.join("recordings/a.wav").exists(), "recordings are never touched");
        assert!(marker().exists(), "the marker is the caller's to clear");
        let _ = std::fs::remove_dir_all(&home);
    }

    /// An empty state folder, with RELAY_HOME on it. The caller holds `paths::TEST_ENV`.
    fn home(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!("relay-{name}-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("logs")).unwrap();
        std::env::set_var("RELAY_HOME", &home);
        home
    }

    #[test]
    fn opening_relay_again_while_it_runs_does_not_count_against_the_update() {
        let _env = paths::TEST_ENV
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let home = home("instance");
        save(&Pending {
            from: "1.0.0".into(),
            to: "1.1.0".into(),
            ..Pending::default()
        });

        // The running copy, as another handle on its lock.
        let running = std::fs::File::create(home.join("logs/instance.lock")).unwrap();
        running.try_lock().unwrap();
        for _ in 0..=MAX_LAUNCHES {
            assert!(matches!(on_launch(), Launch::Normal));
        }
        assert_eq!(load().unwrap().launches, 0);
        assert!(!load().unwrap().rollback);

        // Once it is gone, the next start is a launch of the update.
        drop(running);
        assert!(matches!(on_launch(), Launch::Normal));
        assert_eq!(load().unwrap().launches, 1);
        PENDING.store(false, Ordering::SeqCst);
        release_instance();
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_start_that_hangs_is_timed_from_its_first_failure() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut trial = Trial { failed_at: None };
        assert!(!trial.see(Status::Starting, at(0)));
        assert!(trial.see(Status::Error, at(60)));
        assert!(!trial.see(Status::Starting, at(61)));
        assert!(!trial.overdue(at(89)));
        // Still starting when the grace ends: it has not been ready, so it is given up.
        assert!(trial.overdue(at(90)));
        assert!(
            !trial.see(Status::Error, at(121)),
            "the first failure is the one that counts"
        );
        assert!(trial.overdue(at(121)));

        trial.see(Status::Running, at(122));
        assert!(
            !trial.overdue(at(1000)),
            "a start that got there is not rolled back"
        );
    }

    #[test]
    fn a_backup_that_fails_leaves_the_reason_for_after_the_restart() {
        let _env = paths::TEST_ENV
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let home = home("notice");
        std::fs::write(home.join("config.json"), "old").unwrap();
        std::fs::write(paths::backups_dir(), "a file where the backups go").unwrap();
        assert!(!prepare_or_explain("1.0.0", "1.1.0"));
        let why = std::fs::read_to_string(notice()).unwrap();
        assert!(why.contains("The settings could not be backed up"), "{why}");
        assert!(load().is_none(), "nothing is on trial");
        let _ = std::fs::remove_dir_all(&home);
    }
}

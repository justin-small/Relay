//! config.json, read and written in place (#652). The file is the Python server's: same path, same keys, same sealed secrets,
//! so an install upgrades with no migration step and can go back.
//!
//! The rules that keep the two servers compatible:
//!
//! * The file is held as a [`serde_json::Value`] with key order kept (`preserve_order`), so a key this server does not know
//!   (a newer Python's, or a module that is not compiled in) is written back as it was, in the same place.
//! * A secret is `enc:v1:<kid>:<data>`; this layer neither opens nor changes one. Opening them is #656's job, with the
//!   machine key from the OS store (`app/secretbox.py`). A save writes the sealed text back untouched.
//! * A save is whole-file and atomic: a temp file beside it, owner-only, renamed over. A reader never sees half a file.
//! * `modules.<id>.enabled` is the on/off switch. A module with no switch is off here; both servers write every missing
//!   switch at startup (`Registry::write_missing_switches`, docs/modules.md "Upgrades").

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

use serde_json::{Map, Value};

use crate::error::{AppError, ErrorCode};

/// What every writer of one config file in this process shares, whichever store it writes through: the lock held from reading the
/// file to replacing it, and a count of the replacements, so a store sees another's write without looking at the disk.
#[derive(Default)]
pub struct FileGuard {
    lock: Mutex<()>,
    writes: AtomicU64,
}

impl FileGuard {
    /// The guard of the file at `path`.
    pub fn of(path: &Path) -> Arc<Self> {
        static ALL: LazyLock<Mutex<HashMap<PathBuf, Arc<FileGuard>>>> = LazyLock::new(Mutex::default);
        Arc::clone(ALL.lock().unwrap_or_else(PoisonError::into_inner).entry(path.to_path_buf()).or_default())
    }

    /// Not reentrant: take it once around the whole read and replace.
    pub fn lock(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn writes(&self) -> u64 {
        self.writes.load(Ordering::Acquire)
    }

    /// The file was replaced. Call with the lock held.
    pub fn wrote(&self) {
        self.writes.fetch_add(1, Ordering::Release);
    }
}

/// A temp file name beside `path` that no other write is using, in this process or another.
pub fn temp_path(path: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    path.with_extension(format!("json.{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)))
}

pub struct Config {
    path: PathBuf,
    data: Mutex<Value>,
}

impl Config {
    /// Read config.json. A missing file is an empty config (a fresh install); a file that is not a JSON object is an error
    /// the server stops on, rather than overwriting what the operator wrote.
    pub fn load(path: &Path) -> Result<Self, AppError> {
        let data = match std::fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str::<Value>(&text) {
                Ok(v) if v.is_object() => v,
                Ok(_) => return Err(AppError::new(ErrorCode::Internal).because("config.json is not a JSON object")),
                Err(e) => return Err(AppError::new(ErrorCode::Internal).because(format!("config.json is not valid JSON: {e}"))),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Object(Map::new()),
            Err(e) => return Err(AppError::new(ErrorCode::Internal).because(format!("config.json could not be read: {e}"))),
        };
        Ok(Self { path: path.to_path_buf(), data: Mutex::new(data) })
    }

    /// Read the file again, for what another writer (the settings store, an import) saved since.
    pub fn reload(&self) -> Result<(), AppError> {
        let fresh = Self::load(&self.path)?;
        let fresh = fresh.data.into_inner().map_err(|_| AppError::new(ErrorCode::Internal).because("config lock poisoned"))?;
        *self.data.lock().map_err(|_| AppError::new(ErrorCode::Internal).because("config lock poisoned"))? = fresh;
        Ok(())
    }

    /// The saved on/off switch of a module, if there is one.
    pub fn switch(&self, id: &str) -> Option<bool> {
        self.data.lock().ok().and_then(|d| d.get("modules")?.get(id)?.get("enabled")?.as_bool())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// A copy of one top-level key.
    pub fn get(&self, key: &str) -> Option<Value> {
        self.data.lock().ok()?.get(key).cloned()
    }

    /// A module's settings (its `settings_key`), if any were saved.
    pub fn settings(&self, key: &str) -> Option<Value> {
        self.get(key).filter(Value::is_object)
    }

    pub fn module_enabled(&self, id: &str) -> bool {
        self.switch(id).unwrap_or(false)
    }

    pub fn set_module_enabled(&self, id: &str, on: bool) -> Result<(), AppError> {
        self.update(|root| {
            let modules = root.entry("modules").or_insert_with(|| Value::Object(Map::new()));
            if !modules.is_object() {
                *modules = Value::Object(Map::new());
            }
            if let Some(m) = modules.as_object_mut() {
                let entry = m.entry(id.to_owned()).or_insert_with(|| Value::Object(Map::new()));
                if let Some(e) = entry.as_object_mut() {
                    e.insert("enabled".to_owned(), Value::Bool(on));
                }
            }
        })
    }

    /// Change the top-level object and save it. The change is kept in memory only if the save worked.
    pub fn update(&self, change: impl FnOnce(&mut Map<String, Value>)) -> Result<(), AppError> {
        self.update_if(|root| {
            change(root);
            true
        })
    }

    /// As [`Config::update`], saving only when `change` says to.
    pub fn update_if(&self, change: impl FnOnce(&mut Map<String, Value>) -> bool) -> Result<(), AppError> {
        let mut data = self.data.lock().map_err(|_| AppError::new(ErrorCode::Internal).because("config lock poisoned"))?;
        // Start from the file as it is now, not from what was read at start-up: `relay-config`'s `Settings` (#656) saves this same
        // file, and a change made from a stale copy would undo whatever it saved since.
        let guard = FileGuard::of(&self.path);
        let _held = guard.lock();
        // Only a missing file falls back to the copy in memory: writing that over a file that cannot be read or parsed would lose it.
        let mut next = match std::fs::read_to_string(&self.path) {
            Ok(text) => serde_json::from_str::<Value>(&text)
                .ok()
                .filter(Value::is_object)
                .ok_or_else(|| AppError::new(ErrorCode::Internal).because("config.json is not a JSON object, so it was not saved over"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => data.clone(),
            Err(e) => return Err(AppError::new(ErrorCode::Internal).because(format!("config.json could not be read: {e}"))),
        };
        if !next.as_object_mut().is_some_and(change) {
            return Ok(());
        }
        write_atomic(&self.path, &next)?;
        guard.wrote();
        *data = next;
        Ok(())
    }
}

fn write_atomic(path: &Path, value: &Value) -> Result<(), AppError> {
    let fail = |what: &str, e: std::io::Error| AppError::new(ErrorCode::Internal).because(format!("config.json: {what}: {e}"));
    let text = serde_json::to_string_pretty(value).map_err(|e| AppError::new(ErrorCode::Internal).because(e))?;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| fail("make the folder", e))?;
    }
    let tmp = temp_path(path);
    write_private(path, &tmp, &text).map_err(|e| fail("write", e))
}

/// Write `text` to `path` through `tmp`, owner-only from the start and flushed to disk before it is renamed over, so a reader
/// never sees half a file and a power cut leaves the old one or the new one.
///
/// # Errors
/// Whatever the filesystem said; `tmp` is removed.
pub fn write_private(path: &Path, tmp: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

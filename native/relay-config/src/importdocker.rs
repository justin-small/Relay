//! Bring the settings of a v2.0 Docker install into this computer's state folder (`app/importdocker.py`, ported by #768).
//!
//! The old `docker-config/` folder is read and never written. config.json, blocklist.txt, recordings/ and panel-firmware/ are
//! copied, rewriting what only made sense inside the container. A second run over the same source changes nothing: the server
//! rewrites and seals config.json after an import, so the source is recognised by a mark kept beside it, not by comparing the
//! two. certs/ and the Caddyfile are not imported: a new certificate is minted, and paired panels keep working (their tokens are
//! in config.json).

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::private;

const CONTAINER_PREFIX: &str = "/app/config";
/// The container's own listening setup: the new install picks its own, so none is carried.
const CONTAINER_ONLY_KEYS: [&str; 4] = ["host", "admin_host", "port", "admin_port"];
const FOLDERS: [&str; 2] = ["recordings", "panel-firmware"];

pub const CERT_SENTENCE: &str = "The old certificate was not imported. Relay made a new one, so each browser that used the \
operator panel warns once more: check the fingerprint shown in Settings matches, then accept it.";
const PULSE_NOTICE: &str = "The saved audio input was set up for the old PulseAudio bridge, so Relay is using this computer's \
default input instead. Pick an input from the list and save to keep your choice.";
const NO_CONFIG: &str = "That folder has no config.json, so it is not a Relay docker-config folder. Pick the old Relay folder, \
or the docker-config folder inside it.";
const SAME_PLACE: &str =
    "The old folder and Relay's own folder are the same place; nothing to import.";
const HAS_OWN: &str = "This Relay already has settings of its own (an API key or admin token). Nothing was changed. To replace \
them, tick \"Replace the settings already on this computer\" and import again; the current file is kept as config.json.before-import.";
/// Which old config.json this install's settings were imported from.
const MARK: &str = "imported-from";
const BACKUP: &str = "config.json.before-import";
const OWN_BLOCKLIST: &str = "This Relay has its own blocklist.txt, so the old one was left out.";

#[derive(Debug)]
pub enum Failure {
    /// The import cannot go ahead; the sentence is for the operator.
    Refused(&'static str),
    /// A file could not be read or written.
    Io(std::io::Error),
}

impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub copied: Vec<String>,
    pub unchanged: Vec<String>,
    pub notes: Vec<String>,
}

fn expand_user(path: &str) -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    match (path.strip_prefix('~'), home) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with(['/', '\\']) => PathBuf::from(home).join(rest.trim_start_matches(['/', '\\'])),
        _ => PathBuf::from(path),
    }
}

/// The docker-config folder for `path`: the folder itself, or an old `Relay` folder that holds it.
pub fn find_source(path: &str) -> Result<PathBuf, Failure> {
    // An empty path would be the folder the server happens to run in.
    if path.is_empty() {
        return Err(Failure::Refused(NO_CONFIG));
    }
    let p = expand_user(path);
    for candidate in [p.clone(), p.join("docker-config")] {
        if candidate.join("config.json").is_file() {
            return Ok(candidate.canonicalize()?);
        }
    }
    Err(Failure::Refused(NO_CONFIG))
}

/// `/app/config/x` is `x`; `None` for any other absolute path (a container path that means nothing here).
fn relative(value: &str) -> Option<String> {
    if value == CONTAINER_PREFIX {
        return Some(String::new());
    }
    if let Some(rest) = value.strip_prefix(CONTAINER_PREFIX).and_then(|r| r.strip_prefix('/')) {
        return Some(rest.to_owned());
    }
    if value.starts_with('/') || value.chars().nth(1) == Some(':') {
        return None;
    }
    Some(value.to_owned())
}

/// Every string under /app/config/ becomes relative to the state folder.
fn rewrite_paths(node: &mut Value) {
    match node {
        Value::Object(o) => o.values_mut().for_each(rewrite_paths),
        Value::Array(a) => a.iter_mut().for_each(rewrite_paths),
        Value::String(s) => {
            if let Some(rest) = s.strip_prefix(CONTAINER_PREFIX).and_then(|r| r.strip_prefix('/')) {
                *s = rest.to_owned();
            }
        }
        _ => {}
    }
}

/// True for a saved device named for the PulseAudio bridge (`app/audio.py` `is_legacy_pulse`).
fn legacy_pulse(selector: Option<&Value>) -> bool {
    let name = selector.and_then(Value::as_str).unwrap_or("").trim().to_lowercase();
    name.starts_with("pulseaudio:") || ["alsa: pulse", "alsa: default", "pulse", "default"].contains(&name.as_str())
}

/// A path setting made relative, or `default` when it is empty or points outside the old folder.
fn path_setting(value: Option<&Value>, default: &str) -> Value {
    let given = value.and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(default);
    json!(relative(given).filter(|s| !s.is_empty()).unwrap_or_else(|| default.to_owned()))
}

/// The v2.0 config as this version wants it, plus the notices to show the operator.
pub fn convert_config(old: Map<String, Value>) -> (Map<String, Value>, Vec<String>) {
    let mut notes = Vec::new();
    let mut value = Value::Object(old);
    rewrite_paths(&mut value);
    let Value::Object(mut cfg) = value else { return (Map::new(), notes) };
    for key in CONTAINER_ONLY_KEYS {
        cfg.shift_remove(key);
    }
    let blocklist = path_setting(cfg.get("blocklist_file"), "blocklist.txt");
    cfg.insert("blocklist_file".into(), blocklist);
    if let Some(Value::Object(recording)) = cfg.get_mut("recording") {
        let dir = path_setting(recording.get("dir"), "recordings");
        recording.insert("dir".into(), dir);
    }
    if legacy_pulse(cfg.get("audio_device")) {
        cfg.insert("audio_device".into(), Value::Null);
        notes.push(PULSE_NOTICE.to_owned());
    }
    (cfg, notes)
}

fn same(a: &Path, b: &Path) -> bool {
    matches!((std::fs::read(a), std::fs::read(b)), (Ok(x), Ok(y)) if x == y)
}

fn has_own_settings(cfg: &Value) -> bool {
    ["openai_api_key", "admin_token"].iter().any(|k| cfg.get(k).and_then(Value::as_str).is_some_and(|v| !v.trim().is_empty()))
}

/// Every plain file under `base`, links neither followed nor copied.
fn files_under(base: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(base)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            files_under(&entry.path(), out)?;
        } else if kind.is_file() {
            out.push(entry.path());
        }
    }
    Ok(())
}

/// Stable enough to know a repeat import by; a mark that no longer matches only brings back the offer to replace.
fn mark_of(text: &str) -> String {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// The first `config.json.before-import` name not taken, so an earlier copy is never written over.
fn backup_path(dir: &Path) -> Option<PathBuf> {
    std::iter::once(dir.join(BACKUP))
        .chain((2..100).map(|n| dir.join(format!("{BACKUP}.{n}"))))
        .find(|p| !p.exists())
}

/// Put `new_cfg` in place of this install's config.json, unless it was imported from this source already.
fn write_config(
    new_cfg: &Value,
    mark: &str,
    config_path: &Path,
    dst: &Path,
    replace: bool,
    report: &mut Report,
) -> Result<(), Failure> {
    let wanted = serde_json::to_string_pretty(new_cfg).map_err(std::io::Error::other)?;
    let mark_path = dst.join(MARK);
    let current = config_path.exists().then(|| {
        std::fs::read_to_string(config_path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .unwrap_or_else(|| json!({}))
    });
    let imported_before = current.is_some()
        && !replace
        && std::fs::read_to_string(&mark_path).is_ok_and(|m| m.trim() == mark);
    if imported_before || current.as_ref() == Some(new_cfg) {
        report.unchanged.push("config.json".into());
    } else {
        if current.as_ref().is_some_and(has_own_settings) {
            if !replace {
                return Err(Failure::Refused(HAS_OWN));
            }
            let backup = backup_path(dst)
                .ok_or_else(|| std::io::Error::other("too many copies of config.json"))?;
            private::write_private(
                &backup,
                &relay_core::config::temp_path(&backup),
                &std::fs::read_to_string(config_path)?,
            )?;
            let name = backup.file_name().map_or_default(|n| n.to_string_lossy());
            report.notes.push(format!(
                "The settings that were on this computer are kept as {name}."
            ));
        }
        private::write_private(
            config_path,
            &relay_core::config::temp_path(config_path),
            &wanted,
        )?;
        report.copied.push("config.json".into());
    }
    private::write_private(&mark_path, &relay_core::config::temp_path(&mark_path), mark)?;
    Ok(())
}

/// Copy a docker-config folder beside `config_path` (this install's config.json). `packaged_blocklist` is the list Relay ships.
///
/// Unless `replace` is set, refuses to replace a config.json that holds a key or token of its own and was not imported from this
/// source; with it, that file is first kept as `config.json.before-import`.
pub fn import_from(
    source: &str,
    config_path: &Path,
    packaged_blocklist: &Path,
    replace: bool,
) -> Result<Report, Failure> {
    let src = find_source(source)?;
    let dst = config_path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    if dst.canonicalize().is_ok_and(|d| d == src) {
        return Err(Failure::Refused(SAME_PLACE));
    }
    let mut report = Report::default();

    let text = std::fs::read_to_string(src.join("config.json")).map_err(|_| Failure::Refused("config.json could not be read as settings."))?;
    let old = match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(o)) => o,
        Ok(_) => return Err(Failure::Refused("config.json is not a Relay settings file.")),
        Err(_) => return Err(Failure::Refused("config.json could not be read as settings.")),
    };
    let (new_cfg, notes) = convert_config(old);
    report.notes = notes;
    private::make_private_dir(dst)?;
    write_config(
        &Value::Object(new_cfg),
        &mark_of(&text),
        config_path,
        dst,
        replace,
        &mut report,
    )?;

    // The blocklist: replace the packaged copy Relay seeds on first run, never one the operator edited since.
    let (from, to) = (src.join("blocklist.txt"), dst.join("blocklist.txt"));
    if from.is_file() {
        if same(&from, &to) {
            report.unchanged.push("blocklist.txt".into());
        } else if !to.exists() || same(packaged_blocklist, &to) {
            std::fs::copy(&from, &to)?;
            report.copied.push("blocklist.txt".into());
        } else {
            report.notes.push(OWN_BLOCKLIST.to_owned());
        }
    }

    // Folders merge: a file already there is kept, so a second run adds nothing and loses nothing.
    for name in FOLDERS {
        let base = src.join(name);
        if !base.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        files_under(&base, &mut files)?;
        files.sort();
        let mut added = 0;
        for file in files {
            let Ok(rest) = file.strip_prefix(&base) else { continue };
            let target = dst.join(name).join(rest);
            if target.exists() {
                continue;
            }
            if let Some(parent) = target.parent() {
                private::make_private_dir(parent)?;
            }
            std::fs::copy(&file, &target)?;
            added += 1;
        }
        if added > 0 {
            report.copied.push(format!("{name}/ ({added} files)"));
        } else {
            report.unchanged.push(format!("{name}/"));
        }
    }

    report.notes.push(CERT_SENTENCE.to_owned());
    Ok(report)
}

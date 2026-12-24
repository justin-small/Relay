//! The helper's settings file: where Relay is, who it is, and where ProPresenter's API listens.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// `ws://host:port` or `wss://host` of Relay.
    #[serde(default)]
    pub relay_url: String,
    #[serde(default)]
    pub helper_id: String,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub name: String,
    /// SHA-256 fingerprint of the certificate a `wss://` Relay must present; empty means the public roots decide.
    #[serde(default)]
    pub tls_pin: String,
    /// SHA-256 of that certificate's public key, learned from Relay over a connection the pin vouched for. A certificate with the
    /// same key is trusted too: Relay's next one, or the one its spare presents.
    #[serde(default)]
    pub tls_key: String,
    /// Where else this Relay may answer (its spare, the address the two share), as `address:port`, told by Relay itself. Tried
    /// when `relay_url` does not answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<String>,
    #[serde(default)]
    pub propresenter: ProPresenterConfig,
    #[serde(default)]
    pub reaper: ReaperConfig,
    #[serde(default)]
    pub ableton: AbletonConfig,
    #[serde(default)]
    pub music: MusicConfig,
}

/// Whether Relay may control Spotify and Apple Music here; turned on by `relay-helper music on`, on this computer only.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MusicConfig {
    #[serde(default)]
    pub enabled: bool,
}

/// What the `ableton` capability may open and where Live's control script listens. Set on this computer only; the
/// capability is offered once `enabled` (any `relay-helper ableton` command turns it on).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AbletonConfig {
    #[serde(default)]
    pub enabled: bool,
    /// The folder Sets are opened from; empty means Relay can start and control Live but not open a Set.
    #[serde(default)]
    pub sets: String,
    /// Empty for Live where it is normally installed.
    #[serde(default)]
    pub program: String,
    /// The loopback port of Live's control script; 0 means the default.
    #[serde(default)]
    pub port: u16,
}

/// Where the `reaper` capability may write, what a new project starts from and what opens it. Set on this computer only.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReaperConfig {
    #[serde(default)]
    pub projects: String,
    #[serde(default)]
    pub template: String,
    /// Empty for REAPER where it is normally installed.
    #[serde(default)]
    pub program: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProPresenterConfig {
    #[serde(default = "default_host")]
    pub api_host: String,
    /// The port in ProPresenter's Network settings; 0 means not set yet.
    #[serde(default)]
    pub api_port: u16,
}

fn default_host() -> String {
    "127.0.0.1".to_string()
}

impl Default for ProPresenterConfig {
    fn default() -> Self {
        ProPresenterConfig { api_host: default_host(), api_port: 0 }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Config, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{} is not valid: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(format!("cannot read {}: {e}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        restrict(path);
        Ok(())
    }
}

/// Held by the one running helper for a settings file: two would take the same connection from each other for ever.
/// `None` when another process has it. Dropping it, or the process ending, lets go.
pub fn lock(settings: &Path) -> Result<Option<std::fs::File>, String> {
    let path = settings.with_extension("lock");
    let cannot = |e: std::io::Error| format!("cannot use {}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(cannot)?;
    }
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(cannot)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(cannot(e)),
    }
}

#[cfg(unix)]
fn restrict(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict(_path: &Path) {}

/// Where the settings live: the OS's per-user application data folder.
pub fn default_path() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    };
    base.unwrap_or_else(|| PathBuf::from(".")).join("Relay Helper").join("helper.json")
}

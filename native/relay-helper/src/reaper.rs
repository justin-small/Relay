//! The `reaper` capability (#711): make service project folders and `.RPP` files on the computer that runs REAPER, and open
//! them there. Relay sends only a project's name; the folder, the template and the program are set on this computer, so
//! nothing Relay says can point outside the folder the operator chose.

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};

use crate::capability::{CallFuture, Capability};
use crate::config::ReaperConfig;

const MAX_NAME: usize = 100;
const MAX_TEMPLATE: u64 = 16 * 1024 * 1024;
const MAX_LISTED: usize = 1000;
/// What a project starts as with no template.
const EMPTY_PROJECT: &[u8] = b"<REAPER_PROJECT 0.1 \"7.0\" 0\n>\n";

const NOT_SET: &str = "No project folder is set on the REAPER computer. Run: relay-helper reaper --projects <folder>";
const NO_FOLDER: &str = "The project folder is not there on the REAPER computer.";
const NOT_WRITTEN: &str = "The project could not be written on the REAPER computer.";
const BAD_NAME: &str = "That is not a project name the REAPER computer accepts.";
const OUTSIDE: &str = "That project folder leads outside the chosen folder.";
const NO_PROJECT: &str = "That project has not been created yet.";
const NO_REAPER: &str = "REAPER was not found on the REAPER computer.";

/// Starts REAPER with a project; a test stands in for it.
pub trait Launcher: Send + Sync {
    fn launch(&self, program: &str, project: &Path) -> Result<(), String>;
}

pub struct SystemLauncher;

impl Launcher for SystemLauncher {
    fn launch(&self, program: &str, project: &Path) -> Result<(), String> {
        let ok = if cfg!(target_os = "macos") {
            let app = if program.is_empty() { "REAPER" } else { program };
            std::process::Command::new("open").arg("-a").arg(app).arg(project).status().is_ok_and(|s| s.success())
        } else {
            let default = if cfg!(windows) { r"C:\Program Files\REAPER (x64)\reaper.exe" } else { "reaper" };
            let exe = if program.is_empty() { default } else { program };
            std::process::Command::new(exe).arg(project).spawn().is_ok()
        };
        if ok { Ok(()) } else { Err(NO_REAPER.to_string()) }
    }
}

pub struct Reaper {
    config: ReaperConfig,
    launcher: Arc<dyn Launcher>,
}

/// A name that is one folder, on every system.
pub fn safe_project(name: &str) -> Result<&str, String> {
    let ok = !name.is_empty()
        && name.chars().count() <= MAX_NAME
        && name.trim() == name
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'));
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    if ok && !device { Ok(name) } else { Err(BAD_NAME.to_string()) }
}

impl Reaper {
    pub fn new(config: ReaperConfig, launcher: Arc<dyn Launcher>) -> Self {
        Self { config, launcher }
    }

    fn base(&self) -> Result<PathBuf, String> {
        if self.config.projects.is_empty() {
            return Err(NOT_SET.to_string());
        }
        let base = fs::canonicalize(&self.config.projects).map_err(|_| NO_FOLDER.to_string())?;
        if base.is_dir() { Ok(base) } else { Err(NO_FOLDER.to_string()) }
    }

    /// The project's folder, which must really be inside the chosen one (a link could lead elsewhere).
    fn folder(base: &Path, name: &str) -> Result<PathBuf, String> {
        let dir = base.join(safe_project(name)?);
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(_) => return Err(NOT_WRITTEN.to_string()),
        }
        let real = fs::canonicalize(&dir).map_err(|_| NOT_WRITTEN.to_string())?;
        if real.starts_with(base) { Ok(real) } else { Err(OUTSIDE.to_string()) }
    }

    fn template(&self) -> Result<Vec<u8>, String> {
        if self.config.template.is_empty() {
            return Ok(EMPTY_PROJECT.to_vec());
        }
        const UNREADABLE: &str = "The project template could not be read on the REAPER computer.";
        let file = fs::File::open(&self.config.template).map_err(|_| UNREADABLE.to_string())?;
        let mut out = Vec::new();
        file.take(MAX_TEMPLATE + 1).read_to_end(&mut out).map_err(|_| UNREADABLE.to_string())?;
        if out.len() as u64 > MAX_TEMPLATE { Err("The project template is too large.".to_string()) } else { Ok(out) }
    }

    /// Make the folder and project. An existing project is left alone unless `replace`, which keeps the old file beside it.
    pub fn create(&self, name: &str, replace: bool) -> Result<Value, String> {
        let base = self.base()?;
        let body = self.template()?;
        let dir = Self::folder(&base, name)?;
        let project = dir.join(format!("{name}.RPP"));
        if project.symlink_metadata().is_ok() {
            if !replace {
                return Ok(json!({"created": false, "exists": true}));
            }
            let kept = (1..1000)
                .map(|n| dir.join(format!("{name} (before replace {n}).RPP")))
                .find(|p| p.symlink_metadata().is_err())
                .ok_or_else(|| NOT_WRITTEN.to_string())?;
            fs::rename(&project, kept).map_err(|_| NOT_WRITTEN.to_string())?;
        }
        // create_new: never over a file that appeared since.
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&project).map_err(|_| NOT_WRITTEN.to_string())?;
        file.write_all(&body).map_err(|_| NOT_WRITTEN.to_string())?;
        Ok(json!({"created": true, "exists": false}))
    }

    fn project(&self, base: &Path, name: &str) -> Option<PathBuf> {
        let project = base.join(safe_project(name).ok()?).join(format!("{name}.RPP"));
        let real = fs::canonicalize(project).ok()?;
        (real.starts_with(base) && real.is_file()).then_some(real)
    }

    pub fn open(&self, name: &str) -> Result<Value, String> {
        let base = self.base()?;
        let project = self.project(&base, safe_project(name)?).ok_or_else(|| NO_PROJECT.to_string())?;
        self.launcher.launch(&self.config.program, &project)?;
        Ok(json!({"opened": true}))
    }

    /// The names that have a project.
    pub fn list(&self) -> Result<Value, String> {
        let base = self.base()?;
        let entries = fs::read_dir(&base).map_err(|_| NO_FOLDER.to_string())?;
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| self.project(&base, n).is_some())
            .collect();
        // Names start with the date, so the newest are kept.
        names.sort_unstable_by(|a, b| b.cmp(a));
        names.truncate(MAX_LISTED);
        Ok(json!({"projects": names}))
    }
}

impl Capability for Reaper {
    fn id(&self) -> &'static str {
        "reaper"
    }
    fn version(&self) -> u32 {
        1
    }
    fn label(&self) -> &'static str {
        "REAPER: make, list and open projects"
    }
    fn ops(&self) -> &'static [&'static str] {
        &["create", "list", "open"]
    }
    fn call<'a>(&'a self, op: &'a str, args: Value) -> CallFuture<'a> {
        let this = Self::new(self.config.clone(), Arc::clone(&self.launcher));
        let op = op.to_string();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let name = args["name"].as_str().unwrap_or("");
                match op.as_str() {
                    "create" => this.create(name, args["replace"].as_bool().unwrap_or(false)),
                    "list" => this.list(),
                    "open" => this.open(name),
                    _ => Err("This helper cannot do that.".to_string()),
                }
            })
            .await
            .unwrap_or_else(|_| Err(NOT_WRITTEN.to_string()))
        })
    }
}

impl std::fmt::Debug for Reaper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reaper").finish_non_exhaustive()
    }
}

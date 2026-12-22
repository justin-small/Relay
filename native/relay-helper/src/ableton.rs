//! The `ableton` capability: open, start and quit Ableton Live on the computer that runs it, list its Sets, and pass a fixed
//! set of operations to Relay's control script inside Live. Live has no network API of its own: a Python script it loads
//! (`tools/ableton-spike/RelaySpike`) listens on this computer's loopback, and the helper is the only thing that speaks to
//! it. Relay sends a Set's name, never a path, and an operation name with arguments the helper checks and rebuilds, so
//! nothing Relay says reaches Live's script as it was written.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::capability::{CallFuture, Capability};
use crate::config::AbletonConfig;
use crate::reaper::safe_project;

/// Where the control script listens when no port is chosen.
pub const DEFAULT_PORT: u16 = 39200;
const MAX_REPLY: u64 = 1024 * 1024;
const MAX_LISTED: usize = 1000;
/// Sets sit in `<Name> Project/<Name>.als`; three folders down is more than Live makes.
const MAX_DEPTH: usize = 3;
const CONNECT: Duration = Duration::from_secs(2);
const ANSWER: Duration = Duration::from_secs(5);
/// How long `quit` waits for Live to be gone, inside the hub's 30 second limit for a call.
const QUIT_WAIT: Duration = Duration::from_secs(15);
const QUIT_STEP: Duration = Duration::from_millis(250);

const NO_BRIDGE: &str = "Live is not answering on this computer. Open Live and choose the Relay script under Settings, Tempo & MIDI, Control Surface.";
const BRIDGE_FAILED: &str = "Live could not do that.";
const NOT_SET: &str = "No Sets folder is chosen on the Live computer. Run: relay-helper ableton --sets <folder>";
const NO_FOLDER: &str = "The Sets folder is not there on the Live computer.";
const NO_SET: &str = "That Set was not found on the Live computer.";
const NO_LIVE: &str = "Ableton Live was not found on the Live computer.";
const BAD_ARGS: &str = "Live was not given what it needs for that.";
const UNSUPPORTED: &str = "This helper cannot do that.";
const ASKING: &str = "Live is asking something on its own screen, most likely whether to save. Answer it there.";

/// What the helper does to the Live program itself; a test stands in for it.
pub trait Live: Send + Sync {
    fn running(&self) -> bool;
    /// Starts Live, with a Set if one is given.
    fn launch(&self, program: &str, set: Option<&Path>) -> Result<(), String>;
    /// Asks Live to close the way its menu does, so it can ask about unsaved work. Never forces it.
    fn quit(&self) -> Result<(), String>;
}

pub struct SystemLive;

fn succeeded(command: &mut std::process::Command) -> bool {
    command.output().is_ok_and(|o| o.status.success())
}

/// The newest entry of `dir` whose name starts with `prefix` and ends with `suffix`.
fn newest(dir: &Path, prefix: &str, suffix: &str) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with(prefix) && n.ends_with(suffix)))
        .map(|e| e.path())
        .collect();
    found.sort();
    found.pop()
}

impl Live for SystemLive {
    fn running(&self) -> bool {
        if cfg!(target_os = "macos") {
            succeeded(std::process::Command::new("pgrep").args(["-x", "Live"]))
        } else if cfg!(windows) {
            std::process::Command::new("tasklist")
                .args(["/FI", "IMAGENAME eq Ableton Live*", "/NH"])
                .output()
                .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("Ableton Live"))
        } else {
            false
        }
    }

    fn launch(&self, program: &str, set: Option<&Path>) -> Result<(), String> {
        if cfg!(target_os = "macos") {
            let app = if program.is_empty() { newest(Path::new("/Applications"), "Ableton Live", ".app").ok_or_else(|| NO_LIVE.to_string())? } else { PathBuf::from(program) };
            let mut open = std::process::Command::new("open");
            open.arg("-a").arg(app);
            if let Some(set) = set {
                open.arg(set);
            }
            if succeeded(&mut open) { Ok(()) } else { Err(NO_LIVE.to_string()) }
        } else if cfg!(windows) {
            let exe = if program.is_empty() {
                let live = newest(Path::new(r"C:\ProgramData\Ableton"), "Live", "").ok_or_else(|| NO_LIVE.to_string())?;
                newest(&live.join("Program"), "Ableton Live", ".exe").ok_or_else(|| NO_LIVE.to_string())?
            } else {
                PathBuf::from(program)
            };
            let mut start = std::process::Command::new(exe);
            if let Some(set) = set {
                start.arg(set);
            }
            start.spawn().map(drop).map_err(|_| NO_LIVE.to_string())
        } else {
            Err(NO_LIVE.to_string())
        }
    }

    fn quit(&self) -> Result<(), String> {
        let ok = if cfg!(target_os = "macos") {
            // Without this, osascript stays until someone answers Live's "save changes?" box, past any caller's limit.
            succeeded(std::process::Command::new("osascript").args(["-e", "ignoring application responses", "-e", "tell application id \"com.ableton.live\" to quit", "-e", "end ignoring"]))
        } else if cfg!(windows) {
            succeeded(std::process::Command::new("taskkill").args(["/IM", "Ableton Live*.exe"]))
        } else {
            false
        };
        if ok { Ok(()) } else { Err(ASKING.to_string()) }
    }
}

pub struct Ableton {
    config: AbletonConfig,
    live: Arc<dyn Live>,
    quit_wait: Duration,
}

/// One folder or file name inside the Sets folder, on every system.
fn safe_part(name: &str) -> bool {
    safe_project(name).is_ok()
}

fn is_set(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("als"))
}

fn walk(dir: &Path, rel: &[String], out: &mut Vec<String>) {
    if rel.len() > MAX_DEPTH || out.len() >= MAX_LISTED {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let Ok(name) = e.file_name().into_string() else { continue };
        // Live keeps its own copies in `Backup`; a link could lead anywhere, so none is followed.
        if !safe_part(&name) || name == "Backup" {
            continue;
        }
        let Ok(kind) = e.file_type() else { continue };
        let mut here = rel.to_vec();
        here.push(name.clone());
        if kind.is_dir() {
            walk(&e.path(), &here, out);
        } else if kind.is_file() && is_set(&name) && out.len() < MAX_LISTED {
            out.push(here.join("/"));
        }
    }
}

/// Which operations may go to Live's script, and the arguments rebuilt from what Relay sent, so only known keys of the
/// right kind get there.
pub fn clean_args(op: &str, a: &Value) -> Result<Value, String> {
    let bad = || BAD_ARGS.to_string();
    let number = |k: &str, low: f64, high: f64| a[k].as_f64().filter(|v| v.is_finite() && (low..=high).contains(v)).ok_or_else(bad);
    let index = |k: &str| a[k].as_u64().filter(|v| *v < 10_000).ok_or_else(bad);
    let text = |k: &str, most: usize| {
        let t = a[k].as_str().map_or("", str::trim);
        if t.is_empty() || t.chars().count() > most || t.chars().any(char::is_control) { Err(bad()) } else { Ok(t.to_string()) }
    };
    match op {
        "ping" | "info" | "song" | "tracks" | "scenes" | "cues" | "snapshot" | "play" | "stop" | "stop_all" => Ok(json!({})),
        "set_tempo" => Ok(json!({"bpm": number("bpm", 20.0, 999.0)?})),
        "fire_scene" => Ok(json!({"index": index("index")?})),
        "set_mixer" => {
            let mut out = serde_json::Map::new();
            out.insert("track".into(), json!(index("track")?));
            for (key, low, high) in [("volume", 0.0, 1.0), ("pan", -1.0, 1.0)] {
                if !a[key].is_null() {
                    out.insert(key.into(), json!(number(key, low, high)?));
                }
            }
            for key in ["mute", "solo"] {
                if !a[key].is_null() {
                    out.insert(key.into(), json!(a[key].as_bool().ok_or_else(bad)?));
                }
            }
            Ok(Value::Object(out))
        }
        "add_cue" => Ok(json!({"time": number("time", 0.0, 1_000_000.0)?, "name": text("name", 60)?})),
        "jump_to_cue" if a["time"].is_null() => Ok(json!({"name": text("name", 60)?})),
        "jump_to_cue" => Ok(json!({"name": text("name", 60)?, "time": number("time", 0.0, 1_000_000.0)?})),
        "show_message" => Ok(json!({"text": text("text", 120)?})),
        _ => Err(UNSUPPORTED.to_string()),
    }
}

/// One request to Live's script and its one answer.
async fn ask(port: u16, op: &str, args: &Value) -> Result<Value, String> {
    let port = if port == 0 { DEFAULT_PORT } else { port };
    let no = || NO_BRIDGE.to_string();
    let stream = timeout(CONNECT, TcpStream::connect(("127.0.0.1", port))).await.map_err(|_| no())?.map_err(|_| no())?;
    let (read, mut write) = stream.into_split();
    let mut request = serde_json::to_vec(&json!({"id": 1, "op": op, "args": args})).map_err(|_| BRIDGE_FAILED.to_string())?;
    request.push(b'\n');
    timeout(ANSWER, write.write_all(&request)).await.map_err(|_| no())?.map_err(|_| no())?;
    let mut reader = BufReader::new(read.take(MAX_REPLY));
    let mut line = String::new();
    timeout(ANSWER, reader.read_line(&mut line)).await.map_err(|_| no())?.map_err(|_| no())?;
    let reply: Value = serde_json::from_str(&line).map_err(|_| BRIDGE_FAILED.to_string())?;
    if reply["ok"] == json!(true) {
        return Ok(reply["data"].clone());
    }
    // Only the script's own checks (a `ValueError`) are sentences for an operator; anything else is Live's.
    let said = reply["error"].as_str().and_then(|e| e.strip_prefix("ValueError: ")).filter(|e| e.len() <= 80 && e.chars().all(|c| !c.is_control()));
    Err(said.map_or_else(|| BRIDGE_FAILED.to_string(), |e| format!("Live: {e}.")))
}

impl Ableton {
    pub fn new(config: AbletonConfig, live: Arc<dyn Live>) -> Self {
        Self { config, live, quit_wait: QUIT_WAIT }
    }

    #[must_use]
    pub fn with_quit_wait(mut self, wait: Duration) -> Self {
        self.quit_wait = wait;
        self
    }

    fn base(&self) -> Result<PathBuf, String> {
        if self.config.sets.is_empty() {
            return Err(NOT_SET.to_string());
        }
        let base = fs::canonicalize(&self.config.sets).map_err(|_| NO_FOLDER.to_string())?;
        if base.is_dir() { Ok(base) } else { Err(NO_FOLDER.to_string()) }
    }

    /// A Set's file, only when it is a real `.als` inside the chosen folder.
    fn set(&self, name: &str) -> Result<PathBuf, String> {
        let base = self.base()?;
        let parts: Vec<&str> = name.split('/').collect();
        if parts.len() > MAX_DEPTH + 1 || !parts.iter().all(|p| safe_part(p)) || !parts.last().is_some_and(|p| is_set(p)) {
            return Err(NO_SET.to_string());
        }
        let real = fs::canonicalize(parts.iter().fold(base.clone(), |p, part| p.join(part))).map_err(|_| NO_SET.to_string())?;
        if real.starts_with(&base) && real.is_file() { Ok(real) } else { Err(NO_SET.to_string()) }
    }

    fn list(&self) -> Result<Value, String> {
        let base = self.base()?;
        let mut sets = Vec::new();
        walk(&base, &[], &mut sets);
        sets.sort_unstable();
        Ok(json!({"sets": sets}))
    }

    async fn blocking<T: Send + 'static>(&self, f: impl FnOnce(Arc<dyn Live>) -> T + Send + 'static) -> Result<T, String> {
        let live = Arc::clone(&self.live);
        tokio::task::spawn_blocking(move || f(live)).await.map_err(|_| BRIDGE_FAILED.to_string())
    }

    async fn status(&self) -> Result<Value, String> {
        let running = self.blocking(|live| live.running()).await?;
        let info = if running { ask(self.config.port, "info", &json!({})).await.ok() } else { None };
        Ok(json!({
            "running": running,
            "bridge": info.is_some(),
            "live": info.as_ref().and_then(|i| i["live"].as_str()),
            "set": info.as_ref().and_then(|i| i["set"].as_str()),
            "sets_folder": !self.config.sets.is_empty(),
        }))
    }

    async fn open(&self, name: Option<&str>) -> Result<Value, String> {
        let set = match name {
            Some(n) => Some(self.set(n)?),
            None => None,
        };
        let program = self.config.program.clone();
        self.blocking(move |live| live.launch(&program, set.as_deref())).await??;
        Ok(json!({"opened": true}))
    }

    async fn quit(&self) -> Result<Value, String> {
        if !self.blocking(|live| live.running()).await? {
            return Ok(json!({"closed": false, "running": false}));
        }
        self.blocking(|live| live.quit()).await??;
        // Live goes on closing after it takes the request; a launch before it is gone would only wake the closing one.
        let until = tokio::time::Instant::now() + self.quit_wait;
        while self.blocking(|live| live.running()).await? {
            if tokio::time::Instant::now() >= until {
                return Err(ASKING.to_string());
            }
            tokio::time::sleep(QUIT_STEP).await;
        }
        Ok(json!({"closed": true, "running": false}))
    }
}

impl Capability for Ableton {
    fn id(&self) -> &'static str {
        "ableton"
    }
    fn version(&self) -> u32 {
        1
    }
    fn label(&self) -> &'static str {
        "Ableton Live: open, quit and control"
    }
    fn ops(&self) -> &'static [&'static str] {
        &["status", "launch", "open", "quit", "list", "bridge"]
    }
    fn call<'a>(&'a self, op: &'a str, args: Value) -> CallFuture<'a> {
        Box::pin(async move {
            match op {
                "status" => self.status().await,
                "launch" => self.open(None).await,
                "open" => self.open(Some(args["name"].as_str().unwrap_or(""))).await,
                "quit" => self.quit().await,
                "list" => {
                    let this = Self::new(self.config.clone(), Arc::clone(&self.live));
                    tokio::task::spawn_blocking(move || this.list()).await.unwrap_or_else(|_| Err(BRIDGE_FAILED.to_string()))
                }
                "bridge" => {
                    let inner = args["op"].as_str().unwrap_or("");
                    ask(self.config.port, inner, &clean_args(inner, &args["args"])?).await
                }
                _ => Err(UNSUPPORTED.to_string()),
            }
        })
    }
}

impl std::fmt::Debug for Ableton {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ableton").finish_non_exhaustive()
    }
}

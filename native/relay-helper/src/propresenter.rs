//! The ProPresenter capability: put songs into ProPresenter and reach its network API from the computer it runs on.
//!
//! ProPresenter 22 keeps its library in a database, so a song reaches it by opening the file with the program (it
//! imports it); looks, timers, messages, props and playlists go through its network API, which only listens on
//! this computer's network. Relay cannot reach either from another machine, which is why this helper exists (#497).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::capability::{CallFuture, Capability};
use crate::config::ProPresenterConfig;
use crate::listen::Listen;

/// Files ProPresenter opens as songs.
const EXTENSIONS: &[&str] = &["pro"];
const MAX_FILE: usize = 16 * 1024 * 1024;
const MAX_FILES: usize = 200;
const METHODS: &[&str] = &["GET", "POST", "PUT", "DELETE"];
/// The largest answer of ProPresenter's carried to Relay, as on Relay's own connection to it.
const MAX_ANSWER: u64 = 8 * 1024 * 1024;
const MAX_LOG: u64 = 8 * 1024 * 1024;
/// The newest entries of the CCLI log carried to Relay.
const MAX_LOG_ENTRIES: usize = 5000;
/// ProPresenter's log counts seconds from 2001-01-01 UTC.
const LOG_EPOCH: i64 = 978_307_200;

/// Hands files to the program that opens them. A seam: tests record the paths instead of starting ProPresenter.
pub trait Opener: Send + Sync {
    fn open(&self, files: &[PathBuf]) -> Result<(), String>;

    /// Close the program. Windows only so far.
    fn quit(&self) -> Result<(), String> {
        Err("Closing ProPresenter works on Windows only.".to_string())
    }
}

#[derive(Debug)]
pub struct SystemOpener;

impl Opener for SystemOpener {
    fn open(&self, files: &[PathBuf]) -> Result<(), String> {
        if cfg!(target_os = "macos") {
            let status = crate::child::hidden("open")
                .arg("-a")
                .arg("ProPresenter")
                .args(files)
                .status()
                .map_err(|e| format!("Could not start ProPresenter: {e}"))?;
            if !status.success() {
                return Err("ProPresenter would not open the files (is it installed?).".to_string());
            }
            Ok(())
        } else if cfg!(windows) {
            // `start` opens each file with the program Windows has for .pro: ProPresenter.
            for f in files {
                let status = start(f).map_err(|e| format!("Could not start ProPresenter: {e}"))?;
                if !status.success() {
                    return Err("ProPresenter would not open the file (is it installed?).".to_string());
                }
            }
            answer_import_prompts().map_err(|e| format!("The songs were opened, but ProPresenter's import prompt must be answered by hand: {e}"))?;
            Ok(())
        } else {
            Err("Opening files in ProPresenter works on macOS and Windows only.".to_string())
        }
    }

    #[cfg(windows)]
    fn quit(&self) -> Result<(), String> {
        let status = powershell(include_str!("quit_propresenter.ps1")).status().map_err(|e| format!("Could not close ProPresenter: {e}"))?;
        match status.code() {
            Some(0) => Ok(()),
            Some(3) => Err("Another window covers ProPresenter's quit button. Close ProPresenter by hand.".to_string()),
            _ => Err("ProPresenter did not close. Check its screen.".to_string()),
        }
    }
}

/// What follows `cmd` to open one file. The path is quoted by hand: Rust quotes an argument only when it holds a space,
/// and `cmd` reads an unquoted `&` in a file name as the start of another command.
pub fn start_line(file: &Path) -> String {
    format!("/C start \"\" \"{}\"", file.display())
}

#[cfg(windows)]
fn start(file: &Path) -> std::io::Result<std::process::ExitStatus> {
    use std::os::windows::process::CommandExt;
    crate::child::hidden("cmd").raw_arg(start_line(file)).status()
}

/// ProPresenter for Windows asks which library each import goes to, so someone would have to be at that computer.
/// Press OK for them, in the background: the prompt appears only once ProPresenter is ready.
#[cfg(windows)]
fn answer_import_prompts() -> std::io::Result<()> {
    let mut child = powershell(include_str!("answer_import.ps1")).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// One of the helper's own scripts, run hidden and silent. Nothing from Relay goes into it.
#[cfg(windows)]
fn powershell(script: &str) -> std::process::Command {
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut command = crate::child::hidden("powershell");
    command
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand"])
        .arg(base64::engine::general_purpose::STANDARD.encode(utf16))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
}

#[cfg(not(windows))]
#[allow(clippy::unnecessary_wraps, reason = "the Windows version can fail")]
fn answer_import_prompts() -> std::io::Result<()> {
    Ok(())
}

#[cfg(not(windows))]
fn start(file: &Path) -> std::io::Result<std::process::ExitStatus> {
    crate::child::hidden("cmd").arg(start_line(file)).status()
}

pub struct ProPresenter {
    config: ProPresenterConfig,
    opener: Arc<dyn Opener>,
    scratch: PathBuf,
    listen: Listen,
    ccli_log: Option<PathBuf>,
}

#[derive(Deserialize)]
struct FileArg {
    name: String,
    data_b64: String,
}

impl ProPresenter {
    pub fn new(config: ProPresenterConfig, opener: Arc<dyn Opener>, scratch: PathBuf) -> Self {
        ProPresenter { config, opener, scratch, listen: Listen::default(), ccli_log: default_ccli_log() }
    }

    /// Read the CCLI log from somewhere else: tests.
    #[must_use]
    pub fn with_ccli_log(mut self, path: PathBuf) -> Self {
        self.ccli_log = Some(path);
        self
    }

    fn base(&self) -> Result<String, String> {
        if self.config.api_port == 0 {
            return Err("Set ProPresenter's network port in the helper's settings first.".to_string());
        }
        Ok(format!("http://{}:{}", self.config.api_host, self.config.api_port))
    }

    async fn status(&self) -> Result<Value, String> {
        let Ok(base) = self.base() else {
            return Ok(json!({"api_configured": false, "api_reachable": false}));
        };
        match http(&format!("{base}/version"), "GET", None).await {
            Ok(Answer { status: 200, body, .. }) => Ok(json!({"api_configured": true, "api_reachable": true, "version": serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null)})),
            _ => Ok(json!({"api_configured": true, "api_reachable": false})),
        }
    }

    async fn api(&self, args: Value) -> Result<Value, String> {
        let method = args.get("method").and_then(Value::as_str).unwrap_or("GET").to_ascii_uppercase();
        if !METHODS.contains(&method.as_str()) {
            return Err(format!("The ProPresenter API call method must be one of {}.", METHODS.join(", ")));
        }
        let path = args.get("path").and_then(Value::as_str).unwrap_or("");
        // `/version` sits outside `/v1/` and only reads.
        if !(method == "GET" && path == "/version") {
            check_api_path(path)?;
        }
        let body = match args.get("body") {
            None | Some(Value::Null) => None,
            Some(v) => Some(serde_json::to_string(v).map_err(|e| e.to_string())?),
        };
        let answer = http(&format!("{}{path}", self.base()?), &method, body).await?;
        // As bytes: an answer may be a picture (a thumbnail).
        Ok(json!({"status": answer.status, "content_type": answer.content_type, "body_b64": base64::engine::general_purpose::STANDARD.encode(&answer.body)}))
    }

    /// Open ProPresenter's status stream for Relay: `next` then hands over what it says.
    async fn listen(&self, args: Value) -> Result<Value, String> {
        let paths: Vec<String> = serde_json::from_value(args.get("paths").cloned().unwrap_or(Value::Null)).map_err(|_| "listen needs a list of paths.".to_string())?;
        self.listen.open(format!("{}/v1/status/updates", self.base()?), &paths).await
    }

    async fn open_files(&self, args: Value) -> Result<Value, String> {
        let files: Vec<FileArg> = serde_json::from_value(args.get("files").cloned().unwrap_or(Value::Null))
            .map_err(|_| "open_files needs a list of files, each with a name and data_b64.".to_string())?;
        if files.is_empty() {
            return Err("open_files needs at least one file.".to_string());
        }
        if files.len() > MAX_FILES {
            return Err(format!("At most {MAX_FILES} files at a time."));
        }
        let dir = self.scratch.join(uuid::Uuid::new_v4().to_string());
        tokio::fs::create_dir_all(&dir).await.map_err(|e| format!("Cannot make a folder for the files: {e}"))?;
        let mut unfinished = Scratch(Some(dir.clone()));
        let mut paths = Vec::new();
        for f in &files {
            let name = safe_name(&f.name)?;
            let data = base64::engine::general_purpose::STANDARD.decode(f.data_b64.as_bytes()).map_err(|_| format!("'{}' is not valid base64.", f.name))?;
            if data.len() > MAX_FILE {
                return Err(format!("'{}' is larger than {} MB.", f.name, MAX_FILE / 1024 / 1024));
            }
            let path = dir.join(&name);
            tokio::fs::write(&path, &data).await.map_err(|e| format!("Cannot write '{name}': {e}"))?;
            paths.push(path);
        }
        // ProPresenter copies a song into its own library when it opens it; the file is not needed after that. Set going
        // before it is asked to open them, so a failure there also leaves them for a while: an import may be half done.
        unfinished.0 = None;
        let cleanup = dir.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(600)).await;
            let _ = tokio::fs::remove_dir_all(cleanup).await;
        });
        let opener = Arc::clone(&self.opener);
        let to_open = paths.clone();
        tokio::task::spawn_blocking(move || opener.open(&to_open)).await.map_err(|e| e.to_string())??;
        Ok(json!({"opened": paths.len()}))
    }
}

/// Where ProPresenter keeps its own list of the songs it showed, for CCLI reporting.
fn default_ccli_log() -> Option<PathBuf> {
    let (var, rest) = if cfg!(target_os = "macos") {
        ("HOME", "Library/Application Support/RenewedVision/ProPresenter/CCLIData.json")
    } else if cfg!(windows) {
        ("LOCALAPPDATA", "RenewedVision/ProPresenter/Logs/CCLIData.txt")
    } else {
        return None;
    };
    std::env::var_os(var).map(|base| PathBuf::from(base).join(rest))
}

/// The log's songs as `{entries: [{title, ccli, at}]}`, newest first, `at` in Unix seconds. Read only.
fn read_ccli_log(path: Option<&Path>) -> Result<Value, String> {
    use std::io::Read;
    const UNREADABLE: &str = "ProPresenter's CCLI log could not be read.";
    let path = path.ok_or("Reading the CCLI log works on macOS and Windows only.")?;
    let file = std::fs::File::open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound { "ProPresenter has not written a CCLI log on this computer." } else { UNREADABLE }
    })?;
    let mut data = Vec::new();
    file.take(MAX_LOG + 1).read_to_end(&mut data).map_err(|_| UNREADABLE)?;
    if data.len() as u64 > MAX_LOG {
        return Err("ProPresenter's CCLI log is too large to read.".to_string());
    }
    if data.iter().all(u8::is_ascii_whitespace) {
        return Ok(json!({"entries": []}));
    }
    let log: Value = serde_json::from_slice(&data).map_err(|_| UNREADABLE)?;
    let lists: Vec<&Vec<Value>> = ["pending", "processing", "processed"].iter().filter_map(|k| log[*k].as_array()).collect();
    if lists.is_empty() {
        return Err(UNREADABLE.to_string());
    }
    let mut entries: Vec<(i64, i64, String)> = lists
        .into_iter()
        .flatten()
        .filter_map(|e| {
            #[allow(clippy::cast_possible_truncation, reason = "a time of day in seconds; a silly value saturates")]
            let at = (e["date"].as_f64()? as i64).saturating_add(LOG_EPOCH);
            let title: String = e["title"].as_str().unwrap_or("").chars().take(200).collect();
            Some((at, e["song"]["ccliNumber"].as_i64().unwrap_or(0).max(0), title))
        })
        .collect();
    entries.sort_unstable_by(|a, b| b.cmp(a));
    entries.truncate(MAX_LOG_ENTRIES);
    Ok(json!({"entries": entries.into_iter().map(|(at, ccli, title)| json!({"title": title, "ccli": ccli, "at": at})).collect::<Vec<_>>()}))
}

/// A folder of files still being written: removed unless it is finished.
struct Scratch(Option<PathBuf>);

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(dir) = self.0.take() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// A file name that is one plain `.pro` name: no folders, no dots at the start, an extension ProPresenter imports.
pub fn safe_name(name: &str) -> Result<String, String> {
    let bad = name.is_empty() || name.len() > 200 || name.starts_with('.') || name.contains(['/', '\\', '\0', ':', '"', '%']) ||name.chars().any(char::is_control);
    if bad {
        return Err(format!("'{name}' is not a file name the helper will write."));
    }
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!("'{name}' is not a kind of file the helper opens in ProPresenter (.pro only)."));
    }
    Ok(name.to_string())
}

/// Only ProPresenter's versioned API, and only a plain path: the helper must not become a way to reach other
/// services on this computer.
pub fn check_api_path(path: &str) -> Result<(), String> {
    let ok = path.starts_with("/v1/")
        && !path.contains("..")
        && !path.contains("//")
        && !path.contains('#')
        && !path.contains('@')
        && path.chars().all(|c| c.is_ascii_graphic());
    if ok {
        Ok(())
    } else {
        Err("A ProPresenter API path must start with /v1/ and be a plain path.".to_string())
    }
}

struct Answer {
    status: u16,
    content_type: Option<String>,
    body: Vec<u8>,
}

async fn http(url: &str, method: &str, body: Option<String>) -> Result<Answer, String> {
    let (url, method) = (url.to_string(), method.to_string());
    tokio::task::spawn_blocking(move || {
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).http_status_as_error(false).build().into();
        let mut req = ureq::http::Request::builder().method(method.as_str()).uri(&url);
        if body.is_some() {
            req = req.header("Content-Type", "application/json");
        }
        let req = req.body(body.unwrap_or_default()).map_err(|_| "That is not a valid ProPresenter API call.".to_string())?;
        let mut resp = agent.run(req).map_err(|_| "ProPresenter's network API did not answer.".to_string())?;
        let status = resp.status().as_u16();
        let content_type = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_string);
        let body = resp.body_mut().with_config().limit(MAX_ANSWER).read_to_vec().map_err(|_| "ProPresenter's answer could not be read.".to_string())?;
        Ok(Answer { status, content_type, body })
    })
    .await
    .map_err(|e| e.to_string())?
}

impl Capability for ProPresenter {
    fn id(&self) -> &'static str {
        "propresenter"
    }
    fn version(&self) -> u32 {
        3
    }
    fn label(&self) -> &'static str {
        if cfg!(windows) {
            "ProPresenter: import songs, read its CCLI log, use its network API, close it"
        } else {
            "ProPresenter: import songs, read its CCLI log, use its network API"
        }
    }
    fn ops(&self) -> &'static [&'static str] {
        // Relay offers what a helper lists, so `quit` is listed only where it works.
        if cfg!(windows) {
            &["status", "open_files", "ccli_log", "api", "listen", "next", "quit"]
        } else {
            &["status", "open_files", "ccli_log", "api", "listen", "next"]
        }
    }
    fn call<'a>(&'a self, op: &'a str, args: Value) -> CallFuture<'a> {
        Box::pin(async move {
            match op {
                "status" => self.status().await,
                "open_files" => self.open_files(args).await,
                "ccli_log" => {
                    let path = self.ccli_log.clone();
                    tokio::task::spawn_blocking(move || read_ccli_log(path.as_deref())).await.map_err(|e| e.to_string())?
                }
                "api" => self.api(args).await,
                "listen" => self.listen(args).await,
                "next" => self.listen.next(args.get("stream").and_then(Value::as_str).unwrap_or("")).await,
                "quit" => {
                    let opener = Arc::clone(&self.opener);
                    tokio::task::spawn_blocking(move || opener.quit()).await.map_err(|e| e.to_string())??;
                    Ok(json!({"closed": true}))
                }
                _ => Err(format!("Unknown operation '{op}'.")),
            }
        })
    }
}

impl std::fmt::Debug for ProPresenter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProPresenter").field("scratch", &self.scratch).finish_non_exhaustive()
    }
}

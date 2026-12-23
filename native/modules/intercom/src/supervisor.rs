//! Runs livekit-server for the intercom and keeps it running while the module is on (`livekit.py`'s `Supervisor`, #238).
//!
//! The binary is `RELAY_LIVEKIT`, else the path in the settings, else the copy in Relay's state folder, else (on a Mac) Homebrew's. Where LiveKit
//! publishes a download, the folder's copy is fetched on first start (`download.rs`). Signalling is bound to 127.0.0.1 only; media goes to one UDP and one TCP port. The API secret reaches LiveKit through
//! its environment (`LIVEKIT_KEYS`), never `livekit.yaml` or the command line. On Windows the process is tied to a kill-on-close job object, so a hard
//! crash of Relay does not leave it holding the ports.

use std::collections::VecDeque;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use relay_core::http::{Method, Request};
use relay_core::{Host, Net, UdpOptions};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::download::{self, Asset, EXE, VERSION};
use crate::{livekit, webhook};

pub const TCP_PORT: u16 = 7881;
pub const UDP_PORT: u16 = 7882;
const LOG_LINES: usize = 50;
const GIVE_UP_AFTER: usize = 5;
const PID_FILE: &str = "livekit.pid";
/// A failed download is tried this many times less often than a busy port: at most every five minutes.
const DOWNLOAD_SLOWER: u32 = 30;
/// Where `brew install livekit` puts the binary (Apple silicon, then Intel). An app opened from Finder has neither on its `PATH`.
pub const HOMEBREW: &[&str] = if cfg!(target_os = "macos") { &["/opt/homebrew/bin", "/usr/local/bin"] } else { &[] };
const NOT_INSTALLED: &str = "livekit-server is not installed. Install it (on a Mac: brew install livekit), then press Restart LiveKit.";
const BAD_PATH: &str = "There is no livekit-server at the path set in RELAY_LIVEKIT or in the settings.";

/// How long the loop waits; a test makes these short.
#[derive(Clone, Debug)]
pub struct Timing {
    pub health_every: Duration,
    /// A server still starting is not counted as failing.
    pub startup_grace: Duration,
    pub fails_to_restart: u32,
    pub backoff: Vec<Duration>,
    pub give_up_window: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        let secs = Duration::from_secs;
        Self { health_every: secs(5), startup_grace: secs(15), fails_to_restart: 3, backoff: vec![secs(1), secs(2), secs(5), secs(10)], give_up_window: secs(600) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    Downloading,
    Starting,
    Running,
    Restarting,
    Missing,
    Error,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Downloading => "downloading",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Restarting => "restarting",
            Self::Missing => "missing",
            Self::Error => "error",
        }
    }
}

struct Inner {
    state: State,
    detail: String,
    started: Option<Instant>,
    log: VecDeque<String>,
    task: Option<JoinHandle<()>>,
    /// Health checks failed in a row.
    fails: u32,
}

pub struct Supervisor {
    host: Host,
    folder: PathBuf,
    signal_port: u16,
    timing: Timing,
    inner: Mutex<Inner>,
    restart: Notify,
    /// What to fetch when there is no binary; `None` fetches nothing.
    source: Mutex<Option<Asset>>,
    /// Folders an installed `livekit-server` is looked for in, after Relay's own.
    installed_in: Mutex<Vec<PathBuf>>,
    /// Told each time the loop restarts a server that stopped answering.
    restarted: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

/// Tie the process to a job that ends it with Relay ([`relay_core::child`]).
#[cfg(windows)]
pub fn tie_to_this_process(child: &Child) -> Option<relay_core::child::Job> {
    relay_core::child::job_for(child.raw_handle()? as isize)
}

/// The binary to run. A path that was given and is not a file is no binary: nothing else is run in its place.
pub fn find_binary(over: Option<&Path>, configured: &str, folder: &Path, installed_in: &[PathBuf]) -> Option<PathBuf> {
    if let Some(p) = over.filter(|p| !p.as_os_str().is_empty()) {
        return p.is_file().then(|| p.to_owned());
    }
    if !configured.is_empty() {
        let p = PathBuf::from(configured);
        return p.is_file().then_some(p);
    }
    std::iter::once(folder).chain(installed_in.iter().map(PathBuf::as_path)).map(|d| d.join(EXE)).find(|p| p.is_file())
}

/// `livekit.yaml`. JSON strings are valid YAML scalars, so nothing is escaped by hand. No `keys:` block.
pub fn config_text(signal_port: u16, node_ip: &str, key: &str, webhook_url: &str, only_node_ip: bool) -> String {
    let q = |s: &str| Value::from(s).to_string();
    let mut lines = vec![
        format!("port: {signal_port}"),
        "bind_addresses:".into(),
        "  - \"127.0.0.1\"".into(),
        "rtc:".into(),
        format!("  tcp_port: {TCP_PORT}"),
        format!("  udp_port: {UDP_PORT}"),
        "  use_external_ip: false".into(),
        format!("  node_ip: {}", q(node_ip)),
    ];
    if only_node_ip {
        // Routed (#348): gather ICE candidates on the chosen port's address only, so media never leaves by another one.
        lines.extend(["  ips:".into(), "    includes:".into(), format!("      - {}", q(&format!("{node_ip}/32")))]);
    }
    lines.extend(["room:".into(), "  auto_create: false".into(), "  enable_remote_unmute: true".into(), "  empty_timeout: 10".into()]);
    if !webhook_url.is_empty() {
        lines.extend(["webhook:".into(), format!("  api_key: {}", q(key)), "  urls:".into(), format!("    - {}", q(webhook_url))]);
    }
    lines.extend(["logging:".into(), "  level: info".into(), String::new()]);
    lines.join("\n")
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `(address LiveKit advertises, whether it gathers on that address only)`, or why it cannot start. An address typed in the settings wins; then the
/// intercom class's network port; then this computer's first LAN address. A strict route whose port is missing is a reason, never another network.
fn media_route(net: &Net, configured: &str) -> Result<(String, bool), String> {
    if !configured.is_empty() {
        return Ok((configured.to_owned(), false));
    }
    if let Some(a) = net.routed_address(livekit::TRAFFIC) {
        return Ok((a.to_string(), true));
    }
    let problem = net.problem(livekit::TRAFFIC);
    // A class that fell back to the default network can still be bound; a strict one that cannot be used is refused.
    if !problem.is_empty() && net.udp(livekit::TRAFFIC, &UdpOptions::default()).is_err() {
        return Err(problem);
    }
    Ok((net.lan_address().map_or_else(|| "127.0.0.1".to_owned(), |a| a.to_string()), false))
}

/// A sentence naming the first port LiveKit needs that something else holds, else `None`.
async fn busy_port(net: &Net, signal_port: u16, node_ip: &str) -> Option<String> {
    let taken = |port: u16, kind: &str| Some(format!("Port {port}/{kind} is already in use by another program. Close it, then restart LiveKit."));
    for (host, port) in [("127.0.0.1", signal_port), (node_ip, TCP_PORT)] {
        if net.connect_tcp(livekit::TRAFFIC, host, port, Duration::from_millis(300)).await.is_ok() {
            return taken(port, "tcp");
        }
    }
    let probe = UdpOptions { port: UDP_PORT, host: node_ip.parse::<IpAddr>().ok(), ..UdpOptions::default() };
    if net.udp(livekit::TRAFFIC, &probe).is_err() {
        return taken(UDP_PORT, "udp");
    }
    None
}

/// LiveKit answers `GET /` with `OK` when it is up.
async fn ping(net: &Net, port: u16) -> bool {
    let Ok(request) = Request::new(Method::GET, &format!("http://127.0.0.1:{port}/"), Duration::from_secs(2), 64) else { return false };
    net.fetch(livekit::TRAFFIC, request).await.is_ok_and(|r| r.body.trim_ascii() == b"OK")
}

impl Supervisor {
    pub fn new(host: Host, folder: PathBuf, signal_port: u16, timing: Timing) -> Arc<Self> {
        let inner = Inner { state: State::Off, detail: String::new(), started: None, log: VecDeque::new(), task: None, fails: 0 };
        Arc::new(Self { host, folder, signal_port, timing, inner: Mutex::new(inner), restart: Notify::new(), source: Mutex::default(), installed_in: Mutex::default(), restarted: Mutex::default() })
    }

    pub fn on_restart(&self, f: Arc<dyn Fn() + Send + Sync>) {
        *lock(&self.restarted) = Some(f);
    }

    /// Why the state is what it is, in the page's words.
    pub fn detail(&self) -> String {
        lock(&self.inner).detail.clone()
    }

    pub fn fails(&self) -> u32 {
        lock(&self.inner).fails
    }

    /// Fetch `asset` when there is no binary to run.
    pub fn fetch_from(&self, asset: Option<Asset>) {
        *lock(&self.source) = asset;
    }

    /// Also run a `livekit-server` found in one of these folders.
    pub fn look_in(&self, folders: &[&str]) {
        *lock(&self.installed_in) = folders.iter().map(PathBuf::from).collect();
    }

    /// The binary to run, downloading it first when there is none and there is something to download. The state says why there is none.
    async fn obtain(&self) -> Option<PathBuf> {
        if let Some(found) = self.binary() {
            return Some(found);
        }
        let wanted = lock(&self.source).clone();
        let overridden = !self.setting("binary_path").is_empty() || std::env::var_os("RELAY_LIVEKIT").is_some_and(|v| !v.is_empty());
        let Some(asset) = wanted.filter(|_| !overridden) else {
            self.set(State::Missing, if overridden { BAD_PATH } else { NOT_INSTALLED });
            return None;
        };
        self.set(State::Downloading, "Downloading LiveKit. This happens once.");
        match download::download(self.host.net(), &asset, &self.folder).await {
            Ok(path) => Some(path),
            Err(why) => {
                self.set(State::Missing, why);
                None
            }
        }
    }

    pub fn state(&self) -> State {
        lock(&self.inner).state
    }

    fn set(&self, state: State, detail: &str) {
        let mut i = lock(&self.inner);
        if state != i.state {
            tracing::info!("intercom: livekit {}", state.name());
        }
        i.state = state;
        detail.clone_into(&mut i.detail);
    }

    fn setting(&self, key: &str) -> String {
        let saved = self.host.settings(crate::KEY).unwrap_or(Value::Null);
        crate::settings::clean(&saved)[key].as_str().unwrap_or("").to_owned()
    }

    fn binary(&self) -> Option<PathBuf> {
        find_binary(std::env::var_os("RELAY_LIVEKIT").as_deref().map(Path::new), &self.setting("binary_path"), &self.folder, &lock(&self.installed_in))
    }

    /// What the admin page shows. No key, secret or config text.
    pub fn view(&self) -> Value {
        let route = media_route(self.host.net(), &self.setting("node_ip"));
        let binary = self.binary().is_some();
        let i = lock(&self.inner);
        let uptime = i.started.filter(|_| i.state == State::Running).map_or(0, |t| t.elapsed().as_secs());
        json!({"state": i.state.name(), "detail": i.detail, "uptime_s": uptime, "node_ip": route.map_or_default(|r| r.0),
               "ports": {"signal": self.signal_port, "tcp": TCP_PORT, "udp": UDP_PORT}, "version": VERSION, "binary": binary,
               "can_download": download::asset().is_some(), "log": i.log})
    }

    /// Start the loop; a no-op while it already runs.
    pub fn begin(self: &Arc<Self>) {
        let mut i = lock(&self.inner);
        if i.task.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        let me = Arc::clone(self);
        i.task = Some(tokio::spawn(async move { me.run().await }));
    }

    /// Stop the process and the loop. The child has `kill_on_drop`, so ending the task ends LiveKit.
    pub async fn end(&self) {
        let task = lock(&self.inner).task.take();
        if let Some(task) = task {
            task.abort();
            task.await.ok();
        }
        lock(&self.inner).started = None;
        self.set(State::Off, "");
    }

    /// The admin's Restart: stop the process, forget the give-up count and start again.
    #[allow(clippy::unused_async_trait_impl, reason = "the trait asks for an async fn; this one never waits")]
    pub async fn restart(self: &Arc<Self>) {
        let running = lock(&self.inner).task.as_ref().is_some_and(|t| !t.is_finished());
        if running {
            self.restart.notify_one();
        } else {
            self.begin();
        }
    }

    async fn run(self: Arc<Self>) {
        let mut starts: VecDeque<Instant> = VecDeque::new();
        // Tries in a row that never got as far as a process: a busy port, no route, a failed download. Those pass, so they are
        // tried again for ever and do not count towards giving up.
        let mut blocked = 0;
        loop {
            let Some(binary) = self.obtain().await else {
                self.wait_blocked(&mut blocked, DOWNLOAD_SLOWER).await;
                continue;
            };
            while starts.front().is_some_and(|t| t.elapsed() > self.timing.give_up_window) {
                starts.pop_front();
            }
            if starts.len() > GIVE_UP_AFTER {
                self.set(State::Error, "LiveKit stopped five times in ten minutes, so Relay gave up. Look at the log below, then press Restart LiveKit.");
                return;
            }
            if !starts.is_empty() {
                let wait = self.timing.backoff.get((starts.len() - 1).min(self.timing.backoff.len().saturating_sub(1))).copied().unwrap_or_default();
                tokio::time::sleep(wait).await;
            }
            let Some(mut child) = self.launch(&binary).await else {
                self.wait_blocked(&mut blocked, 1).await;
                continue;
            };
            blocked = 0;
            starts.push_back(Instant::now());
            #[cfg(windows)]
            let _job = {
                let job = tie_to_this_process(&child);
                if job.is_none() {
                    tracing::warn!("intercom: livekit is not tied to Relay's job object; a hard crash of Relay may leave it");
                }
                job
            };
            tokio::select! {
                () = self.watch(&mut child) => {
                    tracing::warn!("intercom: livekit_restarted");
                    self.set(State::Restarting, "LiveKit stopped answering. Starting it again.");
                    let told = lock(&self.restarted).clone();
                    if let Some(told) = told {
                        told();
                    }
                }
                () = self.restart.notified() => starts.clear(),
            }
            child.kill().await.ok();
        }
    }

    /// The back-off's next step (times `slower`), cut short by Restart.
    async fn wait_blocked(&self, tries: &mut usize, slower: u32) {
        let backoff = &self.timing.backoff;
        let step = backoff.get((*tries).min(backoff.len().saturating_sub(1))).copied().unwrap_or(Duration::from_secs(10));
        *tries = tries.saturating_add(1);
        tokio::select! {
            () = tokio::time::sleep(step.saturating_mul(slower)) => {}
            () = self.restart.notified() => *tries = 0,
        }
    }

    /// Returns when the process has ended or has stopped answering.
    async fn watch(&self, child: &mut Child) {
        let started = Instant::now();
        lock(&self.inner).fails = 0;
        loop {
            tokio::select! {
                _ = child.wait() => return,
                () = tokio::time::sleep(self.timing.health_every) => {}
            }
            if ping(self.host.net(), self.signal_port).await {
                lock(&self.inner).fails = 0;
                self.set(State::Running, "");
            } else if started.elapsed() >= self.timing.startup_grace {
                let fails = {
                    let mut i = lock(&self.inner);
                    i.fails += 1;
                    i.fails
                };
                if fails >= self.timing.fails_to_restart {
                    return;
                }
            }
        }
    }

    /// Write the config and start the process. `None` when it cannot start; the state says why.
    async fn launch(self: &Arc<Self>, binary: &Path) -> Option<Child> {
        let (node_ip, only) = match media_route(self.host.net(), &self.setting("node_ip")) {
            Ok(r) => r,
            Err(why) => {
                self.set(State::Error, &why);
                return None;
            }
        };
        // A LiveKit left by a Relay that was killed still holds the ports.
        let left = self.folder.join(PID_FILE);
        tokio::task::spawn_blocking(move || relay_core::child::end_leftover(&left)).await.ok();
        if let Some(busy) = busy_port(self.host.net(), self.signal_port, &node_ip).await {
            self.set(State::Error, &busy);
            return None;
        }
        self.set(State::Starting, "Starting LiveKit.");
        let secrets = self.host.using::<relay_core::caps::SecretsCap>(relay_core::caps::SECRETS);
        // The first read of the key file, off the async workers; every later caller gets the remembered pair.
        let folder = self.folder.clone();
        let read = tokio::task::spawn_blocking(move || livekit::cached_keys(&folder, secrets.as_ref().map(|c| c.0.as_ref()))).await;
        let Some((key, secret)) = read.ok().flatten() else {
            self.set(State::Error, "LiveKit's key could not be saved.");
            return None;
        };
        // The server opens its viewer port after the modules start: give it a moment, since LiveKit reads the URL once.
        for _ in 0..50 {
            if self.host.viewer_port() != 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let hook = match self.host.viewer_port() {
            0 => String::new(),
            port => format!("http://127.0.0.1:{port}{}", webhook::PATH),
        };
        let file = self.folder.join("livekit.yaml");
        if livekit::write_private(&file, &config_text(self.signal_port, &node_ip, &key, &hook, only)).is_err() {
            self.set(State::Error, "LiveKit's settings could not be written.");
            return None;
        }
        let mut command = Command::new(binary);
        command.arg("--config").arg(&file).env("LIVEKIT_KEYS", format!("{key}: {secret}")).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let Ok(mut child) = command.spawn() else {
            self.set(State::Error, "LiveKit would not start. Check that the file is livekit-server for this computer.");
            return None;
        };
        lock(&self.inner).started = Some(Instant::now());
        if let Some(pid) = child.id() {
            let file = self.folder.join(PID_FILE);
            tokio::task::spawn_blocking(move || relay_core::child::remember(&file, pid)).await.ok();
        }
        if let Some(out) = child.stdout.take() {
            self.follow(out, secret.clone());
        }
        if let Some(err) = child.stderr.take() {
            self.follow(err, secret);
        }
        Some(child)
    }

    /// Keep the last lines LiveKit printed, with the secret blanked.
    fn follow(self: &Arc<Self>, from: impl AsyncRead + Unpin + Send + 'static, secret: String) {
        let me = Arc::clone(self);
        tokio::spawn(async move {
            let mut lines = BufReader::new(from).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let line: String = line.replace(&secret, "***").chars().take(300).collect();
                let mut i = lock(&me.inner);
                i.log.push_back(line);
                while i.log.len() > LOG_LINES {
                    i.log.pop_front();
                }
            }
        });
    }
}

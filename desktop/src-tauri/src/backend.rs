//! The server, run inside this process (#664): started on a thread and a Tokio runtime of its own, followed for the
//! tray, restarted when it fails.
//!
//! Each run gets a fresh runtime, so stopping it also ends anything a part of the server left running.
//! Captions matter more than a clean state, so a failed start is retried with backoff, and says so.

use std::{
    collections::VecDeque,
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicU16, AtomicU32, Ordering},
        Arc, Mutex, OnceLock, PoisonError, RwLock,
    },
    time::Duration,
};

use relay_server::launch::{self, Launch, Running};
use relay_server::spare::rules::Leaving;
use serde::Deserialize;
use tokio::sync::{mpsc, oneshot, watch};
use tracing_subscriber::EnvFilter;

use crate::paths;

/// How long the server gets to start before it is declared failed.
const READY_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a graceful stop gets (SQLite checkpoint, mDNS goodbye) before the shell goes on without it.
const STOP_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BACKOFF_S: u64 = 30;
const POLL: Duration = Duration::from_secs(3);
const LOG_TAIL_LINES: usize = 20;
const LOG_KEEP_BYTES: u64 = 5 * 1024 * 1024;
/// How many looks in a row may go unanswered before the server is restarted (about half a minute).
const HEALTH_MISSES: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Stopped,
    Starting,
    Running,
    Capturing,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub viewer_port: u16,
    pub admin_port: u16,
    pub fingerprint: String,
    pub ips: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub status: Status,
    pub info: Option<Info>,
    /// One sentence for the user: why it is in `Error`, that it is restarting, or on a spare that the main computer is gone.
    pub message: String,
    /// This computer is the spare of another Relay.
    pub standby: bool,
    /// The last log lines, shown with an error.
    pub log_tail: String,
    /// Captions stopped without anyone asking, while the server runs on.
    pub dropped: bool,
}

/// What the proxy (proxy.rs) needs to reach the panel, kept current by the supervisor.
#[derive(Default, Debug)]
pub struct Pins {
    pub fingerprint: RwLock<String>,
    pub admin_port: AtomicU16,
    /// How many times the supervisor has published `Starting`. A fast start passes through `Starting` between two
    /// looks at the snapshot, so a test that needs to know a restart happened counts these instead.
    pub starts: AtomicU32,
}

enum Cmd {
    Restart,
    Quit(oneshot::Sender<()>),
    /// Stop being a spare; the answer is a sentence for the user.
    LeavePair(oneshot::Sender<&'static str>),
}

#[derive(Clone)]
pub struct Backend {
    cmd: mpsc::UnboundedSender<Cmd>,
    pub state: watch::Receiver<Snapshot>,
    pub pins: Arc<Pins>,
}

impl Backend {
    pub fn snapshot(&self) -> Snapshot {
        self.state.borrow().clone()
    }

    pub fn restart(&self) {
        let _ = self.cmd.send(Cmd::Restart);
    }

    /// End the pairing on this spare, and say how that went.
    pub async fn leave_pair(&self) -> &'static str {
        let (answer, said) = oneshot::channel();
        let _ = self.cmd.send(Cmd::LeavePair(answer));
        said.await.unwrap_or("Relay was busy starting. Try again in a moment.")
    }

    /// Stop the server gracefully and wait until it has stopped (or the timeout passes).
    pub async fn quit(&self) {
        let (ack, done) = oneshot::channel();
        if self.cmd.send(Cmd::Quit(ack)).is_ok() {
            let _ = tokio::time::timeout(STOP_TIMEOUT + Duration::from_secs(5), done).await;
        }
    }
}

/// `logs/relay.log`, and its last lines for the start-up page.
#[derive(Default)]
struct Logs {
    ring: Mutex<VecDeque<String>>,
    file: Mutex<Option<LogFile>>,
}

/// A log file that is moved to `relay.log.1` once it reaches `limit`, so the two never hold much more than twice it.
struct LogFile {
    path: PathBuf,
    file: Option<std::fs::File>,
    size: u64,
    limit: u64,
}

impl LogFile {
    fn open(path: PathBuf, limit: u64) -> LogFile {
        let size = std::fs::metadata(&path).map_or(0, |m| m.len());
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        LogFile {
            path,
            file,
            size,
            limit,
        }
    }

    fn write(&mut self, line: &str) {
        let bytes = line.len() as u64 + 1;
        if self.size > 0 && self.size.saturating_add(bytes) > self.limit {
            self.file = None; // closed before the rename
            let _ = std::fs::rename(&self.path, self.path.with_file_name("relay.log.1"));
            *self = LogFile::open(std::mem::take(&mut self.path), self.limit);
            self.size = 0; // a rename that failed is tried again after another `limit`, not on every line
        }
        if let Some(f) = self.file.as_mut() {
            let _ = writeln!(f, "{line}");
            self.size = self.size.saturating_add(bytes);
        }
    }
}

impl Logs {
    fn push(&self, line: &str) {
        if let Some(f) = self
            .file
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            f.write(line);
        }
        let mut ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        if ring.len() >= LOG_TAIL_LINES {
            ring.pop_front();
        }
        ring.push_back(line.to_string());
    }

    fn tail(&self) -> String {
        self.ring.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned().collect::<Vec<_>>().join("\n")
    }
}

fn logs() -> &'static Logs {
    static LOGS: OnceLock<Logs> = OnceLock::new();
    LOGS.get_or_init(Logs::default)
}

/// One formatted log event on its way into [`Logs`].
struct LogLine;

impl Write for LogLine {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        logs().push(String::from_utf8_lossy(buf).trim_end());
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Send the server's log, and any panic, to `logs/relay.log`. `RELAY_LOG` takes tracing's filter syntax.
pub fn init_logging() {
    let dir = paths::logs_dir();
    let _ = std::fs::create_dir_all(&dir);
    *logs().file.lock().unwrap_or_else(PoisonError::into_inner) =
        Some(LogFile::open(dir.join("relay.log"), LOG_KEEP_BYTES));
    let filter = EnvFilter::try_from_env("RELAY_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).with_ansi(false).with_writer(|| LogLine).try_init();
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        logs().push(&format!("[shell] {info}"));
        default(info);
    }));
}

/// Start the server `launch` describes, and keep it running.
pub fn spawn(launch: impl Fn() -> Launch + Send + 'static) -> std::io::Result<Backend> {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (state_tx, state_rx) = watch::channel(Snapshot { status: Status::Starting, info: None, message: String::new(), standby: false, log_tail: String::new(), dropped: false });
    let pins = Arc::new(Pins::default());
    let shared = std::sync::Arc::clone(&pins);
    std::thread::Builder::new()
        .name("relay-supervisor".into())
        .spawn(move || supervise(launch, cmd_rx, state_tx, shared))?;
    Ok(Backend { cmd: cmd_tx, state: state_rx, pins })
}

enum Outcome {
    /// It could not start, or it ended without being asked to.
    Failed { why: String, was_running: bool },
    /// Asked to restart; start again straight away.
    Restart,
    Quit(oneshot::Sender<()>),
}

fn set(state: &watch::Sender<Snapshot>, status: Status, info: Option<Info>, message: String) {
    let log_tail = if status == Status::Error { logs().tail() } else { String::new() };
    state.send_replace(Snapshot { status, info, message, standby: false, log_tail, dropped: false });
}

fn supervise(launch: impl Fn() -> Launch, mut cmds: mpsc::UnboundedReceiver<Cmd>, state: watch::Sender<Snapshot>, pins: Arc<Pins>) {
    let mut backoff = 1u64;
    let mut restarts = 0u32;
    loop {
        set(&state, Status::Starting, None, if restarts == 0 { String::new() } else { "Restarting Relay.".into() });
        pins.starts.fetch_add(1, Ordering::SeqCst);
        // The server has a runtime to itself and is watched from another: a server whose threads are all
        // stuck must not also stop the clock that notices.
        let server = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("relay-server")
            .build();
        let watching = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        let outcome = match (server, watching) {
            (Ok(server), Ok(watching)) => {
                let outcome = watching.block_on(run_once(
                    server.handle(),
                    launch(),
                    &mut cmds,
                    &state,
                    &pins,
                ));
                server.shutdown_timeout(Duration::from_secs(5));
                outcome
            }
            (Err(e), _) | (_, Err(e)) => Outcome::Failed {
                why: e.to_string(),
                was_running: false,
            },
        };
        restarts += 1;
        match outcome {
            Outcome::Quit(ack) => {
                set(&state, Status::Stopped, None, String::new());
                let _ = ack.send(());
                return;
            }
            Outcome::Restart => backoff = 1,
            Outcome::Failed { why, was_running } => {
                if was_running {
                    backoff = 1;
                }
                logs().push(&format!("[shell] {why}; restarting in {backoff}s"));
                let plural = if backoff == 1 { "" } else { "s" };
                set(&state, Status::Error, None, format!("{why} Restarting in {backoff} second{plural}."));
                if let Some(ack) = wait_backoff(&mut cmds, backoff) {
                    set(&state, Status::Stopped, None, String::new());
                    let _ = ack.send(());
                    return;
                }
                backoff = (backoff * 2).min(MAX_BACKOFF_S);
            }
        }
    }
}

/// Wait out the backoff; a restart request cuts it short (None), a quit request is returned.
fn wait_backoff(cmds: &mut mpsc::UnboundedReceiver<Cmd>, secs: u64) -> Option<oneshot::Sender<()>> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().ok()?;
    runtime.block_on(async {
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs(secs)) => None,
            cmd = cmds.recv() => match cmd {
                Some(Cmd::Quit(ack)) => Some(ack),
                _ => None,
            },
        }
    })
}

async fn health(client: &reqwest::Client, port: u16) -> Option<bool> {
    #[derive(Deserialize)]
    struct H {
        #[serde(default)]
        running: bool,
    }
    let r = client.get(format!("http://127.0.0.1:{port}/healthz")).send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    r.json::<H>().await.ok().map(|h| h.running)
}

/// The health endpoint, one look after another.
#[derive(Default)]
struct Answers {
    missed: u32,
}

impl Answers {
    /// The status after a look (an unanswered one leaves it as it was), or `None` once the server has stopped answering.
    fn see(&mut self, answer: Option<bool>, last: Status) -> Option<Status> {
        let Some(capturing) = answer else {
            self.missed += 1;
            return (self.missed < HEALTH_MISSES).then_some(last);
        };
        self.missed = 0;
        Some(if capturing {
            Status::Capturing
        } else {
            Status::Running
        })
    }
}

fn look(running: &Running, pins: &Pins) -> Info {
    let info = Info {
        viewer_port: running.viewer_port(),
        admin_port: running.admin_port(),
        fingerprint: running.fingerprint(),
        ips: relay_server::netinfo::lan_ips(&relay_server::netinfo::interfaces()),
    };
    (*pins.fingerprint.write().unwrap_or_else(PoisonError::into_inner)).clone_from(&info.fingerprint);
    pins.admin_port.store(info.admin_port, Ordering::SeqCst);
    info
}

/// One run of the server, from start to the end of it.
async fn run_once(
    server: &tokio::runtime::Handle,
    launch: Launch,
    cmds: &mut mpsc::UnboundedReceiver<Cmd>,
    state: &watch::Sender<Snapshot>,
    pins: &Pins,
) -> Outcome {
    let failed = |why: String| Outcome::Failed {
        why,
        was_running: false,
    };
    let mut starting = server.spawn(launch::start(launch));
    let running = tokio::select! {
        done = &mut starting => match done {
            Ok(Ok(running)) => running,
            Ok(Err(e)) => return failed(format!("Relay could not start: {e}")),
            Err(e) => return failed(format!("Relay could not start: {e}.")),
        },
        () = tokio::time::sleep(READY_TIMEOUT) => return failed("Relay did not finish starting within a minute.".into()),
        Some(cmd) = cmds.recv() => return match cmd {
            // The menu offers to leave the pair only while it runs, so one that comes now is answered with "try again".
            Cmd::Restart | Cmd::LeavePair(_) => Outcome::Restart,
            Cmd::Quit(ack) => Outcome::Quit(ack),
        },
    };
    for line in running.banner() {
        logs().push(&line);
    }
    let http = reqwest::Client::builder().timeout(Duration::from_secs(3)).no_proxy().build().unwrap_or_default();
    let mut poll = tokio::time::interval(POLL);
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // A restart of the captions is briefly down on purpose, so a drop counts once two looks in a row see it.
    let mut was_down = false;
    let mut answers = Answers::default();
    let ended = loop {
        tokio::select! {
            _ = poll.tick() => {
                if !running.is_alive() {
                    break Outcome::Failed { why: "Relay stopped unexpectedly.".into(), was_running: true };
                }
                let info = look(&running, pins);
                // Listening is not enough: the health endpoint confirms the server answers.
                // A spare that stands by has no server of its own to ask: its ports lead to the other computer.
                let answer = if running.is_standby() { Some(false) } else { health(&http, info.viewer_port).await };
                let last = state.borrow().status;
                let Some(status) = answers.see(answer, last) else {
                    break Outcome::Failed { why: "Relay stopped answering.".into(), was_running: true };
                };
                let down = running.captions_dropped();
                let dropped = down && was_down;
                was_down = down;
                let (message, standby) = (running.alone().unwrap_or_default(), running.is_standby());
                let changed = {
                    let now = state.borrow();
                    now.status != status || now.info.as_ref() != Some(&info) || now.dropped != dropped || now.message != message || now.standby != standby
                };
                if changed {
                    state.send_replace(Snapshot { status, info: Some(info), message, standby, log_tail: String::new(), dropped });
                }
            }
            // This computer became the active one of two, or stopped being it: the next start is the other kind.
            () = running.role_changed() => break Outcome::Restart,
            Some(cmd) = cmds.recv() => match cmd {
                Cmd::Restart => break Outcome::Restart,
                Cmd::Quit(ack) => break Outcome::Quit(ack),
                // Leaving changes the role, which starts the server again.
                Cmd::LeavePair(answer) => {
                    if let Ok(said) = server.spawn(running.leave_pair()).await {
                        let _ = answer.send(said.unwrap_or_else(|why| why));
                    }
                }
            },
        }
    };
    let leaving = if matches!(ended, Outcome::Quit(_)) { Leaving::Gone } else { Leaving::BackSoon };
    let _ = tokio::time::timeout(STOP_TIMEOUT, server.spawn(running.stop(leaving))).await;
    ended
}

/// The installed files the server needs (`app/` with `config.example.json` and `blocklist.txt` beside it), under the
/// app's resource folder. A development build with none bundled uses the checkout's.
pub fn app_dir(resources: Option<PathBuf>) -> PathBuf {
    let bundled = resources.map(|r| r.join("relay-files").join("app"));
    #[cfg(debug_assertions)]
    if !bundled.as_ref().is_some_and(|d| d.is_dir()) {
        return PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("app");
    }
    bundled.unwrap_or_else(|| "app".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    fn until(backend: &Backend, what: &str, want: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            let snap = backend.snapshot();
            if want(&snap) {
                return snap;
            }
            assert!(Instant::now() < end, "never {what}: {:?} {}\n{}", snap.status, snap.message, logs().tail());
            std::thread::sleep(Duration::from_millis(50)); // allow-sleep: polling the supervisor's state
        }
    }

    #[test]
    fn a_log_past_its_limit_is_moved_aside_while_the_app_runs() {
        let dir = std::env::temp_dir().join(format!("relay-log-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (log, old) = (dir.join("relay.log"), dir.join("relay.log.1"));
        let mut file = LogFile::open(log.clone(), 20);
        file.write("first line");
        file.write("second");
        assert!(!old.exists(), "18 bytes are within the limit");
        file.write("third");
        assert_eq!(
            std::fs::read_to_string(&old).unwrap(),
            "first line\nsecond\n"
        );
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "third\n");
        // A file already at the limit when the app starts is moved aside by the first line.
        let mut again = LogFile::open(log, 6);
        again.write("fourth");
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "third\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A viewer port that takes the connection and never answers, as a stuck server does.
    #[test]
    fn a_server_that_stops_answering_is_given_up() {
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = silent.local_addr().unwrap().port();
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let http = reqwest::Client::builder()
                .timeout(Duration::from_millis(200))
                .no_proxy()
                .build()
                .unwrap();
            let mut answers = Answers::default();
            assert_eq!(
                answers.see(Some(true), Status::Starting),
                Some(Status::Capturing)
            );
            for _ in 1..HEALTH_MISSES {
                assert_eq!(
                    answers.see(health(&http, port).await, Status::Capturing),
                    Some(Status::Capturing)
                );
            }
            assert_eq!(
                answers.see(health(&http, port).await, Status::Capturing),
                None
            );
        });
    }

    /// The whole server starts in this process, serves, restarts and stops, freeing its ports.
    #[test]
    fn the_server_runs_inside_the_app_restarts_and_stops() {
        let _env = paths::TEST_ENV.lock().unwrap_or_else(PoisonError::into_inner);
        let home = std::env::temp_dir().join(format!("relay-desktop-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let (viewer, admin) = (free_port(), free_port());
        let config = home.join("config.json");
        std::fs::write(&config, format!(r#"{{"host":"127.0.0.1","admin_host":"127.0.0.1","port":{viewer},"admin_port":{admin}}}"#)).unwrap();
        std::env::set_var("RELAY_HOME", &home);
        std::env::set_var("RELAY_ANNOUNCE", "0");
        std::env::set_var("RELAY_KEY_STORE", "file");
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

        let app = app_dir(None);
        let path = config;
        let backend = spawn(move || Launch { config_path: path.clone(), app_dir: app.clone(), version: "test".into() }).expect("the supervisor thread");
        let up = until(&backend, "running", |s| s.status == Status::Running);
        let info = up.info.unwrap();
        assert_eq!((info.viewer_port, info.admin_port), (viewer, admin));
        assert_eq!(info.fingerprint, *backend.pins.fingerprint.read().unwrap());
        assert!(!info.fingerprint.is_empty());

        // The restart can go from Starting to Running between two polls, so count the starts rather than look for Starting.
        let starts = backend.pins.starts.load(Ordering::SeqCst);
        backend.restart();
        until(&backend, "restarting", |_| backend.pins.starts.load(Ordering::SeqCst) > starts);
        until(&backend, "running again", |s| s.status == Status::Running);

        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(backend.quit());
        assert_eq!(backend.snapshot().status, Status::Stopped);
        std::net::TcpListener::bind(("127.0.0.1", viewer)).expect("the viewer port is free again");
        std::net::TcpListener::bind(("127.0.0.1", admin)).expect("the panel port is free again");
        let _ = std::fs::remove_dir_all(&home);
    }
}

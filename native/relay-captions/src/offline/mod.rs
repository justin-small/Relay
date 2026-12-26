//! Transcription on this computer (#935): no key, no internet once downloaded. A session is a local `parakeet-server` process
//! behind the same [`Connect`] seam the cloud sockets use, so the engine treats it like any other backend.

pub mod install;
mod load;
mod pins;
pub mod segment;
mod speakers;

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use bytes::Bytes;
use relay_core::future::BoxFuture;
use relay_core::http::{Method, Request};
use relay_core::Net;
use serde_json::{json, Value};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

use crate::session::{Conn, Connect, Incoming, Outgoing, WsRequest};
use install::{Model, MODELS};
use segment::{Cut, Segmenter};

/// A session's address: `offline://<model id>`.
pub const SCHEME: &str = "offline://";
/// On a session's address: say who spoke, when the speaker files are downloaded.
const SPEAKERS: &str = "?speakers";

/// Ask an offline session to say who spoke. Other addresses are left as they are.
pub fn ask_speakers(url: &mut String) {
    if url.starts_with(SCHEME) {
        url.push_str(SPEAKERS);
    }
}
pub const NOT_DOWNLOADED: &str = "The offline model is not downloaded. Download it on the AI models page.";
const NOT_STARTED: &str = "The offline engine could not be started.";
const STOPPED: &str = "The offline engine stopped answering.";
/// What the operator is told while [`Incoming::Behind`] stands.
pub const BEHIND: &str = "This computer is too busy to keep up with offline speech, so lines come late. Run fewer offline feeds, or choose the smaller offline model.";

const LOAD_WAIT: Duration = Duration::from_secs(60);
const READ_WAIT: Duration = Duration::from_secs(60);
/// No audio for this long ends the line: the capture holds silent frames back.
const GAP: Duration = Duration::from_millis(600);
const MAX_REPLY: usize = 64 * 1024;

#[derive(Default)]
struct Fetching {
    model: Option<&'static str>,
    done: u64,
    error: Option<&'static str>,
}

/// The offline engine: what is downloaded, the download under way, and sessions. Addresses that are not offline ones go to
/// `remote`.
pub struct Offline {
    net: Net,
    dir: PathBuf,
    remote: Arc<dyn Connect>,
    fetching: Arc<Mutex<Fetching>>,
    /// The program started as the diarizer: this one.
    diarizer: Option<PathBuf>,
    /// Shared by every session's processes: captions, other buildings and Talkback.
    threads: load::Threads,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Offline {
    /// `net` carries the downloads; `dir` holds the engine and models.
    pub fn new(net: Net, dir: PathBuf, remote: Arc<dyn Connect>) -> Self {
        Self { net, dir, remote, fetching: Arc::default(), diarizer: std::env::current_exe().ok(), threads: load::Threads::of_this_computer() }
    }

    /// Run `program` as the diarizer instead of this one (a test).
    #[must_use]
    pub fn with_diarizer(mut self, program: PathBuf) -> Self {
        self.diarizer = Some(program);
        self
    }

    /// Whether the speaker library and model are downloaded.
    pub fn speakers_installed(&self) -> bool {
        install::library_path(&self.dir).is_file() && install::complete(&install::diar_model_path(&self.dir), install::DIAR_MODEL_SIZE)
    }

    pub fn installed(&self, model: &str) -> bool {
        install::model(model).is_some_and(|m| install::engine_path(&self.dir).is_file() && install::complete(&install::model_path(&self.dir, m), m.size))
    }

    /// The models, which are downloaded, and the download under way.
    pub fn status(&self) -> Value {
        let f = lock(&self.fetching);
        json!({
            "supported": install::engine_asset(std::env::consts::OS, std::env::consts::ARCH).is_some(),
            "models": MODELS.iter().map(|m| json!({"id": m.id, "label": m.label, "size": m.size, "installed": self.installed(m.id)})).collect::<Vec<_>>(),
            "speakers": self.speakers_installed(),
            "speakers_size": install::DIAR_MODEL_SIZE,
            "downloading": f.model,
            "downloaded": f.done,
            "error": f.error,
        })
    }

    /// Fetch the engine and `model` in the background. One download at a time.
    pub fn download(&self, model: &str) -> Result<(), &'static str> {
        let model = install::model(model).ok_or("There is no such offline model.")?;
        let engine = install::engine_asset(std::env::consts::OS, std::env::consts::ARCH).ok_or(install::UNSUPPORTED)?;
        {
            let mut f = lock(&self.fetching);
            if f.model.is_some() {
                return Err("A download is already under way.");
            }
            *f = Fetching { model: Some(model.id), done: 0, error: None };
        }
        let (net, dir, fetching) = (self.net.clone(), self.dir.clone(), Arc::clone(&self.fetching));
        tokio::spawn(async move {
            let got = fetch_all(&net, &dir, &engine, model, &fetching).await;
            let mut f = lock(&fetching);
            f.model = None;
            f.error = got.err();
            if let Some(e) = f.error {
                tracing::warn!("offline model {}: {e}", model.id);
            } else {
                tracing::info!("offline model {} downloaded", model.id);
            }
        });
        Ok(())
    }

    async fn session(&self, id: &str) -> Result<Conn, String> {
        let (id, asked) = id.strip_suffix(SPEAKERS).map_or((id, false), |id| (id, true));
        let model = install::model(id).filter(|m| self.installed(m.id)).ok_or_else(|| NOT_DOWNLOADED.to_owned())?;
        let engine = Engine::start(&self.dir, model, self.threads.take(load::LEAST_SPEECH)).await?;
        let (out, audio) = mpsc::channel(64);
        let (events, inc) = mpsc::channel(64);
        let speakers = match &self.diarizer {
            Some(program) if asked && self.speakers_installed() => speakers::Speakers::start(program, &self.dir, self.threads.take(load::LEAST_SPEAKERS), events.clone()),
            _ => speakers::Speakers::off(),
        };
        tokio::spawn(run(engine, speakers, audio, events));
        Ok(Conn { out, inc })
    }
}

impl Connect for Offline {
    fn open<'a>(&'a self, req: &'a WsRequest) -> BoxFuture<'a, Result<Conn, String>> {
        match req.url.strip_prefix(SCHEME) {
            Some(id) => Box::pin(self.session(id)),
            None => self.remote.open(req),
        }
    }

    fn offline_ready(&self, model: &str) -> bool {
        self.installed(model)
    }
}

async fn fetch_all(net: &Net, dir: &std::path::Path, engine: &install::Asset, model: &'static Model, fetching: &Mutex<Fetching>) -> Result<(), &'static str> {
    let class = crate::net::CLASS;
    if !install::engine_path(dir).is_file() {
        let zipped = engine.url.ends_with(".zip");
        let archive = dir.join("engine.archive");
        install::download(net, class, engine, &archive, install::engine_limit(), &|_| {}).await?;
        let (from, to) = (archive.clone(), dir.to_owned());
        let unpacked = tokio::task::spawn_blocking(move || install::unpack(zipped, &from, &to)).await.unwrap_or(Err(install::NOT_SAVED));
        tokio::fs::remove_file(&archive).await.ok();
        unpacked?;
    }
    let to = install::model_path(dir, model);
    install::ensure(net, class, &install::model_asset(model), &to, model.size, &|n| lock(fetching).done = n).await?;
    fetch_speakers(net, dir, fetching).await
}

/// The speaker library and model, after the transcriber: a failure here leaves captions working.
async fn fetch_speakers(net: &Net, dir: &std::path::Path, fetching: &Mutex<Fetching>) -> Result<(), &'static str> {
    let Some(library) = install::library_asset(std::env::consts::OS, std::env::consts::ARCH) else { return Ok(()) };
    let class = crate::net::CLASS;
    if !install::library_path(dir).is_file() {
        let zipped = library.url.ends_with(".zip");
        let archive = dir.join("speakers.archive");
        install::download(net, class, &library, &archive, install::engine_limit(), &|_| {}).await?;
        let (from, to) = (archive.clone(), install::library_path(dir));
        let unpacked = tokio::task::spawn_blocking(move || install::unpack_to(zipped, &from, &to, install::LIBRARY)).await.unwrap_or(Err(install::NOT_SAVED));
        tokio::fs::remove_file(&archive).await.ok();
        unpacked?;
    }
    install::ensure(net, class, &install::diar_model_asset(), &install::diar_model_path(dir), install::DIAR_MODEL_SIZE, &|n| lock(fetching).done = n).await
}

/// The engine's parent on macOS and Linux. It holds a pipe from Relay, and ends the engine when that closes: when Relay drops the
/// engine, and also when Relay crashes or is killed, which runs no destructor.
#[cfg(unix)]
const WATCHER: &str = r#"exec 3<&0
"$@" </dev/null 3<&- &
engine=$!
{ while read -r _ <&3; do :; done; kill -9 "$engine" 2>/dev/null; } &
watch=$!
wait "$engine"
status=$?
kill "$watch" 2>/dev/null
exit "$status"
"#;

/// The command that runs the engine at `program`, tied to this process's life where the system needs help with that.
fn tied(program: PathBuf) -> Command {
    #[cfg(unix)]
    {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", WATCHER, "relay-offline-watcher"]).arg(program).stdin(Stdio::piped());
        command
    }
    #[cfg(not(unix))]
    {
        let mut command = Command::new(program);
        command.stdin(Stdio::null()).kill_on_drop(true);
        command
    }
}

/// A running engine. Dropping it kills the process.
struct Engine {
    base: String,
    net: Net,
    _child: Child,
    _threads: load::Share,
    #[cfg(windows)]
    _job: Option<win32job::Job>,
}

/// Windows leaves a child running when its parent dies; a kill-on-close job takes the engine with Relay.
#[cfg(windows)]
fn tie_to_this_process(child: &Child) -> Option<win32job::Job> {
    let mut limits = win32job::ExtendedLimitInfo::new();
    limits.limit_kill_on_job_close();
    let job = win32job::Job::create_with_limit_info(&limits).ok()?;
    job.assign_process(child.raw_handle()? as isize).ok()?;
    Some(job)
}

fn free_port() -> Option<u16> {
    std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?.local_addr().ok().map(|a| a.port())
}

impl Engine {
    async fn start(dir: &std::path::Path, model: &Model, threads: load::Share) -> Result<Self, String> {
        let failed = || NOT_STARTED.to_owned();
        let port = free_port().ok_or_else(failed)?;
        let mut command = tied(install::engine_path(dir));
        command
            .arg("--model")
            .arg(install::model_path(dir, model))
            .args(["--host", "127.0.0.1", "--port", &port.to_string(), "--threads", &threads.threads.to_string()])
            // The packed models run on the CPU only, and captions must not compete for the video graphics.
            .env("PARAKEET_DEVICE", "cpu")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // no console window
        let mut child = command.spawn().map_err(|_| failed())?;
        #[cfg(windows)]
        let job = tie_to_this_process(&child);
        let base = format!("http://127.0.0.1:{port}");
        let net = Net::unrouted();
        let ready = async {
            loop {
                if child.try_wait().ok().flatten().is_some() {
                    return false;
                }
                let health = Request::new(Method::GET, &format!("{base}/health"), Duration::from_secs(2), MAX_REPLY);
                if let Ok(request) = health {
                    if net.fetch(crate::net::CLASS, request.one_shot()).await.is_ok_and(|r| r.status == 200) {
                        return true;
                    }
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        if !tokio::time::timeout(LOAD_WAIT, ready).await.unwrap_or(false) {
            return Err(failed());
        }
        Ok(Self {
            base,
            net,
            _child: child,
            _threads: threads,
            #[cfg(windows)]
            _job: job,
        })
    }

    async fn read(&self, samples: &[i16]) -> Result<String, &'static str> {
        const EDGE: &str = "relay-offline-clip";
        let mut body = format!("--{EDGE}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"clip.wav\"\r\nContent-Type: audio/wav\r\n\r\n").into_bytes();
        body.extend_from_slice(&segment::wav(samples));
        body.extend_from_slice(format!("\r\n--{EDGE}--\r\n").as_bytes());
        let request = Request::new(Method::POST, &format!("{}/v1/audio/transcriptions", self.base), READ_WAIT, MAX_REPLY)
            .map_err(|_| STOPPED)?
            .header("Content-Type", format!("multipart/form-data; boundary={EDGE}"))
            .body(Bytes::from(body));
        let reply = self.net.fetch(crate::net::CLASS, request).await.map_err(|_| STOPPED)?;
        if reply.status != 200 {
            return Err(STOPPED);
        }
        let said: Value = serde_json::from_slice(&reply.body).map_err(|_| STOPPED)?;
        Ok(said.get("text").and_then(Value::as_str).unwrap_or("").trim().to_owned())
    }
}

/// Audio in, transcript events (the Scribe dialect's) out, until the session drops its sending end.
async fn run(engine: Engine, mut speakers: speakers::Speakers, mut audio: mpsc::Receiver<Outgoing>, events: mpsc::Sender<Incoming>) {
    let mut segmenter = Segmenter::default();
    let mut carry = Vec::new();
    let mut pace = load::Pace::default();
    let mut ended = false;
    while !ended {
        let cuts = tokio::select! {
            frame = audio.recv() => match frame {
                Some(Outgoing::Binary(pcm)) => {
                    let heard = segment::to_16k(&mut carry, &pcm);
                    speakers.hear(&heard);
                    segmenter.push(&heard)
                }
                Some(Outgoing::Text(_)) => Vec::new(),
                // The session is closing: what was being said is a line.
                None => {
                    ended = true;
                    segmenter.finish().into_iter().collect()
                }
            },
            () = tokio::time::sleep(GAP), if segmenter.pending() => segmenter.finish().into_iter().collect(),
        };
        for cut in cuts {
            let (kind, whole, samples) = match cut {
                // Behind on the audio: skip the open line's preview and keep up.
                Cut::Partial(_) if !audio.is_empty() || audio.is_closed() => continue,
                Cut::Partial(samples) => ("transcript-partial", false, samples),
                Cut::Final(samples) => ("transcript-final", true, samples),
            };
            // Nobody is listening any more: there is no one to read it for.
            if events.is_closed() {
                return;
            }
            let began = std::time::Instant::now();
            let read = engine.read(&samples).await;
            if whole && read.is_ok() {
                let spoken = Duration::from_secs_f64(samples.len() as f64 / segment::RATE as f64);
                if let Some(behind) = pace.read(spoken, began.elapsed()) {
                    if events.send(Incoming::Behind(behind)).await.is_err() {
                        return;
                    }
                }
            }
            let event = match read {
                Ok(text) => Incoming::Text(json!({"type": kind, "text": text}).to_string()),
                Err(why) => Incoming::Closed(Some(why.to_owned())),
            };
            let closed = matches!(event, Incoming::Closed(_));
            if events.send(event).await.is_err() || closed {
                return;
            }
        }
    }
}

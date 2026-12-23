//! Session recording (`app/recorder.py`): every committed line of a start-to-stop run, on disk, in the layout a Python Relay wrote.
//!
//! ```text
//! <recordings dir>/20260920-143012/
//!     meta.json     run id, start/stop time, source language
//!     lines.jsonl   one committed caption line per row, as it happened
//! ```
//!
//! Off unless the operator turns it on. Lines arrive after the blocklist ran, so a blocked term never reaches the file. A recording
//! failure never stops an event: it is logged, and the run closes.
//!
//! [`Recorder::append`] is called as captions are committed, so it only queues: a thread of the recorder's own writes each line. The
//! other calls wait for that queue and the disk, and belong on a blocking thread.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard};

use relay_core::hub::LineEvent;
use serde_json::{json, Map, Value};

use crate::clock::{self, Zone};
use crate::exporting::TRANSCRIPTION_STREAM;

/// A run id is a timestamp, and it is used to build a path from an HTTP request. Nothing but this shape is ever accepted.
pub fn is_run_id(id: &str) -> bool {
    let (head, tail) = match id.split_once('-') {
        Some(p) => p,
        None => return false,
    };
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(head, 8) {
        return false;
    }
    match tail.split_once('-') {
        None => digits(tail, 6),
        Some((time, n)) => digits(time, 6) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()),
    }
}

/// Lines that may wait for the disk. Speech makes a few a second at most, so a full queue is a disk that has stopped answering.
const QUEUE_MAX: usize = 1024;

enum Job {
    Line { run: Arc<Run>, text: String },
    /// Answered once everything queued before it is written.
    Settle(SyncSender<()>),
}

struct Run {
    file: File,
    failed: AtomicBool,
    health: Health,
}

/// Fixed sentences for the status: the disk's own words go to the log.
pub const NOT_STARTED_SENTENCE: &str = "The recording could not be started, so this service is not being recorded. Check the recordings folder and the disk.";
pub const WRITE_FAILED_SENTENCE: &str = "The recording stopped: a line could not be written. Check the disk has room.";

#[derive(Default)]
struct Told {
    run: Option<String>,
    error: Option<&'static str>,
}

/// What the status says about the recording. Its own lock, so asking never waits for the disk.
#[derive(Clone, Default)]
pub struct Health(Arc<Mutex<Told>>);

impl Health {
    fn told(&self) -> MutexGuard<'_, Told> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `{on, run, error}`.
    pub fn status(&self) -> Value {
        let t = self.told();
        json!({"on": t.run.is_some() && t.error.is_none(), "run": t.run, "error": t.error})
    }
}

fn write_lines(jobs: &Receiver<Job>) {
    for job in jobs {
        match job {
            Job::Line { run, text } => {
                if run.failed.load(Ordering::Acquire) {
                    continue;
                }
                // One write straight to the file: the value of this file is that it survives the crash that loses everything else.
                if let Err(e) = (&run.file).write_all(text.as_bytes()) {
                    tracing::error!("Recording stopped, could not write line: {e}");
                    run.failed.store(true, Ordering::Release);
                    run.health.told().error = Some(WRITE_FAILED_SENTENCE);
                }
            }
            Job::Settle(done) => {
                let _ = done.send(());
            }
        }
    }
}

fn settle(queue: Option<&SyncSender<Job>>) {
    let Some(queue) = queue else { return };
    let (done, written) = sync_channel(1);
    if queue.send(Job::Settle(done)).is_ok() {
        let _ = written.recv();
    }
}

pub struct Recorder {
    root: Option<PathBuf>,
    keep_runs: usize,
    run_id: Option<String>,
    dir: Option<PathBuf>,
    run: Option<Arc<Run>>,
    queue: Option<SyncSender<Job>>,
    meta: Map<String, Value>,
    count: u64,
    now: fn() -> f64,
    zone: Zone,
    health: Health,
}

/// The recordings on disk as they stood when this was taken, so that reading or deleting them holds no lock on the recorder.
pub struct Library {
    root: Option<PathBuf>,
    /// The run being written and the lines in it so far.
    live: Option<(String, u64)>,
    queue: Option<SyncSender<Job>>,
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new(clock::wall, clock::utc)
    }
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

impl Recorder {
    pub fn new(now: fn() -> f64, zone: Zone) -> Self {
        Self { root: None, keep_runs: 20, run_id: None, dir: None, run: None, queue: None, meta: Map::new(), count: 0, now, zone, health: Health::default() }
    }

    pub fn configure(&mut self, root: &Path, keep_runs: i64) {
        self.root = Some(root.to_owned());
        self.keep_runs = keep_runs.max(1) as usize;
    }

    pub fn active(&self) -> bool {
        self.run.as_ref().is_some_and(|r| !r.failed.load(Ordering::Acquire))
    }

    fn writer(&mut self) -> std::io::Result<()> {
        if self.queue.is_none() {
            let (queue, jobs) = sync_channel(QUEUE_MAX);
            std::thread::Builder::new().name("caption-recorder".to_owned()).spawn(move || write_lines(&jobs))?;
            self.queue = Some(queue);
        }
        Ok(())
    }

    pub fn health(&self) -> Health {
        self.health.clone()
    }

    /// Recording is off: an earlier failure is no longer news.
    pub fn forget_failure(&self) {
        *self.health.told() = Told::default();
    }

    pub fn run_id(&self) -> Option<&str> {
        self.run_id.as_deref()
    }

    /// Open a new run directory. Returns its id, or `None` if it could not be created.
    pub fn start_run(&mut self, source_language: &str, targets: &[String]) -> Option<String> {
        self.finish_run();
        let root = self.root.clone()?;
        let started = (self.now)();
        let stamp = (self.zone)(started).run_stamp();
        let opened = (|| -> std::io::Result<(String, PathBuf, File)> {
            fs::create_dir_all(&root)?;
            let (mut id, mut dir) = (stamp.clone(), root.join(&stamp));
            // Two starts inside one second would otherwise land in the same directory and interleave two events in one file.
            let mut n = 1;
            while dir.exists() {
                n += 1;
                id = format!("{stamp}-{n}");
                dir = root.join(&id);
            }
            fs::create_dir_all(&dir)?;
            let file = OpenOptions::new().create(true).append(true).open(dir.join("lines.jsonl"))?;
            Ok((id, dir, file))
        })();
        let (id, dir, file) = match opened.and_then(|v| self.writer().map(|()| v)) {
            Ok(v) => v,
            Err(e) => {
                tracing::error!("Could not start recording: {e}");
                *self.health.told() = Told { run: None, error: Some(NOT_STARTED_SENTENCE) };
                return None;
            }
        };
        *self.health.told() = Told { run: Some(id.clone()), error: None };
        self.run = Some(Arc::new(Run { file, failed: AtomicBool::new(false), health: self.health.clone() }));
        self.run_id = Some(id.clone());
        self.dir = Some(dir.clone());
        self.count = 0;
        self.meta = match json!({
            "run_id": id, "started": started, "ended": null, "source_language": source_language, "targets": targets, "lines": 0,
        }) {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        self.write_meta();
        self.prune();
        tracing::info!("Recording run {id} to {}", dir.display());
        Some(id)
    }

    /// Queue one committed caption line, without waiting. A write error is logged and closes the run: a full disk should cost the
    /// transcript, not the event.
    pub fn append(&mut self, stream: &str, lang: &str, seq: u64, text: &str, t0: f64, t1: f64) {
        self.queue_row(&json!({"stream": stream, "lang": lang, "seq": seq, "t0": round3(t0), "t1": round3(t1), "text": text}));
    }

    /// [`Self::append`] a line as the hub committed it. A translation's row also names its source lines (`src`).
    pub fn append_line(&mut self, e: &LineEvent) {
        let mut row = json!({"stream": e.stream, "lang": e.lang, "seq": e.seq, "t0": round3(e.started), "t1": round3(e.ended), "text": e.text});
        if !e.sources.is_empty() {
            row["src"] = json!(e.sources);
        }
        self.queue_row(&row);
    }

    fn queue_row(&mut self, row: &Value) {
        let (Some(run), Some(queue)) = (self.run.as_ref().filter(|r| !r.failed.load(Ordering::Acquire)), self.queue.as_ref()) else { return };
        match queue.try_send(Job::Line { run: Arc::clone(run), text: format!("{row}\n") }) {
            Ok(()) => self.count += 1,
            Err(TrySendError::Full(_)) => tracing::error!("A caption line was not recorded: the disk is not keeping up"),
            Err(TrySendError::Disconnected(_)) => tracing::error!("A caption line was not recorded: the writer has stopped"),
        }
    }

    /// Close the open run and stamp its end time. Returns the run id.
    pub fn finish_run(&mut self) -> Option<String> {
        let run = self.run.take()?;
        settle(self.queue.as_ref());
        if run.failed.load(Ordering::Acquire) {
            return None;
        }
        drop(run);
        let id = self.run_id.clone();
        self.meta.insert("ended".into(), json!((self.now)()));
        self.meta.insert("lines".into(), json!(self.count));
        self.write_meta();
        tracing::info!("Recorded {} lines to run {}", self.count, id.as_deref().unwrap_or("?"));
        id
    }

    fn write_meta(&self) {
        let Some(dir) = &self.dir else { return };
        let text = serde_json::to_string_pretty(&self.meta).unwrap_or_default();
        // Written beside and renamed over, so a full disk or a power cut leaves the old file whole and not a short one.
        let (tmp, to) = (dir.join("meta.json.tmp"), dir.join("meta.json"));
        let written = File::create(&tmp).and_then(|mut f| {
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp, &to)
        });
        if let Err(e) = written {
            tracing::error!("Could not write run metadata: {e}");
        }
    }

    pub fn library(&self) -> Library {
        let live = self.run_id.clone().filter(|_| self.active()).map(|id| (id, self.count));
        Library { root: self.root.clone(), live, queue: self.queue.clone() }
    }

    pub fn run_dir(&self, run_id: &str) -> Option<PathBuf> {
        self.library().run_dir(run_id)
    }

    pub fn list_runs(&self) -> Vec<Value> {
        self.library().list_runs()
    }

    pub fn list_run(&self, run_id: &str) -> Option<Value> {
        self.library().list_run(run_id)
    }

    pub fn delete_run(&self, run_id: &str) -> bool {
        self.library().delete_run(run_id)
    }

    /// Drop the oldest runs beyond `keep_runs`. Runs at start, so the cap holds before an event fills the disk.
    fn prune(&self) {
        let library = self.library();
        let runs: Vec<String> = library.list_runs().iter().filter_map(|m| m.get("run_id").and_then(Value::as_str).map(str::to_owned)).collect();
        for id in runs.into_iter().skip(self.keep_runs) {
            if self.run_id.as_deref() == Some(id.as_str()) {
                continue;
            }
            tracing::info!("Pruning old recording {id}");
            library.delete_run(&id);
        }
    }
}

impl Library {
    /// The directory for `run_id`, or `None` if the id is not one we would have written.
    pub fn run_dir(&self, run_id: &str) -> Option<PathBuf> {
        let root = self.root.as_ref()?;
        if !is_run_id(run_id) {
            return None;
        }
        let d = root.join(run_id);
        d.is_dir().then_some(d)
    }

    /// Every recorded run, newest first, with the live one marked.
    pub fn list_runs(&self) -> Vec<Value> {
        settle(self.queue.as_ref());
        let Some(root) = self.root.as_ref().filter(|r| r.is_dir()) else { return Vec::new() };
        let Ok(entries) = fs::read_dir(root) else { return Vec::new() };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let d = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if !d.is_dir() || !is_run_id(&name) {
                continue;
            }
            out.extend(self.listed(&d, &name));
        }
        let started = |m: &Value| m.get("started").and_then(Value::as_f64).unwrap_or(0.0);
        out.sort_by(|a, b| started(b).total_cmp(&started(a)));
        out
    }

    /// One run as [`Self::list_runs`] lists it, reading only its own directory.
    pub fn list_run(&self, run_id: &str) -> Option<Value> {
        settle(self.queue.as_ref());
        self.listed(&self.run_dir(run_id)?, run_id)
    }

    fn listed(&self, dir: &Path, name: &str) -> Option<Value> {
        let mut meta = read_meta(dir, name)?;
        if let Some((_, count)) = self.live.as_ref().filter(|(id, _)| id == name) {
            // The open run's meta.json still says lines: 0, as it is stamped at stop: report what has been written so far.
            meta.insert("lines".into(), json!(count));
            meta.insert("recording".into(), json!(true));
            meta.insert("interrupted".into(), json!(false));
        }
        Some(Value::Object(meta))
    }

    /// Delete a finished run. The run being written is refused.
    pub fn delete_run(&self, run_id: &str) -> bool {
        let Some(d) = self.run_dir(run_id) else { return false };
        if self.live.as_ref().is_some_and(|(id, _)| id == run_id) {
            return false;
        }
        let _ = fs::remove_dir_all(&d);
        !d.exists()
    }
}

/// What can be told of a run whose meta.json is missing or cut short, from the folder itself. The start time matters: runs are
/// listed and pruned by it.
fn meta_from_lines(dir: &Path) -> Option<Map<String, Value>> {
    if !dir.join("meta.json").is_file() && !dir.join("lines.jsonl").is_file() {
        return None;
    }
    let lines = read_lines(dir);
    let modified = || fs::metadata(dir).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64());
    let started = lines.iter().find_map(|l| l.get("t0").and_then(Value::as_f64).filter(|t| *t > 0.0)).or_else(modified);
    let mut meta = Map::new();
    meta.insert("started".into(), json!(started));
    meta.insert("ended".into(), Value::Null);
    let spoken = lines.iter().find(|l| l.get("stream").and_then(Value::as_str) == Some(TRANSCRIPTION_STREAM));
    if let Some(lang) = spoken.and_then(|l| l.get("lang")) {
        meta.insert("source_language".into(), lang.clone());
    }
    Some(meta)
}

fn read_meta(dir: &Path, name: &str) -> Option<Map<String, Value>> {
    let stored = fs::read_to_string(dir.join("meta.json")).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let mut meta = match stored {
        Some(Value::Object(meta)) => meta,
        _ => meta_from_lines(dir)?,
    };
    meta.entry("run_id").or_insert_with(|| json!(name));
    meta.entry("lines").or_insert_with(|| json!(0));
    meta.insert("recording".into(), json!(false));
    if meta.get("ended").is_none_or(Value::is_null) {
        // Killed mid-run: the end was never stamped and the count in meta.json is still zero. The lines are on disk, so count them
        // and say plainly that this run was cut short.
        meta.insert("interrupted".into(), json!(true));
        meta.insert("lines".into(), json!(read_lines(dir).len()));
    }
    Some(meta)
}

/// Parse a run's lines.jsonl. A truncated final row, the shape a kill during a write leaves behind, is skipped.
pub fn read_lines(dir: &Path) -> Vec<Value> {
    let Ok(text) = fs::read_to_string(dir.join("lines.jsonl")) else { return Vec::new() };
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .filter(|row| row.is_object() && row.get("text").is_some_and(|t| t.as_str().is_some_and(|s| !s.is_empty())))
        .collect()
}

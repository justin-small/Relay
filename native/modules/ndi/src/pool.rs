//! The shared receiver pool (`Pool` of `service.py`, #294): one receiver per source however many listeners use it (the viewer, a multiview,
//! the router), closed when the last listener leaves. A receiver is a thread of `relay-ndi` that queues what arrives; this pool reads the queue
//! and hands each picture to its listeners on that thread, so a frame goes from the NDI library to a JPEG without leaving Rust.
//!
//! **Sound only** (issue 919). `acquire_audio` joins a receiver the source already has, and otherwise opens an audio-only one. A listener then
//! stays on that receiver until it leaves: moving live sound to another connection breaks it. So a picture receiver stays open while someone
//! still hears it, and a picture asked for after the sound opens its own receiver beside the audio-only one.
//!
//! **Pixels** (issue 919). A receiver copies a picture's pixels only when a listener says it is due one, or the scopes are.
//!
//! **Threads** (issue 782). A thread is started only for a source (and bandwidth) that nobody holds yet, and the last lease joins it,
//! so there are as many as receivers open, not as many as listeners or requests. They are not a shared worker pool because each one waits on
//! its own receiver and does that source's work in order; a slow picture must not delay another source's sound. Under load a receiver accounts
//! for six threads in all: this one, `relay-ndi`'s capture thread and four inside the NDI library.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

use relay_ndi::find::SourceInfo;
use relay_ndi::recv::{Audio, Bandwidth, Event, Receiver, Video};
use tokio::sync::Notify;

use crate::analysis::Analyzer;
use crate::sync::Mutex;

/// A source's low-bandwidth receiver is a pool entry of its own, under this suffix.
pub const LOW: &str = "\u{0}low";
/// And its audio-only receiver under this one.
const SOUND: &str = "\u{0}audio";
/// How long a receiver waits for its source to show on the network before giving up.
const LOCATE_SECONDS: f64 = 3.0;
const POLL: Duration = Duration::from_millis(500);
/// How long after a source could not be received before it is tried again.
const OPEN_AGAIN: Duration = Duration::from_secs(2);
const PERF_EVERY_S: f64 = 2.0;

pub type OnVideo = Arc<dyn Fn(&Video) + Send + Sync>;
pub type OnAudio = Arc<dyn Fn(&Audio) + Send + Sync>;

/// A version that goes up on every change, and a way to wait for it (the page long-polls it). Cheap to share: the pool's receiver threads bump it.
#[derive(Default)]
pub struct Changes {
    version: AtomicU64,
    notify: Notify,
}

impl Changes {
    pub fn bump(&self) {
        self.version.fetch_add(1, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::SeqCst)
    }

    /// Return when the version differs from `since`, or after `timeout`.
    pub async fn wait(&self, since: u64, timeout: Duration) {
        if self.version() != since {
            return;
        }
        let notified = self.notify.notified();
        let _ = tokio::time::timeout(timeout, notified).await;
    }
}

/// What the pool learned about a source from its frames.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
}

/// A listener's wish for pictures.
#[derive(Clone)]
pub struct Picture {
    /// Whether the next picture would be used. Asked on the capture thread for each one, so it must be quick.
    pub due: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Called with each picture that has pixels, on the receiver's pool thread.
    pub on: OnVideo,
}

impl Picture {
    /// Every picture.
    pub fn every(on: OnVideo) -> Picture {
        Picture { due: Arc::new(|| true), on }
    }
}

#[derive(Clone)]
struct Listener {
    id: u64,
    /// Wants the sound and has no use for the picture.
    sound_only: bool,
    video: Option<Picture>,
    audio: Option<OnAudio>,
}

struct Entry {
    key: String,
    source: String,
    bandwidth: Bandwidth,
    /// Shared so that each frame takes a handle, not a copy; joining and leaving make a new list.
    listeners: Mutex<Arc<Vec<Listener>>>,
    stop: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
    error: Mutex<String>,
    /// Set once it is open. Weak: the pool thread owns the receiver, whose pixel gate holds this entry.
    receiver: OnceLock<Weak<Receiver>>,
}

impl Entry {
    fn listeners(&self) -> Arc<Vec<Listener>> {
        self.listeners.lock().map_or_default(|l| Arc::clone(&l))
    }

    fn failed(&self) -> bool {
        self.error.lock().is_ok_and(|e| !e.is_empty())
    }
}

type Entries = HashMap<String, Arc<Entry>>;

fn key_of(source: &str, bandwidth: Bandwidth) -> String {
    match bandwidth {
        Bandwidth::Highest => source.to_owned(),
        Bandwidth::Lowest => format!("{source}{LOW}"),
        Bandwidth::AudioOnly => format!("{source}{SOUND}"),
    }
}

fn keys_of(source: &str) -> [String; 3] {
    [Bandwidth::Highest, Bandwidth::Lowest, Bandwidth::AudioOnly].map(|b| key_of(source, b))
}

/// The receiver of `source` that a new sound listener joins: a picture receiver before the audio-only one, none that has failed.
fn receiver_with_sound(entries: &Entries, source: &str) -> Option<Bandwidth> {
    keys_of(source).iter().filter_map(|k| entries.get(k)).find(|e| !e.failed()).map(|e| e.bandwidth)
}

/// The receiver of `source` that listener `id` is on.
fn held_by(entries: &Entries, source: &str, id: u64) -> Option<Arc<Entry>> {
    keys_of(source).iter().filter_map(|k| entries.get(k)).find(|e| e.listeners().iter().any(|x| x.id == id)).cloned()
}

/// How a receiver is opened: the real one connects through the NDI runtime; a test gives its own.
pub type Opener = Arc<dyn Fn(&str, Bandwidth) -> Result<Receiver, String> + Send + Sync>;

/// A source's address when discovery has it, so a receiver can be opened without looking for it.
pub type Known = Arc<dyn Fn(&str) -> Option<SourceInfo> + Send + Sync>;

pub struct Pool {
    entries: Mutex<Entries>,
    info: Mutex<HashMap<String, Info>>,
    changes: Arc<Changes>,
    analyzer: Option<Arc<Analyzer>>,
    next_id: AtomicU64,
    open: Opener,
}

/// A listener's hold on a source's receiver. Letting go of it (`release`, or dropping it) is safe to do twice.
pub struct Lease {
    pool: Arc<Pool>,
    source: String,
    id: u64,
    done: AtomicBool,
}

impl Lease {
    pub fn release(&self) {
        if !self.done.swap(true, Ordering::SeqCst) {
            self.pool.release(&self.source, self.id);
        }
    }

    /// Whether the NDI library has the source connected now; `None` while its receiver is not open. It asks the library, so it is
    /// not for the frame path.
    pub fn connected(&self) -> Option<bool> {
        let entry = held_by(&*self.pool.entries.lock().ok()?, &self.source, self.id)?;
        Some(entry.receiver.get()?.upgrade()?.connected())
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.release();
    }
}

impl Pool {
    pub fn new(changes: Arc<Changes>, analyzer: Option<Arc<Analyzer>>, known: Known) -> Arc<Pool> {
        Self::with_opener(changes, analyzer, Arc::new(move |name, bandwidth| match known(name) {
            Some(source) => Receiver::open_source(&source, bandwidth),
            None => Receiver::open(name, bandwidth, LOCATE_SECONDS),
        }))
    }

    pub fn with_opener(changes: Arc<Changes>, analyzer: Option<Arc<Analyzer>>, open: Opener) -> Arc<Pool> {
        Arc::new(Pool { entries: Mutex::default(), info: Mutex::default(), changes, analyzer, next_id: AtomicU64::new(1), open })
    }

    /// Hold `source`'s picture receiver (its low-bandwidth one when `low`). `video` gets the pictures it is due; without it the
    /// pictures are still received and timed, but their pixels are not copied. `audio` is called with each chunk of sound.
    pub fn acquire(self: &Arc<Self>, source: &str, low: bool, video: Option<Picture>, audio: Option<OnAudio>) -> Option<Lease> {
        let bandwidth = if low { Bandwidth::Lowest } else { Bandwidth::Highest };
        self.join(source, Some(bandwidth), video, audio)
    }

    /// Hear `source` and nothing else: from a receiver it already has, otherwise from an audio-only one.
    pub fn acquire_audio(self: &Arc<Self>, source: &str, audio: OnAudio) -> Option<Lease> {
        self.join(source, None, None, Some(audio))
    }

    /// Add a listener to the receiver of `bandwidth`, or (`None`, sound only) to whichever serves sound now.
    fn join(self: &Arc<Self>, source: &str, bandwidth: Option<Bandwidth>, video: Option<Picture>, audio: Option<OnAudio>) -> Option<Lease> {
        if source.is_empty() {
            return None;
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let listener = Listener { id, sound_only: bandwidth.is_none(), video, audio };
        {
            let mut entries = self.entries.lock().ok()?;
            let bandwidth = bandwidth.or_else(|| receiver_with_sound(&entries, source)).unwrap_or(Bandwidth::AudioOnly);
            let key = key_of(source, bandwidth);
            if let Some(e) = entries.get(&key) {
                Arc::make_mut(&mut *e.listeners.lock().ok()?).push(listener);
            } else {
                let entry = self.start(source, bandwidth, vec![listener])?;
                entries.insert(key, entry);
            }
        }
        self.changes.bump();
        Some(Lease { pool: Arc::clone(self), source: source.to_owned(), id, done: AtomicBool::new(false) })
    }

    fn start(self: &Arc<Self>, source: &str, bandwidth: Bandwidth, listeners: Vec<Listener>) -> Option<Arc<Entry>> {
        let entry = Arc::new(Entry {
            key: key_of(source, bandwidth),
            source: source.to_owned(),
            bandwidth,
            listeners: Mutex::new(Arc::new(listeners)),
            stop: AtomicBool::new(false),
            thread: Mutex::default(),
            error: Mutex::default(),
            receiver: OnceLock::new(),
        });
        let (pool, e2) = (Arc::clone(self), Arc::clone(&entry));
        let handle = std::thread::Builder::new().name("relay-ndi-pool".into()).spawn(move || pool.run(&e2)).ok()?;
        *entry.thread.lock().ok()? = Some(handle);
        Some(entry)
    }

    fn release(&self, source: &str, id: u64) {
        let gone = {
            let Ok(mut entries) = self.entries.lock() else { return };
            let Some(held) = held_by(&entries, source, id) else { return };
            if let Ok(mut l) = held.listeners.lock() {
                Arc::make_mut(&mut l).retain(|x| x.id != id);
            }
            if held.listeners().is_empty() { entries.remove(&held.key) } else { None }
        };
        if let Some(e) = gone {
            Self::stop_entry(&e);
        }
        self.changes.bump();
    }

    fn stop_entry(e: &Arc<Entry>) {
        e.stop.store(true, Ordering::SeqCst);
        let t = e.thread.lock().ok().and_then(|mut t| t.take());
        if let Some(t) = t {
            if t.thread().id() != std::thread::current().id() {
                // It may be waiting to try its source again.
                t.thread().unpark();
                let _ = t.join();
            }
        }
    }

    /// The receiver for `e`, trying again until its source shows or nobody wants it (`None`).
    fn open_until_stopped(&self, e: &Entry) -> Option<Receiver> {
        // Tried at once, even for a listener that has already gone: the thread may only now have started.
        loop {
            match (self.open)(&e.source, e.bandwidth) {
                Ok(rx) => {
                    if let Ok(mut err) = e.error.lock() {
                        err.clear();
                    }
                    self.changes.bump();
                    return Some(rx);
                }
                Err(why) => {
                    let first = e.error.lock().is_ok_and(|mut err| {
                        let first = err.is_empty();
                        "Could not receive that source.".clone_into(&mut err);
                        first
                    });
                    if first {
                        tracing::info!("NDI cannot receive a source yet: {why}");
                        self.changes.bump();
                    }
                }
            }
            let again = std::time::Instant::now() + OPEN_AGAIN;
            while !e.stop.load(Ordering::SeqCst) {
                let left = again.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    break;
                }
                std::thread::park_timeout(left);
            }
            if e.stop.load(Ordering::SeqCst) {
                return None;
            }
        }
    }

    fn run(&self, e: &Arc<Entry>) {
        let Some(rx) = self.open_until_stopped(e).map(Arc::new) else { return };
        let _ = e.receiver.set(Arc::downgrade(&rx));
        // An audio-only receiver measures nothing: the analyzer's numbers are about the picture receivers.
        let analyzer = self.analyzer.as_ref().filter(|_| e.bandwidth != Bandwidth::AudioOnly);
        let low = e.bandwidth == Bandwidth::Lowest;
        let (entry, scopes) = (Arc::clone(e), analyzer.cloned());
        rx.set_pixel_gate(Box::new(move || {
            entry.listeners().iter().any(|x| x.video.as_ref().is_some_and(|v| (v.due)())) || scopes.as_ref().is_some_and(|a| a.wants_pixels(&entry.key))
        }));
        let mut perf_at = 0.0;
        // Kept between frames, so a running picture looks neither up again.
        let mut track = None;
        let mut info = None;
        while !e.stop.load(Ordering::SeqCst) {
            let event = rx.next(POLL);
            if let Some(a) = analyzer {
                let at = crate::analysis::now();
                if at - perf_at >= PERF_EVERY_S {
                    perf_at = at;
                    a.on_perf(&e.key, rx.counts().video_dropped);
                }
            }
            match event {
                Some(Event::Video(v, arrived)) => {
                    if let Some(a) = analyzer {
                        a.video(a.live(&mut track, &e.key), &e.source, low, &v, arrived);
                    }
                    let now = Info { width: v.width, height: v.height, fps: v.fps };
                    if !low && info != Some(now) {
                        info = Some(now);
                        self.note(&e.source, now);
                    }
                    if !v.data.is_empty() {
                        for p in e.listeners().iter().filter_map(|x| x.video.as_ref()) {
                            (p.on)(&v);
                        }
                    }
                }
                Some(Event::Audio(a)) => {
                    if let Some(an) = analyzer {
                        an.audio(an.live(&mut track, &e.key), &e.source, low, &a);
                    }
                    for cb in e.listeners().iter().filter_map(|x| x.audio.as_ref()) {
                        cb(&a);
                    }
                }
                Some(Event::Meta(xml)) => {
                    if let Some(a) = analyzer {
                        a.on_meta(&e.key, &xml);
                    }
                }
                None => {}
            }
        }
        rx.close();
        if let Some(a) = analyzer {
            a.drop_key(&e.key);
        }
    }

    fn note(&self, source: &str, now: Info) {
        let changed = self.info.lock().is_ok_and(|mut m| m.insert(source.to_owned(), now) != Some(now));
        if changed {
            self.changes.bump();
        }
    }

    /// What the frames of `source` last said about its size and rate.
    pub fn info(&self, source: &str) -> Option<Info> {
        self.info.lock().ok()?.get(source).copied()
    }

    /// Picture listeners per source (the low-bandwidth receivers and those who only listen are not counted).
    pub fn counts(&self) -> HashMap<String, usize> {
        let Ok(entries) = self.entries.lock() else { return HashMap::new() };
        entries
            .values()
            .filter(|e| e.bandwidth == Bandwidth::Highest)
            .map(|e| (e.source.clone(), e.listeners().iter().filter(|l| !l.sound_only).count()))
            .filter(|(_, n)| *n > 0)
            .collect()
    }

    /// The receivers open for `source`.
    pub fn receivers(&self, source: &str) -> Vec<Bandwidth> {
        let Ok(entries) = self.entries.lock() else { return Vec::new() };
        keys_of(source).iter().filter_map(|k| entries.get(k).map(|e| e.bandwidth)).collect()
    }

    /// Why a source could not be received, if it could not.
    pub fn error(&self, source: &str) -> String {
        self.entries.lock().ok().and_then(|m| m.get(source).and_then(|e| e.error.lock().ok().map(|x| x.clone()))).unwrap_or_default()
    }

    pub fn close_all(&self) {
        let all: Vec<Arc<Entry>> = self.entries.lock().map_or_default(|mut m| m.drain().map(|(_, e)| e).collect());
        for e in &all {
            e.stop.store(true, Ordering::SeqCst);
        }
        for e in &all {
            Self::stop_entry(e);
        }
        if let Ok(mut i) = self.info.lock() {
            i.clear();
        }
    }
}

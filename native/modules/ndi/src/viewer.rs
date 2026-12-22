//! The NDI single-source viewer (`viewer.py`, #296): one source, re-served to browsers as MJPEG.
//!
//! A **feed** is one source being watched. It holds a lease on the shared receiver pool (so ten people watching one camera, or the viewer
//! plus a multiview, cost one receiver), encodes the newest frame to JPEG at most `view_fps` times a second on the receiver's thread, and hands
//! that same JPEG to every browser watching it. Nothing is encoded while nobody watches or is ready for a frame, and a feed closes (and gives its lease back) when its
//! last viewer leaves. `view_max` feeds can be open at once; a viewer beyond that is told to try later.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use relay_ndi::recv::Video;
use tokio::sync::watch;

use crate::pool::{Lease, Picture, Pool};
use crate::sync::Mutex;

pub const BOUNDARY: &str = "relayndiframe";
/// A viewer waits this long for a frame before the stream gives up and the browser retries.
pub const IDLE_WAIT: Duration = Duration::from_secs(10);

/// The viewer's limits, read each frame so a change of settings applies at once.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub fps: u32,
    pub width: u32,
    pub quality: u8,
    pub max: usize,
    /// The operator's picture detail: NDI's reduced-size stream instead of the full picture.
    pub low: bool,
}

impl Limits {
    pub fn from_settings(s: &serde_json::Value) -> Limits {
        let n = |k: &str, d: i64| s[k].as_i64().unwrap_or(d);
        Limits { fps: n("view_fps", 15).max(1) as u32, width: n("view_width", 1280).max(2) as u32, quality: n("view_quality", 60).clamp(1, 100) as u8, max: n("view_max", 4).max(1) as usize, low: s["view_bandwidth"] == "low" }
    }
}

/// The newest JPEG, framed as a multipart part, and its sequence number (0 before the first).
type Latest = (u64, Bytes);

pub struct Feed {
    pub source: String,
    viewers: AtomicI64,
    tx: watch::Sender<Latest>,
    last: Mutex<Option<Instant>>,
    failed: AtomicBool,
    /// Set when nothing more will be published.
    done: AtomicBool,
    lease: Mutex<Option<Lease>>,
    /// A panel's feed: the panel's rotation, and the quality that keeps its frames small enough for Wi-Fi.
    glass: Option<(u16, AtomicU8)>,
}

/// A panel's link carries about 9 Mbit/s, which at 30 frames a second is this many bytes a frame.
const PANEL_FRAME_BYTES: usize = 36 * 1024;
const PANEL_QUALITY: (u8, u8) = (20, 75);

/// The quality for the next frame, after one of `size` bytes at `quality`.
fn next_quality(quality: u8, size: usize) -> u8 {
    if size > PANEL_FRAME_BYTES {
        quality.saturating_sub(5).max(PANEL_QUALITY.0)
    } else if size < PANEL_FRAME_BYTES * 3 / 4 {
        quality.saturating_add(2).min(PANEL_QUALITY.1)
    } else {
        quality
    }
}

impl Feed {
    /// Hold the receiver this feed is fed from; `false` when the feed cannot take it.
    pub(crate) fn hold(&self, lease: Lease) -> bool {
        match self.lease.lock() {
            Ok(mut slot) => {
                *slot = Some(lease);
                true
            }
            Err(_) => false,
        }
    }

    /// Give the receiver back.
    pub(crate) fn release(&self) {
        let lease = self.lease.lock().ok().and_then(|mut l| l.take());
        drop(lease);
    }

    /// Nothing more will be published: every browser's wait ends.
    pub(crate) fn finish(&self) {
        self.done.store(true, Ordering::SeqCst);
        self.tx.send_modify(|_| {});
    }

    /// Every browser is gone: forget them and give the receiver back.
    pub(crate) fn end(&self) {
        self.viewers.store(0, Ordering::SeqCst);
        self.release();
    }

    pub(crate) fn new(source: &str) -> Arc<Feed> {
        Feed::with_glass(source, None)
    }

    fn with_glass(source: &str, turn: Option<u16>) -> Arc<Feed> {
        Arc::new(Feed {
            source: source.to_owned(),
            viewers: AtomicI64::new(1),
            tx: watch::channel((0, Bytes::new())).0,
            last: Mutex::new(None),
            failed: AtomicBool::new(false),
            done: AtomicBool::new(false),
            lease: Mutex::new(None),
            glass: turn.map(|t| (t, AtomicU8::new(50))),
        })
    }

    /// What `Viewers` keeps this feed under: one source turned two ways is two feeds.
    fn key(source: &str, turn: Option<u16>) -> String {
        turn.map_or_else(|| source.to_owned(), |t| format!("{source}\u{1}{t}"))
    }

    /// Whether a picture arriving now would be encoded: a browser is waiting and `view_fps` allows another.
    pub(crate) fn due(&self, limits: Limits) -> bool {
        self.viewers.load(Ordering::SeqCst) > 0
            && self.tx.receiver_count() > 0
            && self.last.lock().is_ok_and(|l| l.is_none_or(|l| l.elapsed() >= Duration::from_secs_f64(1.0 / f64::from(limits.fps))))
    }

    /// A picture from the receiver's thread: encode it if a browser is waiting and `view_fps` allows, and publish it.
    /// A stream whose browser has stopped reading is not polled, so nobody waits and nothing is converted (issue 781).
    pub fn on_frame(&self, v: &Video, limits: Limits) {
        if v.data.is_empty() || !self.due(limits) {
            return;
        }
        if let Ok(mut last) = self.last.lock() {
            *last = Some(Instant::now());
        }
        let (width, height) = (v.width as usize, v.height as usize);
        let encoded = match &self.glass {
            Some((turn, quality)) => {
                let now = quality.load(Ordering::Relaxed);
                relay_ndi::picture::glass_jpeg(&v.data, width, height, v.fourcc, *turn, now).inspect(|j| quality.store(next_quality(now, j.len()), Ordering::Relaxed))
            }
            None => relay_ndi::picture::jpeg(&v.data, width, height, v.fourcc, limits.width as usize, limits.quality),
        };
        match encoded {
            Some(jpeg) => self.publish(jpeg),
            None => self.failed.store(true, Ordering::SeqCst),
        }
    }

    /// Set the newest picture and wake every browser waiting for one (any thread). Framed here, once, and shared by every browser.
    pub fn publish(&self, jpeg: Vec<u8>) {
        let framed = part(&jpeg);
        self.tx.send_modify(|(seq, bytes)| {
            *seq += 1;
            *bytes = framed;
        });
    }

    /// Whether a browser is waiting for a picture now.
    pub(crate) fn watched(&self) -> bool {
        self.tx.receiver_count() > 0
    }

    pub(crate) fn add_viewer(&self) {
        self.viewers.fetch_add(1, Ordering::SeqCst);
    }

    /// One viewer fewer; the number left.
    pub(crate) fn remove_viewer(&self) -> i64 {
        self.viewers.fetch_sub(1, Ordering::SeqCst) - 1
    }

    pub fn viewers(&self) -> i64 {
        self.viewers.load(Ordering::SeqCst)
    }

    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::SeqCst)
    }

    /// (sequence, multipart part) of a frame newer than `after`, waiting for one; `None` when none came within `timeout`.
    pub async fn next(&self, after: u64, timeout: Duration) -> Option<(u64, Bytes)> {
        let mut rx = self.tx.subscribe();
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            {
                let cur = rx.borrow_and_update();
                if self.done.load(Ordering::SeqCst) {
                    return None;
                }
                if cur.0 != after && !cur.1.is_empty() {
                    return Some((cur.0, cur.1.clone()));
                }
            }
            tokio::time::timeout_at(deadline, rx.changed()).await.ok()?.ok()?;
        }
    }
}

/// Something a browser watches as a stream of JPEG frames: one source, or a composed multiview.
pub trait Frames: Send + Sync + 'static {
    /// (sequence, multipart part) of a frame newer than `after`, waiting up to `timeout` for one.
    fn next(&self, after: u64, timeout: Duration) -> impl std::future::Future<Output = Option<(u64, Bytes)>> + Send;
}

impl Frames for Feed {
    async fn next(&self, after: u64, timeout: Duration) -> Option<(u64, Bytes)> {
        Feed::next(self, after, timeout).await
    }
}

/// One part of the multipart body: the boundary, the headers and the JPEG.
pub fn part(jpeg: &[u8]) -> Bytes {
    let mut out = format!("--{BOUNDARY}\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", jpeg.len()).into_bytes();
    out.extend_from_slice(jpeg);
    out.extend_from_slice(b"\r\n");
    Bytes::from(out)
}

pub struct Viewers {
    pool: Arc<Pool>,
    settings: Arc<dyn Fn() -> Limits + Send + Sync>,
    feeds: Mutex<HashMap<String, Arc<Feed>>>,
}

impl Viewers {
    pub fn new(pool: Arc<Pool>, settings: Arc<dyn Fn() -> Limits + Send + Sync>) -> Viewers {
        Viewers { pool, settings, feeds: Mutex::default() }
    }

    /// Start (or join) the feed for `source`. `None` when it cannot be received, or `view_max` other sources are already being watched.
    pub fn open(&self, source: &str) -> Option<Arc<Feed>> {
        self.open_as(source, None)
    }

    /// As `open`, for a panel whose rotation is `turn`: pictures of its whole glass.
    pub fn open_glass(&self, source: &str, turn: u16) -> Option<Arc<Feed>> {
        self.open_as(source, Some(turn))
    }

    fn open_as(&self, source: &str, turn: Option<u16>) -> Option<Arc<Feed>> {
        let key = Feed::key(source, turn);
        let mut feeds = self.feeds.lock().ok()?;
        if let Some(f) = feeds.get(&key) {
            f.add_viewer();
            return Some(Arc::clone(f));
        }
        let limits = (self.settings)();
        if feeds.len() >= limits.max {
            return None;
        }
        let feed = Feed::with_glass(source, turn);
        let (f2, settings) = (Arc::clone(&feed), Arc::clone(&self.settings));
        let (f3, s3) = (Arc::clone(&feed), Arc::clone(&settings));
        let picture = Picture { due: Arc::new(move || f3.due(s3())), on: Arc::new(move |v| f2.on_frame(v, settings())) };
        let lease = self.pool.acquire(source, limits.low, Some(picture), None)?;
        if !feed.hold(lease) {
            return None;
        }
        feeds.insert(key, Arc::clone(&feed));
        Some(feed)
    }

    /// A viewer left: the last one to go closes the feed and gives the receiver back.
    pub fn close(&self, feed: &Arc<Feed>) {
        let last = {
            let Ok(mut feeds) = self.feeds.lock() else { return };
            if feed.remove_viewer() > 0 {
                return;
            }
            let key = Feed::key(&feed.source, feed.glass.as_ref().map(|g| g.0));
            if feeds.get(&key).is_some_and(|f| Arc::ptr_eq(f, feed)) {
                feeds.remove(&key);
            }
            true
        };
        if last {
            feed.release();
        }
    }

    pub fn count(&self) -> HashMap<String, i64> {
        self.feeds.lock().map_or_default(|f| f.iter().map(|(s, f)| (s.clone(), f.viewers())).collect())
    }

    pub fn close_all(&self) {
        let all: Vec<Arc<Feed>> = self.feeds.lock().map_or_default(|mut f| f.drain().map(|(_, f)| f).collect());
        for f in all {
            f.end();
        }
    }
}

#[cfg(test)]
mod panel_quality_tests {
    use super::*;

    #[test]
    fn the_quality_follows_the_frame_size_within_its_bounds() {
        assert_eq!(next_quality(50, PANEL_FRAME_BYTES + 1), 45);
        assert_eq!(next_quality(50, PANEL_FRAME_BYTES), 50);
        assert_eq!(next_quality(50, 1000), 52);
        assert_eq!(next_quality(PANEL_QUALITY.0, usize::MAX), PANEL_QUALITY.0);
        assert_eq!(next_quality(PANEL_QUALITY.1, 0), PANEL_QUALITY.1);
    }
}

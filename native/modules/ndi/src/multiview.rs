//! NDI multiview (`multiview.py`, #297): many NDI sources on one page, composed on the server into a single MJPEG picture.
//!
//! A multiview is composed once however many browsers watch it: it holds a lease on the shared receiver pool for each source in it, draws the
//! boxes at most `view_fps` times a second, and hands the same JPEG to every browser, the way a single-source feed does (`viewer.rs`). Nothing
//! is composed, and every lease is given back, while nobody is watching.
//!
//! The tally border (core's tally board) and the "next service" countdown (the plan's next start) come from other modules through `Env`;
//! with none on, a box has no border and the countdown says "No service time".

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use relay_core::caps::PictureTap;
use relay_ndi::picture;
use serde_json::Value;

use crate::analysis::Analyzer;
use crate::font;
use crate::pool::{Lease, Pool};
use crate::sync::Mutex;
use crate::viewer::{Feed, Limits};

pub const SIGNAL_LOST: Duration = Duration::from_secs(3);
pub const GAP: i64 = 4;
pub const MAX_METER_BARS: usize = 8;

const BG: [u8; 3] = [14, 14, 16];
const OUTLINE: [u8; 3] = [40, 40, 44];
const TEXT: [u8; 3] = [235, 235, 235];

/// A box of a layout: column, row, columns across, rows down.
pub type Cell = (i64, i64, i64, i64);

/// (columns, rows, the big box).
pub fn layout(name: &str) -> Option<(i64, i64, Option<Cell>)> {
    Some(match name {
        "2x2" => (2, 2, None),
        "3x3" => (3, 3, None),
        "4x4" => (4, 4, None),
        "1+5" => (3, 3, Some((0, 0, 2, 2))),
        "1+7" => (4, 4, Some((0, 0, 3, 3))),
        _ => return None,
    })
}

/// The boxes of a layout as (column, row, columns, rows), the big one first.
pub fn cells(name: &str) -> Vec<(i64, i64, i64, i64)> {
    let Some((cols, rows, big)) = layout(name) else { return Vec::new() };
    let mut out: Vec<(i64, i64, i64, i64)> = big.into_iter().collect();
    let taken = |c: i64, r: i64| big.is_some_and(|(bc, br, bw, bh)| c >= bc && c < bc + bw && r >= br && r < br + bh);
    for r in 0..rows {
        for c in 0..cols {
            if !taken(c, r) {
                out.push((c, r, 1, 1));
            }
        }
    }
    out
}

pub fn countdown_text(seconds: f64) -> String {
    if seconds <= 0.0 {
        return "Starting".to_owned();
    }
    let s = seconds as i64;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// Seconds until the clock next reads `at` (HH:MM), today or tomorrow, from a local time of day in seconds.
pub fn seconds_until(at: &str, now_secs_of_day: i64) -> i64 {
    let (h, m) = (at[..2].parse::<i64>().unwrap_or(0), at[3..].parse::<i64>().unwrap_or(0));
    let d = (h * 3600 + m * 60) - now_secs_of_day;
    if d > 0 {
        d
    } else {
        d + 86400
    }
}

/// The wall clock in the Relay time zone.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub secs_of_day: i64,
}

impl Clock {
    /// `07:05:09`, 24 hours.
    pub fn text24(self) -> String {
        format!("{:02}:{:02}:{:02}", self.secs_of_day / 3600 % 24, self.secs_of_day / 60 % 60, self.secs_of_day % 60)
    }

    /// `7:05:09 AM`, the way Python's `%I:%M:%S %p` with the leading zero cut.
    pub fn text(self) -> String {
        let (h, m, s) = (self.secs_of_day / 3600, self.secs_of_day / 60 % 60, self.secs_of_day % 60);
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        format!("{h12}:{m:02}:{s:02} {}", if h < 12 { "AM" } else { "PM" })
    }
}

// ------------------------------------------------------------------------------------------------- the canvas
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, rgb: BG.iter().copied().cycle().take(w * h * 3).collect() }
    }

    /// Back to the empty background, for the next picture.
    pub fn clear(&mut self) {
        self.rgb.as_chunks_mut::<3>().0.fill(BG);
    }

    fn put(&mut self, x: i64, y: i64, c: [u8; 3]) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let i = (y as usize * self.w + x as usize) * 3;
            self.rgb[i..i + 3].copy_from_slice(&c);
        }
    }

    pub fn fill(&mut self, x: i64, y: i64, w: i64, h: i64, c: [u8; 3]) {
        for yy in y.max(0)..(y + h).min(self.h as i64) {
            for xx in x.max(0)..(x + w).min(self.w as i64) {
                self.put(xx, yy, c);
            }
        }
    }

    pub fn outline(&mut self, x: i64, y: i64, w: i64, h: i64, c: [u8; 3]) {
        self.fill(x, y, w, 1, c);
        self.fill(x, y + h - 1, w, 1, c);
        self.fill(x, y, 1, h, c);
        self.fill(x + w - 1, y, 1, h, c);
    }

    pub fn text(&mut self, text: &str, x: i64, y: i64, scale: usize, c: [u8; 3]) {
        let mut dots = Vec::new();
        font::draw(text, scale, |px, py| dots.push((px, py)));
        for (px, py) in dots {
            self.put(x + px as i64, y + py as i64, c);
        }
    }

    pub fn centre(&mut self, text: &str, rect: (i64, i64, i64, i64), scale: usize) {
        let (x, y, w, h) = rect;
        let (tw, th) = (font::width(text, scale) as i64, font::height(scale) as i64);
        self.text(text, x + (w - tw) / 2, y + (h - th) / 2, scale, TEXT);
    }

    pub fn label(&mut self, text: &str, rect: (i64, i64, i64, i64), scale: usize) {
        if text.is_empty() {
            return;
        }
        let (x, y, w, _) = rect;
        let (tw, th) = (font::width(text, scale) as i64, font::height(scale) as i64);
        self.fill(x, y, w.min(tw + 14), th + 8, [0, 0, 0]);
        self.text(text, x + 6, y + 4, scale, [255, 255, 255]);
    }

    /// Paste `rgb` (a `w` by `h` picture) at (x, y).
    pub fn paste(&mut self, rgb: &[u8], w: usize, h: usize, x: i64, y: i64) {
        // The part of the picture that lands on the canvas, clipped once.
        let left = usize::try_from(-x).unwrap_or(0).min(w);
        let top = usize::try_from(-y).unwrap_or(0).min(h);
        let right = usize::try_from(self.w as i64 - x).unwrap_or(0).min(w);
        let bottom = usize::try_from(self.h as i64 - y).unwrap_or(0).min(h);
        if left >= right {
            return;
        }
        let len = (right - left) * 3;
        for row in top..bottom {
            let s = (row * w + left) * 3;
            let d = ((y + row as i64) as usize * self.w + (x + left as i64) as usize) * 3;
            if let (Some(to), Some(from)) = (self.rgb.get_mut(d..d + len), rgb.get(s..s + len)) {
                to.copy_from_slice(from);
            }
        }
    }

    pub fn jpeg(&self, quality: u8) -> Option<Vec<u8>> {
        picture::jpeg_rgb(&self.rgb, self.w, self.h, quality)
    }
}

/// The widest a `width` by `height` source may be drawn and still fit a `w` by `h` box, keeping its shape.
pub fn fit_width(width: usize, height: usize, w: usize, h: usize) -> usize {
    w.min(h.saturating_mul(width) / height.max(1))
}

// ------------------------------------------------------------------------------------------------- one multiview being watched
struct Tile {
    rgb: Arc<picture::Rgb>,
    at: Instant,
}

/// The tally as read for one picture: the camera number of each source, and the cameras' state.
struct Tally {
    numbers: Value,
    cameras: Vec<Value>,
}

impl Tally {
    /// Red when the source's camera is on program, green on preview, else none.
    fn colour(&self, source: &str, lent: i64) -> Option<[u8; 3]> {
        let n = self.numbers[source].as_i64().or(Some(lent)).filter(|n| *n > 0)?;
        let cam = self.cameras.iter().find(|c| c["n"].as_i64() == Some(n))?;
        if cam["program"] == true {
            Some([224, 49, 49])
        } else if cam["preview"] == true {
            Some([47, 158, 68])
        } else {
            None
        }
    }
}

pub struct Compositor {
    feed: Arc<Feed>,
    mv: Value,
    width: usize,
    height: usize,
    rects: Vec<(i64, i64, i64, i64)>,
    tiles: Arc<Mutex<HashMap<usize, Tile>>>,
    leases: Mutex<Vec<Lease>>,
    /// Boxes showing another module's pictures, with their switcher input.
    lent: Mutex<HashMap<usize, Lent>>,
    /// The viewer limits it was opened with: the picture's width and the picture detail.
    opened_with: (u32, bool),
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

pub struct Env {
    pub pool: Arc<Pool>,
    pub analysis: Arc<Analyzer>,
    pub limits: Arc<dyn Fn() -> Limits + Send + Sync>,
    pub settings: Arc<dyn Fn() -> Value + Send + Sync>,
    pub clock: Arc<dyn Fn() -> Clock + Send + Sync>,
    /// The shared tally: `[{"n", "program", "preview"}]`.
    pub cameras: Arc<dyn Fn() -> Vec<Value> + Send + Sync>,
    /// The next service start, epoch seconds, and now, epoch seconds.
    pub service_start: Arc<dyn Fn() -> Option<f64> + Send + Sync>,
    pub now: Arc<dyn Fn() -> f64 + Send + Sync>,
    /// A source another module lends (`<module>:<key>`), decoded at a box's size, and its switcher input.
    pub lent: Arc<LentOpen>,
}

pub type Lent = (Box<dyn PictureTap>, i64);
pub type LentOpen = dyn Fn(&str, usize, usize) -> Option<Lent> + Send + Sync;

/// How often a lent box with no lender asks again.
const LENT_AGAIN: Duration = Duration::from_secs(3);

/// Whether `source` names another module's picture (`<module>:<key>`) rather than an NDI source ("MACHINE (name)").
pub fn is_lent(source: &str) -> bool {
    source.split_once(':').is_some_and(|(module, key)| !key.is_empty() && !module.is_empty() && module.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
}

fn rects(mv: &Value, width: usize, height: usize) -> Vec<(i64, i64, i64, i64)> {
    let name = mv["layout"].as_str().unwrap_or("2x2");
    let (cols, rows, _) = layout(name).unwrap_or((2, 2, None));
    let (cw, ch) = (width as f64 / cols as f64, height as f64 / rows as f64);
    cells(name)
        .into_iter()
        .map(|(c, r, w, h)| {
            let (x0, y0) = ((c as f64 * cw).round() as i64 + GAP / 2, (r as f64 * ch).round() as i64 + GAP / 2);
            let (x1, y1) = (((c + w) as f64 * cw).round() as i64 - GAP / 2, ((r + h) as f64 * ch).round() as i64 - GAP / 2);
            (x0, y0, x1 - x0, y1 - y0)
        })
        .collect()
}

impl crate::viewer::Frames for Compositor {
    async fn next(&self, after: u64, timeout: Duration) -> Option<(u64, bytes::Bytes)> {
        self.feed.next(after, timeout).await
    }
}

impl Compositor {
    /// The multiview's id.
    pub fn id(&self) -> &str {
        &self.feed.source
    }

    /// Another browser is watching.
    pub(crate) fn add_viewer(&self) {
        self.feed.add_viewer();
    }

    /// One browser fewer; the number left.
    pub(crate) fn remove_viewer(&self) -> i64 {
        self.feed.remove_viewer()
    }

    /// How many browsers are watching.
    pub fn viewers(&self) -> i64 {
        self.feed.viewers()
    }

    fn new(mv: Value, limits: Limits) -> Compositor {
        let width = (limits.width as usize).max(320) / 2 * 2;
        let height = width * 9 / 16 / 2 * 2;
        let rects = rects(&mv, width, height);
        let feed = Feed::new(mv["id"].as_str().unwrap_or(""));
        Compositor { feed, mv, width, height, rects, tiles: Arc::default(), leases: Mutex::default(), lent: Mutex::default(), opened_with: (limits.width, limits.low), stop: Arc::new(AtomicBool::new(false)), thread: Mutex::default() }
    }

    /// Ask for each lent box's pictures that are not open yet: its lender may be off now and on later.
    fn open_lent(&self, env: &Env) {
        for (i, b) in self.mv["boxes"].as_array().into_iter().flatten().enumerate() {
            let source = b["source"].as_str().unwrap_or("");
            let Some(&(_, _, w, h)) = self.rects.get(i) else { break };
            if b["kind"] != "source" || !is_lent(source) || self.lent.lock().is_ok_and(|l| l.contains_key(&i)) {
                continue;
            }
            // Asked without the lock: a lender may take a while.
            if let Some(tap) = (env.lent)(source, w.max(0) as usize, h.max(0) as usize) {
                if let Ok(mut l) = self.lent.lock() {
                    l.insert(i, tap);
                }
            }
        }
    }

    fn start(self: &Arc<Self>, env: &Arc<Env>) {
        let boxes = self.mv["boxes"].as_array().cloned().unwrap_or_default();
        self.open_lent(env);
        for (i, b) in boxes.iter().enumerate() {
            let source = b["source"].as_str().unwrap_or("");
            // A lent name is never an NDI source, even while its lender is off.
            if b["kind"] != "source" || source.is_empty() || i >= self.rects.len() || is_lent(source) {
                continue;
            }
            let (tiles, limits, w, h) = (Arc::clone(&self.tiles), Arc::clone(&env.limits), self.rects[i].2 as usize, self.rects[i].3 as usize);
            let last = Arc::new(Mutex::new(None::<Instant>));
            let due: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new({
                let last = Arc::clone(&last);
                move || last.lock().is_ok_and(|l| l.is_none_or(|t| t.elapsed() >= Duration::from_secs_f64(1.0 / f64::from(limits().fps))))
            });
            let ready = Arc::clone(&due);
            let on = Arc::new(move |v: &relay_ndi::recv::Video| {
                if !ready() {
                    return;
                }
                let now = Instant::now();
                if let Ok(mut l) = last.lock() {
                    *l = Some(now);
                }
                let (width, height) = (v.width as usize, v.height as usize);
                if let Some(rgb) = picture::to_rgb(&v.data, width, height, v.fourcc, fit_width(width, height, w, h)) {
                    if let Ok(mut t) = tiles.lock() {
                        t.insert(i, Tile { rgb: Arc::new(rgb), at: now });
                    }
                }
            });
            if let Some(lease) = env.pool.acquire(source, (env.limits)().low, Some(crate::pool::Picture { due, on }), None) {
                if let Ok(mut l) = self.leases.lock() {
                    l.push(lease);
                }
            }
        }
        let (me, env) = (Arc::clone(self), Arc::clone(env));
        let handle = std::thread::Builder::new().name("relay-ndi-multiview".into()).spawn(move || {
            let mut canvas = Canvas::new(me.width, me.height);
            let mut asked = Instant::now();
            while !me.stop.load(Ordering::SeqCst) {
                let t0 = Instant::now();
                if asked.elapsed() >= LENT_AGAIN {
                    asked = t0;
                    me.open_lent(&env);
                }
                let limits = (env.limits)();
                // Nothing is drawn while no browser is waiting for a picture.
                if me.feed.watched() {
                    me.compose_into(&mut canvas, &env);
                    if let Some(jpeg) = canvas.jpeg(limits.quality) {
                        me.feed.publish(jpeg);
                    }
                }
                let every = Duration::from_secs_f64(1.0 / f64::from(limits.fps));
                std::thread::sleep(every.saturating_sub(t0.elapsed()).max(Duration::from_millis(10)));
            }
        });
        if let Ok(h) = handle {
            if let Ok(mut t) = self.thread.lock() {
                *t = Some(h);
            }
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let leases = self.leases.lock().map_or_default(|mut l| std::mem::take(&mut *l));
        drop(leases);
        let t = self.thread.lock().ok().and_then(|mut t| t.take());
        if let Some(t) = t {
            if t.thread().id() != std::thread::current().id() {
                let _ = t.join();
            }
        }
        // After the thread: it opens lent pictures of its own.
        if let Ok(mut l) = self.lent.lock() {
            l.clear();
        }
    }

    /// One picture of the whole multiview.
    pub fn compose(&self, env: &Env) -> Canvas {
        let mut c = Canvas::new(self.width, self.height);
        self.compose_into(&mut c, env);
        c
    }

    /// Draw the picture over `c`, which is the multiview's size.
    fn compose_into(&self, c: &mut Canvas, env: &Env) {
        c.clear();
        let mut tally = None;
        let (big, small) = ((self.height / 14).max(14) / font::GLYPH_H, (self.height / 40).max(11) / font::GLYPH_H);
        let (big, small) = (big.max(1), small.max(1));
        let clock = (env.clock)();
        for (i, b) in self.mv["boxes"].as_array().into_iter().flatten().enumerate() {
            let Some(&rect) = self.rects.get(i) else { break };
            let (x, y, w, h) = rect;
            c.fill(x, y, w, h, [0, 0, 0]);
            c.outline(x, y, w, h, OUTLINE);
            let label = b["label"].as_str().unwrap_or("");
            match b["kind"].as_str().unwrap_or("") {
                "source" => {
                    // Read once a picture, however many boxes ask.
                    let tally = tally.get_or_insert_with(|| Tally { numbers: (env.settings)()["tally"].take(), cameras: (env.cameras)() });
                    self.source(c, b, i, rect, small, env, tally);
                }
                "clock" => {
                    c.centre(&clock.text(), rect, big);
                    c.label(if label.is_empty() { "Clock" } else { label }, rect, small);
                }
                "timer" => {
                    let (text, default) = if b["mode"] == "service" {
                        let text = (env.service_start)().map_or_else(|| "No service time".to_owned(), |start| countdown_text(start - (env.now)()));
                        (text, "Next service".to_owned())
                    } else {
                        let at = b["at"].as_str().unwrap_or("10:30");
                        (countdown_text(seconds_until(at, clock.secs_of_day) as f64), format!("Starts {at}"))
                    };
                    c.centre(&text, rect, big);
                    c.label(if label.is_empty() { &default } else { label }, rect, small);
                }
                _ => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments, reason = "one box of the picture being drawn")]
    fn source(&self, c: &mut Canvas, b: &Value, i: usize, rect: (i64, i64, i64, i64), small: usize, env: &Env, tally: &Tally) {
        let (x, y, w, h) = rect;
        let source = b["source"].as_str().unwrap_or("");
        let shown = self.tiles.lock().ok().and_then(|t| {
            t.get(&i).filter(|t| t.at.elapsed() < SIGNAL_LOST).map(|t| Arc::clone(&t.rgb))
        });
        let lent = self.lent.lock().ok().and_then(|l| {
            l.get(&i).map(|(tap, number)| (tap.latest().filter(|(_, at)| at.elapsed() < SIGNAL_LOST), *number, tap.note()))
        });
        let number = lent.as_ref().map_or(0, |(_, n, _)| *n);
        let why = lent.as_ref().and_then(|l| l.2);
        match (shown, lent.and_then(|(picture, ..)| picture)) {
            (Some(t), _) => c.paste(&t.data, t.width, t.height, x + (w - t.width as i64) / 2, y + (h - t.height as i64) / 2),
            (None, Some((rgb, _))) => c.paste(&rgb, w.max(0) as usize, h.max(0) as usize, x, y),
            (None, None) => c.centre(if source.is_empty() { "No source" } else { why.unwrap_or("No signal") }, rect, small),
        }
        let label = b["label"].as_str().filter(|l| !l.is_empty()).unwrap_or(source);
        c.label(label, rect, small);
        if let Some(colour) = tally.colour(source, number) {
            for k in 0..6 {
                c.outline(x + k, y + k, w - 2 * k, h - 2 * k, colour);
            }
        }
        if b["meter"] == true {
            let mut peaks: Vec<Option<f64>> = env.analysis.audio_levels(source).map_or_else(|| env.analysis.audio_level(source).map_or_default(|d| vec![Some(d)]), |l| l.into_iter().map(Some).collect());
            peaks.truncate(MAX_METER_BARS);
            if peaks.is_empty() {
                peaks.push(None);
            }
            let (bw, bh) = ((w / 4).max(40), (h / 60).max(3));
            let (mx, my) = (x + w - bw - 8, y + h - (bh + 2) * peaks.len() as i64 - 6);
            for (k, db) in peaks.iter().enumerate() {
                let frac = db.map_or(0.0, |d| ((d + 60.0) / 60.0).clamp(0.0, 1.0));
                let by = my + k as i64 * (bh + 2);
                c.fill(mx, by, bw + 1, bh + 1, [50, 50, 54]);
                if frac > 0.0 {
                    c.fill(mx, by, (bw as f64 * frac) as i64 + 1, bh + 1, if frac < 0.92 { [64, 192, 87] } else { [224, 49, 49] });
                }
            }
        }
    }
}

#[derive(Clone)]
pub struct Multiviews {
    env: Arc<Env>,
    open: Arc<Mutex<HashMap<String, Arc<Compositor>>>>,
}

impl Multiviews {
    pub fn new(env: Env) -> Multiviews {
        Multiviews { env: Arc::new(env), open: Arc::default() }
    }

    /// Make the open multiviews match the saved ones. A changed one is composed anew into the same stream, so its browsers carry on; a
    /// deleted one's stream ends. Blocking: stopping a compositor joins its thread.
    pub fn sync(&self) {
        let mut old = Vec::new();
        {
            let Ok(mut open) = self.open.lock() else { return };
            let limits = (self.env.limits)();
            let ids: Vec<String> = open.keys().cloned().collect();
            for id in ids {
                let now = self.get(&id);
                if open.get(&id).is_some_and(|c| now.as_ref() == Some(&c.mv) && c.opened_with == (limits.width, limits.low)) {
                    continue;
                }
                let Some(was) = open.remove(&id) else { continue };
                if let Some(mv) = now {
                    let mut c = Compositor::new(mv, limits);
                    c.feed = Arc::clone(&was.feed);
                    let c = Arc::new(c);
                    c.start(&self.env);
                    open.insert(id, c);
                } else {
                    was.feed.finish();
                }
                old.push(was);
            }
        }
        for c in old {
            c.stop();
        }
    }

    pub fn get(&self, id: &str) -> Option<Value> {
        (self.env.settings)()["multiviews"].as_array()?.iter().find(|m| m["id"] == id).cloned()
    }

    pub fn open(&self, id: &str) -> Option<Arc<Compositor>> {
        let mut open = self.open.lock().ok()?;
        if let Some(c) = open.get(id) {
            c.add_viewer();
            return Some(Arc::clone(c));
        }
        let c = Arc::new(Compositor::new(self.get(id)?, (self.env.limits)()));
        c.start(&self.env);
        open.insert(id.to_owned(), Arc::clone(&c));
        Some(c)
    }

    pub fn close(&self, c: &Arc<Compositor>) {
        // Counted down under the lock, so a page joining now does not get one that is about to stop.
        let now = {
            let Ok(mut open) = self.open.lock() else { return };
            if c.remove_viewer() > 0 {
                return;
            }
            // The one composing this stream now: a save may have replaced `c`.
            if open.get(c.id()).is_some_and(|o| Arc::ptr_eq(&o.feed, &c.feed)) {
                open.remove(c.id())
            } else {
                None
            }
        };
        now.as_ref().unwrap_or(c).stop();
    }

    pub fn count(&self) -> HashMap<String, i64> {
        self.open.lock().map_or_default(|o| o.iter().map(|(k, c)| (k.clone(), c.viewers())).collect())
    }

    pub fn close_all(&self) {
        let all: Vec<Arc<Compositor>> = self.open.lock().map_or_default(|mut o| o.drain().map(|(_, c)| c).collect());
        for c in all {
            c.stop();
        }
    }
}

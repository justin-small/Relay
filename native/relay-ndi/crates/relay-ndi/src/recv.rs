//! One receiver: a Rust thread calls the NDI capture function in a loop and queues what arrives, so Python (which
//! reads the queue) never sits inside the capture call holding the GIL. That is what lost about a third of a 30 fps
//! source's frames before (issue 566).

use crate::ffi::{self, Api, AudioFrame, Handle, MetadataFrame, Performance, RecvCreate, VideoFrame};
use crate::find::{self, cstr, SourceInfo};
use std::collections::VecDeque;
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Pictures waiting for the reader. A reader that falls this far behind loses the oldest, and `overflow` counts them.
const VIDEO_QUEUE: usize = 8;
/// Audio chunks waiting (about 20 ms to 100 ms each): a couple of seconds.
const AUDIO_QUEUE: usize = 64;
const CAPTURE_MS: u32 = 100;
/// Picture buffers a receiver keeps for its next frames: one being filled, one being read and a short backlog. A longer
/// backlog allocates, and what is over this is freed when it comes back.
const SPARE_BUFFERS: usize = 4;
pub const LEVEL_FLOOR: f64 = -120.0;

/// A receiver's spare buffers of one kind. A 1080p picture is about 4 MB, so allocating one per frame was about 1 GB/s
/// with six cameras (issue 783).
struct Spares<T>(Mutex<Vec<Vec<T>>>);

impl<T> Default for Spares<T> {
    fn default() -> Self {
        Spares(Mutex::new(Vec::new()))
    }
}

impl<T> Spares<T> {
    /// An empty buffer, with a spare's room when there is one.
    fn take(&self) -> Vec<T> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pop().unwrap_or_default()
    }

    fn put(&self, mut buf: Vec<T>) {
        let mut spare = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if spare.len() < SPARE_BUFFERS {
            buf.clear();
            spare.push(buf);
        }
    }
}

/// The spares one receiver's capture thread fills.
#[derive(Default)]
struct Buffers {
    pixels: Arc<Spares<u8>>,
    samples: Arc<Spares<f32>>,
    levels: Arc<Spares<(f64, f64)>>,
}

/// Part of a frame. Dropping it gives the buffer back to the receiver that filled it, if it is still open.
pub struct Pooled<T> {
    buf: Vec<T>,
    home: Weak<Spares<T>>,
}

/// A picture's bytes.
pub type Pixels = Pooled<u8>;

impl<T> Default for Pooled<T> {
    fn default() -> Self {
        Vec::new().into()
    }
}

impl<T> From<Vec<T>> for Pooled<T> {
    /// A buffer no receiver owns.
    fn from(buf: Vec<T>) -> Pooled<T> {
        Pooled { buf, home: Weak::new() }
    }
}

impl<T> Deref for Pooled<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.buf
    }
}

impl<T> Drop for Pooled<T> {
    fn drop(&mut self) {
        if let Some(home) = self.home.upgrade() {
            home.put(std::mem::take(&mut self.buf));
        }
    }
}

pub struct Video {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// "UYVY", "BGRA", "BGRX", "RGBA", "RGBX": the pixel format of `data`.
    pub fourcc: &'static str,
    /// Tightly packed rows, no stride padding.
    pub data: Pixels,
    /// What the sender labelled the frame with, and when its SDK took it, in 100 ns units (issue 561).
    pub timecode: i64,
    pub timestamp: i64,
    /// The XML the sender attached to this frame, when it attached any.
    pub metadata: String,
}

impl Video {
    /// The picture's size in bytes, whether or not its pixels were copied (`Receiver::set_pixel_gate`).
    pub fn nbytes(&self) -> usize {
        if self.data.is_empty() {
            self.width as usize * self.height as usize * bytes_per_pixel(self.fourcc)
        } else {
            self.data.len()
        }
    }
}

fn bytes_per_pixel(fourcc: &str) -> usize {
    if fourcc == "UYVY" {
        2
    } else {
        4
    }
}

/// What a receiver asks the sender for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bandwidth {
    /// The full picture and its sound.
    Highest,
    /// The reduced-size picture and the sound.
    Lowest,
    /// The sound (and metadata) only: no picture is sent or decoded.
    AudioOnly,
}

impl Bandwidth {
    fn code(self) -> std::ffi::c_int {
        match self {
            Bandwidth::Highest => ffi::BANDWIDTH_HIGHEST,
            Bandwidth::Lowest => ffi::BANDWIDTH_LOWEST,
            Bandwidth::AudioOnly => ffi::BANDWIDTH_AUDIO_ONLY,
        }
    }
}

/// Asked on the capture thread for each picture: whether anyone will read its pixels. It must be quick.
pub type PixelGate = Box<dyn Fn() -> bool + Send + Sync>;

pub struct Audio {
    pub rate: u32,
    pub channels: usize,
    pub samples: usize,
    /// Planar: channel 0's samples, then channel 1's, and so on.
    pub data: Pooled<f32>,
    /// The loudest sample of the chunk in dBFS, -120 for silence.
    pub peak_db: f64,
    /// Each channel's `(peak, rms)` over this chunk in dBFS, -120 for silence.
    pub levels: Pooled<(f64, f64)>,
    pub timecode: i64,
    pub timestamp: i64,
}

pub enum Event {
    Video(Video, Instant),
    Audio(Audio),
    Meta(String),
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Counts {
    pub video_total: i64,
    pub video_dropped: i64,
    pub audio_total: i64,
    pub audio_dropped: i64,
    pub meta_total: i64,
    pub meta_dropped: i64,
    /// Pictures the reader was too slow to take (queue full), on top of what the NDI library dropped.
    pub overflow: u64,
    pub connections: i32,
}

struct Shared {
    queue: Mutex<VecDeque<Event>>,
    wake: Condvar,
    stop: AtomicBool,
    overflow: AtomicU64,
    video_seen: AtomicU64,
    pixels: OnceLock<PixelGate>,
}

pub struct Receiver {
    api: Arc<Api>,
    h: usize,
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

fn fourcc_name(f: u32) -> Option<&'static str> {
    match f {
        ffi::FOURCC_UYVY => Some("UYVY"),
        ffi::FOURCC_BGRA => Some("BGRA"),
        ffi::FOURCC_BGRX => Some("BGRX"),
        ffi::FOURCC_RGBA => Some("RGBA"),
        ffi::FOURCC_RGBX => Some("RGBX"),
        _ => None,
    }
}

pub fn db(peak: f32) -> f64 {
    if peak > 1e-6 {
        ((20.0 * f64::from(peak).log10()) * 10.0).round() / 10.0
    } else {
        LEVEL_FLOOR
    }
}

/// `NDIlib_recv_bandwidth_metadata_only`.
const METADATA_ONLY: std::ffi::c_int = -10;

/// A connection that only moves a PTZ camera: it asks for no picture or sound and reads nothing.
pub struct Controller {
    api: Arc<Api>,
    h: usize,
}

impl Controller {
    pub fn open(src: &SourceInfo) -> Result<Controller, String> {
        let api = ffi::api()?;
        let (n, u, me) = (cstr(&src.name), cstr(&src.address), cstr("Relay PTZ"));
        let create = RecvCreate {
            source: ffi::Source { name: n.as_ptr(), url: if src.address.is_empty() { std::ptr::null() } else { u.as_ptr() } },
            color_format: ffi::COLOR_UYVY_BGRA,
            bandwidth: METADATA_ONLY,
            allow_video_fields: false,
            name: me.as_ptr(),
        };
        // SAFETY: the strings outlive the call; the library copies them.
        let h = unsafe { (api.recv_create)(&raw const create) };
        if h.is_null() {
            return Err("NDI would not open that source.".into());
        }
        Ok(Controller { api, h: h as usize })
    }

    /// Each answers `false` until the camera is connected, or when it has no PTZ.
    pub fn recall(&self, preset: u8) -> bool {
        // SAFETY: the handle is live until drop.
        unsafe { (self.api.ptz_recall)(self.h as Handle, preset.into(), 1.0) }
    }

    pub fn store(&self, preset: u8) -> bool {
        // SAFETY: the handle is live until drop.
        unsafe { (self.api.ptz_store)(self.h as Handle, preset.into()) }
    }

    /// Speeds from -1 to 1: `pan` to the right, `tilt` up, `zoom` in.
    pub fn drive(&self, pan: f32, tilt: f32, zoom: f32) -> bool {
        // SAFETY: the handle is live until drop. NDI counts pan to the left.
        let moved = unsafe { (self.api.ptz_pan_tilt)(self.h as Handle, -pan, tilt) };
        // SAFETY: as above.
        let zoomed = unsafe { (self.api.ptz_zoom)(self.h as Handle, zoom) };
        moved && zoomed
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        // SAFETY: only this value holds the handle; destroyed once.
        unsafe { (self.api.recv_destroy)(self.h as Handle) };
    }
}

impl Receiver {
    /// Connect to the source called `name`, waiting up to `wait` seconds for it to show on the network.
    pub fn open(name: &str, bandwidth: Bandwidth, wait: f64) -> Result<Receiver, String> {
        let src = find::locate(name, wait)?.ok_or_else(|| "That NDI source is not on the network.".to_string())?;
        Receiver::open_source(&src, bandwidth)
    }

    /// Connect to a source whose address is already known, without looking for it.
    pub fn open_source(src: &SourceInfo, bandwidth: Bandwidth) -> Result<Receiver, String> {
        let api = ffi::api()?;
        let (n, u, me) = (cstr(&src.name), cstr(&src.address), cstr("Relay"));
        let create = RecvCreate {
            source: ffi::Source { name: n.as_ptr(), url: if src.address.is_empty() { std::ptr::null() } else { u.as_ptr() } },
            color_format: ffi::COLOR_UYVY_BGRA,
            bandwidth: bandwidth.code(),
            allow_video_fields: false,
            name: me.as_ptr(),
        };
        // SAFETY: the strings outlive the call; the library copies them.
        let h = unsafe { (api.recv_create)(&raw const create) };
        if h.is_null() {
            return Err("NDI would not open that source.".into());
        }
        let shared = Arc::new(Shared {
            queue: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            stop: AtomicBool::new(false),
            overflow: AtomicU64::new(0),
            video_seen: AtomicU64::new(0),
            pixels: OnceLock::new(),
        });
        let (a2, s2, h2) = (std::sync::Arc::clone(&api), std::sync::Arc::clone(&shared), h as usize);
        let thread = std::thread::Builder::new()
            .name("relay-ndi-recv".into())
            .spawn(move || capture_loop(a2, h2 as Handle, s2))
            .map_err(|e| e.to_string())?;
        Ok(Receiver { api, h: h as usize, shared, thread: Mutex::new(Some(thread)) })
    }

    /// From now on copy a picture's pixels only when `gate` says someone will read them; otherwise the frame arrives with
    /// its size, rate, timing and metadata and an empty `data`. A 1080p copy is about 4 MB. Only the first call counts.
    pub fn set_pixel_gate(&self, gate: PixelGate) {
        let _ = self.shared.pixels.set(gate);
    }

    /// The next thing that arrived, waiting up to `timeout` for it.
    pub fn next(&self, timeout: Duration) -> Option<Event> {
        let mut q = self.shared.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if q.is_empty() {
            q = self.shared.wake.wait_timeout_while(q, timeout, |q| q.is_empty()).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
        q.pop_front()
    }

    pub fn counts(&self) -> Counts {
        let (mut total, mut dropped) = (Performance::default(), Performance::default());
        // SAFETY: both out-pointers are valid; the handle is live until `close`.
        unsafe { (self.api.recv_performance)(self.h as Handle, &raw mut total, &raw mut dropped) };
        Counts {
            video_total: total.video,
            video_dropped: dropped.video,
            audio_total: total.audio,
            audio_dropped: dropped.audio,
            meta_total: total.metadata,
            meta_dropped: dropped.metadata,
            overflow: self.shared.overflow.load(Relaxed),
            connections: 0,
        }
    }

    /// Whether the NDI library has the source connected now; `false` once closed. It may wait for a `close` under way, so it is not
    /// for the capture thread.
    pub fn connected(&self) -> bool {
        let thread = self.thread.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: `close` destroys the handle under this lock and leaves `None` behind, so the handle is live here.
        thread.is_some() && unsafe { (self.api.recv_connections)(self.h as Handle) } > 0
    }

    pub fn video_seen(&self) -> u64 {
        self.shared.video_seen.load(Relaxed)
    }

    /// Stop the thread and let go of the source. Safe to call twice.
    pub fn close(&self) {
        self.shared.stop.store(true, Relaxed);
        self.shared.wake.notify_all();
        // Held until the handle is gone: `connected` uses the handle under it.
        let mut thread = self.thread.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(t) = thread.take() {
            let _ = t.join();
            // SAFETY: the capture thread has ended, so nothing else uses the handle; destroyed once.
            unsafe { (self.api.recv_destroy)(self.h as Handle) };
        }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.close();
    }
}

fn push(shared: &Shared, ev: Event) {
    let mut q = shared.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (is_video, cap) = match ev {
        Event::Video(..) => (true, VIDEO_QUEUE),
        Event::Audio(_) => (false, AUDIO_QUEUE),
        Event::Meta(_) => (false, usize::MAX),
    };
    let kind = |e: &Event| match e {
        Event::Video(..) => 0,
        Event::Audio(_) => 1,
        Event::Meta(_) => 2,
    };
    let k = kind(&ev);
    if cap != usize::MAX {
        let (mut oldest, mut waiting) = (None, 0);
        for (i, _) in q.iter().enumerate().filter(|(_, e)| kind(e) == k) {
            oldest.get_or_insert(i);
            waiting += 1;
        }
        if let Some(i) = oldest.filter(|_| waiting >= cap) {
            q.remove(i);
            if is_video {
                shared.overflow.fetch_add(1, Relaxed);
            }
        }
    }
    q.push_back(ev);
    shared.wake.notify_one();
}

fn capture_loop(api: Arc<Api>, h: Handle, shared: Arc<Shared>) {
    let buffers = Buffers::default();
    while !shared.stop.load(Relaxed) {
        // SAFETY: all-zero is a valid empty frame for these plain C structs.
        let mut v: VideoFrame = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        let mut a: AudioFrame = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        let mut m: MetadataFrame = unsafe { std::mem::zeroed() };
        // SAFETY: the out-structs are valid for the call; `h` stays live until the thread is joined.
        let t = unsafe { (api.recv_capture)(h, &raw mut v, &raw mut a, &raw mut m, CAPTURE_MS) };
        match t {
            ffi::FRAME_VIDEO => {
                let pixels = shared.pixels.get().is_none_or(|wanted| wanted());
                if let Some(video) = copy_video(&v, &buffers, pixels) {
                    shared.video_seen.fetch_add(1, Relaxed);
                    push(&shared, Event::Video(video, Instant::now()));
                }
                // SAFETY: `v` was filled by this capture and is freed once.
                unsafe { (api.recv_free_video)(h, &raw const v) };
            }
            ffi::FRAME_AUDIO => {
                if let Some(audio) = copy_audio(&a, &buffers) {
                    push(&shared, Event::Audio(audio));
                }
                // SAFETY: `a` was filled by this capture and is freed once.
                unsafe { (api.recv_free_audio)(h, &raw const a) };
            }
            ffi::FRAME_METADATA => {
                // SAFETY: the library gave a NUL-terminated string in `m`, freed once after the copy.
                let xml = unsafe { ffi::text(m.data) };
                // SAFETY: `m` was filled by this capture and is freed once, after the copy above.
                unsafe { (api.recv_free_metadata)(h, &raw const m) };
                if !xml.is_empty() {
                    push(&shared, Event::Meta(xml));
                }
            }
            _ => {}
        }
    }
}

fn copy_video(v: &VideoFrame, buffers: &Buffers, pixels: bool) -> Option<Video> {
    let name = fourcc_name(v.fourcc)?;
    let (w, h) = (v.xres.max(0) as usize, v.yres.max(0) as usize);
    let row = w * bytes_per_pixel(name);
    if w == 0 || h == 0 || v.data.is_null() || (v.stride as usize) < row {
        return None;
    }
    let data = if pixels { copy_pixels(v, row, h, buffers) } else { Pixels::default() };
    let fps = if v.frame_rate_d > 0 { f64::from(v.frame_rate_n) / f64::from(v.frame_rate_d) } else { 0.0 };
    // SAFETY: the library gave a NUL-terminated string, or null, valid until the frame is freed.
    let metadata = unsafe { ffi::text(v.metadata) };
    Some(Video { width: w as u32, height: h as u32, fps, fourcc: name, data, timecode: v.timecode, timestamp: v.timestamp, metadata })
}

/// The picture's rows, packed, in one of the receiver's spare buffers. The caller has checked the frame.
fn copy_pixels(v: &VideoFrame, row: usize, h: usize, buffers: &Buffers) -> Pixels {
    let stride = v.stride as usize;
    // SAFETY: NDI guarantees `stride * yres` readable bytes at `data` until the frame is freed.
    let src = unsafe { std::slice::from_raw_parts(v.data, stride * h) };
    let mut data = buffers.pixels.take();
    data.reserve_exact(row * h);
    if stride == row {
        data.extend_from_slice(src);
    } else {
        for y in 0..h {
            data.extend_from_slice(&src[y * stride..y * stride + row]);
        }
    }
    Pooled { buf: data, home: Arc::downgrade(&buffers.pixels) }
}

/// The loudest sample of the chunk, from planar samples; each channel's `(peak, rms)` in dBFS is added to `out`.
pub fn channel_levels(planar: &[f32], ch: usize, n: usize, out: &mut Vec<(f64, f64)>) -> f32 {
    let mut all = 0f32;
    out.reserve(ch);
    for c in 0..ch {
        let row = &planar[c * n..(c + 1) * n];
        let (mut peak, mut sum) = (0f32, 0f64);
        for &s in row {
            peak = peak.max(s.abs());
            sum += f64::from(s) * f64::from(s);
        }
        all = all.max(peak);
        out.push((db(peak), db(((sum / n.max(1) as f64).sqrt()) as f32)));
    }
    all
}

fn copy_audio(a: &AudioFrame, buffers: &Buffers) -> Option<Audio> {
    let (ch, n) = (a.channels.max(0) as usize, a.samples.max(0) as usize);
    if ch == 0 || n == 0 || a.data.is_null() || a.fourcc != ffi::FOURCC_FLTP || a.sample_rate <= 0 {
        return None;
    }
    let stride = a.channel_stride as usize;
    if stride < n * 4 || !stride.is_multiple_of(4) {
        return None;
    }
    let mut data = buffers.samples.take();
    data.reserve(ch * n);
    for c in 0..ch {
        // SAFETY: planar float audio: channel `c` starts `c * stride` bytes in and holds `n` aligned f32 samples.
        #[allow(clippy::cast_ptr_alignment, reason = "the library's planar float audio is 4-byte aligned, and the stride was checked to be a multiple of 4")]
        let row = unsafe { std::slice::from_raw_parts(a.data.wrapping_add(c * stride).cast::<f32>(), n) };
        data.extend_from_slice(row);
    }
    let mut levels = buffers.levels.take();
    let peak = channel_levels(&data, ch, n, &mut levels);
    let data = Pooled { buf: data, home: Arc::downgrade(&buffers.samples) };
    let levels = Pooled { buf: levels, home: Arc::downgrade(&buffers.levels) };
    Some(Audio { rate: a.sample_rate as u32, channels: ch, samples: n, data, peak_db: db(peak), levels, timecode: a.timecode, timestamp: a.timestamp })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_channel_has_its_own_peak_and_rms() {
        let mut planar = vec![0.0f32; 8];
        planar[..4].copy_from_slice(&[0.5, -0.5, 0.5, -0.5]); // channel 0: a square wave at -6 dBFS
        let mut lv = Vec::new();
        let all = channel_levels(&planar, 2, 4, &mut lv);
        assert_eq!(all, 0.5);
        assert_eq!(lv[0], (-6.0, -6.0));
        assert_eq!(lv[1], (LEVEL_FLOOR, LEVEL_FLOOR));
    }

    #[test]
    fn peak_in_db() {
        assert_eq!(db(0.0), LEVEL_FLOOR);
        assert_eq!(db(1.0), 0.0);
        assert_eq!(db(0.5), -6.0);
    }

    /// A 2x2 UYVY frame whose rows are `stride` bytes apart in `bytes`.
    fn frame(bytes: &mut [u8], stride: i32) -> VideoFrame {
        // SAFETY: all-zero is a valid empty frame for this plain C struct.
        let mut v: VideoFrame = unsafe { std::mem::zeroed() };
        (v.xres, v.yres, v.fourcc, v.stride, v.data) = (2, 2, ffi::FOURCC_UYVY, stride, bytes.as_mut_ptr());
        v
    }

    #[test]
    fn a_dropped_picture_s_buffer_holds_the_next_one() {
        let buffers = Buffers::default();
        let mut padded = [1u8, 2, 3, 4, 0, 0, 5, 6, 7, 8, 0, 0];
        let first = copy_video(&frame(&mut padded, 6), &buffers, true).unwrap();
        assert_eq!(&first.data[..], [1, 2, 3, 4, 5, 6, 7, 8], "the padding is left out");
        let at = first.data.as_ptr();
        let held = copy_video(&frame(&mut padded, 6), &buffers, true).unwrap();
        assert_ne!(held.data.as_ptr(), at, "a picture still held keeps its buffer");
        drop(first);
        let mut tight = [9u8; 8];
        let next = copy_video(&frame(&mut tight, 4), &buffers, true).unwrap();
        assert_eq!(next.data.as_ptr(), at);
        assert_eq!(&next.data[..], [9; 8], "nothing of the old picture is left");
        assert_eq!(&held.data[..], [1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn only_a_few_buffers_are_kept_and_a_picture_may_outlive_its_receiver() {
        let buffers = Buffers::default();
        let mut bytes = [7u8; 8];
        let mut held: Vec<Video> = (0..SPARE_BUFFERS + 3).map(|_| copy_video(&frame(&mut bytes, 4), &buffers, true).unwrap()).collect();
        let last = held.pop().unwrap();
        drop(held);
        assert_eq!(buffers.pixels.0.lock().unwrap().len(), SPARE_BUFFERS);
        drop(buffers);
        assert_eq!(&last.data[..], [7; 8]);
    }

    #[test]
    fn a_picture_has_four_bytes_a_pixel_unless_it_is_uyvy_and_its_rate_is_a_fraction() {
        let buffers = Buffers::default();
        let mut bytes = [3u8; 24];
        let mut v = frame(&mut bytes, 12);
        (v.xres, v.fourcc, v.frame_rate_n, v.frame_rate_d) = (3, ffi::FOURCC_BGRA, 30000, 1001);
        let got = copy_video(&v, &buffers, true).unwrap();
        assert_eq!((got.width, got.height, got.data.len()), (3, 2, 24));
        assert_eq!(got.fps, 30000.0 / 1001.0);
        v.frame_rate_d = 0;
        assert_eq!(copy_video(&v, &buffers, true).unwrap().fps, 0.0);
        assert_eq!(&Pixels::from(vec![1, 2])[..], [1, 2]);
    }

    #[test]
    fn a_frame_that_cannot_be_a_whole_picture_is_refused() {
        let buffers = Buffers::default();
        let mut bytes = [0u8; 8];
        let good = frame(&mut bytes, 4);
        let spoiled: [fn(&mut VideoFrame); 5] =
            [|v| v.xres = 0, |v| v.yres = 0, |v| v.data = std::ptr::null_mut(), |v| v.stride = 3, |v| v.fourcc = 0];
        for spoil in spoiled {
            // SAFETY: a plain C struct, copied bit for bit.
            let mut v: VideoFrame = unsafe { std::ptr::read(&raw const good) };
            spoil(&mut v);
            assert!(copy_video(&v, &buffers, true).is_none());
            assert!(copy_video(&v, &buffers, false).is_none());
        }
        assert!(copy_video(&good, &buffers, true).is_some());
    }

    #[test]
    fn a_picture_nobody_reads_is_described_but_not_copied() {
        let buffers = Buffers::default();
        let mut bytes = [3u8; 8];
        let mut v = frame(&mut bytes, 4);
        (v.frame_rate_n, v.frame_rate_d, v.timecode, v.timestamp, v.metadata) = (30, 1, 5, 6, c"<x/>".as_ptr());
        let got = copy_video(&v, &buffers, false).unwrap();
        assert!(got.data.is_empty());
        assert_eq!((got.width, got.height, got.fps, got.fourcc, got.timecode, got.timestamp), (2, 2, 30.0, "UYVY", 5, 6));
        assert_eq!((got.metadata.as_str(), got.nbytes()), ("<x/>", 8));
        assert_eq!(copy_video(&v, &buffers, true).unwrap().nbytes(), 8);
    }

    #[test]
    fn full_queue_drops_the_oldest_picture() {
        let shared = Shared {
            queue: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            stop: AtomicBool::new(false),
            overflow: AtomicU64::new(0),
            video_seen: AtomicU64::new(0),
            pixels: OnceLock::new(),
        };
        for i in 0..VIDEO_QUEUE + 3 {
            let v = Video { width: i as u32, height: 1, fps: 30.0, fourcc: "UYVY", data: Pixels::default(), timecode: 0, timestamp: 0, metadata: String::new() };
            push(&shared, Event::Video(v, Instant::now()));
        }
        assert_eq!(shared.overflow.load(Relaxed), 3);
        let q = shared.queue.lock().unwrap();
        assert_eq!(q.len(), VIDEO_QUEUE);
        match &q[0] {
            Event::Video(v, _) => assert_eq!(v.width, 3),
            _ => panic!(),
        }
    }
}

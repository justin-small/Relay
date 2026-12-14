//! The slice of `parakeet_capi.h` (v0.6.1) that streams diarization, declared by hand and resolved from the downloaded
//! library.

use std::ffi::{c_char, c_float, c_int, c_void, CString};
use std::path::Path;

use libloading::Library;

use crate::stream::{Diarizer, Failed, Turn};

/// `PARAKEET_DIAR_LATENCY_MODEL`: the model's own chunk of about 21 s, the setting the spike found most accurate
/// (`docs/diarization-offline-spike.md`). Turns still come at each pause, which [`crate::stream`] flushes.
const LATENCY_MODEL: c_int = 0;
/// More turns than this from one call means the library is not the one declared here.
const MAX_SEGMENTS: usize = 4096;

#[repr(C)]
struct Segment {
    speaker: c_int,
    start: c_float,
    end: c_float,
}

type Load = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type Free = unsafe extern "C" fn(*mut c_void);
type Concurrency = unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int;
type Begin = unsafe extern "C" fn(*mut c_void, c_int) -> *mut c_void;
type Feed = unsafe extern "C" fn(*mut c_void, *const c_float, c_int, c_int, *mut *mut Segment, *mut c_int) -> c_int;
type Time = unsafe extern "C" fn(*mut c_void) -> c_float;
type FreeSegments = unsafe extern "C" fn(*mut Segment);

/// A loaded model with one stream open on it.
pub struct Engine {
    context: *mut c_void,
    stream: *mut c_void,
    feed: Feed,
    time: Time,
    free_segments: FreeSegments,
    free_stream: Free,
    free_context: Free,
    // Held so the functions above stay loaded.
    _library: Library,
}

fn symbol<T: Copy>(library: &Library, name: &[u8]) -> Result<T, Failed> {
    // SAFETY: every caller names a function of the header with the signature declared above for it.
    unsafe { library.get::<T>(name) }.map(|s| *s).map_err(|_| Failed)
}

impl Engine {
    pub fn load(library: &Path, model: &Path, threads: usize) -> Result<Self, Failed> {
        // SAFETY: the library is the pinned release Relay downloaded and checked; loading it runs no code of ours.
        let library = unsafe { Library::new(library) }.map_err(|_| Failed)?;
        let load: Load = symbol(&library, b"parakeet_capi_load")?;
        let free_context: Free = symbol(&library, b"parakeet_capi_free")?;
        let concurrency: Concurrency = symbol(&library, b"parakeet_capi_set_concurrency")?;
        let begin: Begin = symbol(&library, b"parakeet_capi_diarize_stream_begin_latency")?;
        let feed: Feed = symbol(&library, b"parakeet_capi_diarize_stream_feed")?;
        let time: Time = symbol(&library, b"parakeet_capi_diarize_stream_time")?;
        let free_stream: Free = symbol(&library, b"parakeet_capi_diarize_stream_free")?;
        let free_segments: FreeSegments = symbol(&library, b"parakeet_capi_free_diar_segments")?;
        let path = CString::new(model.to_str().ok_or(Failed)?).map_err(|_| Failed)?;
        let threads = c_int::try_from(threads).map_err(|_| Failed)?;
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        let context = unsafe { load(path.as_ptr()) };
        if context.is_null() {
            return Err(Failed);
        }
        // SAFETY: `context` is the live context just loaded.
        unsafe { concurrency(context, 1, threads) };
        // SAFETY: `context` is the live context just loaded.
        let stream = unsafe { begin(context, LATENCY_MODEL) };
        if stream.is_null() {
            // SAFETY: `context` came from `load` and nothing else holds it.
            unsafe { free_context(context) };
            return Err(Failed);
        }
        Ok(Self { context, stream, feed, time, free_segments, free_stream, free_context, _library: library })
    }
}

impl Diarizer for Engine {
    fn feed(&mut self, pcm: &[f32], last: bool) -> Result<Vec<Turn>, Failed> {
        let samples = c_int::try_from(pcm.len()).map_err(|_| Failed)?;
        let mut segments: *mut Segment = std::ptr::null_mut();
        let mut count: c_int = 0;
        // SAFETY: the stream is live, `pcm` holds `samples` floats, and both out pointers are to locals.
        let failed = unsafe { (self.feed)(self.stream, pcm.as_ptr(), samples, c_int::from(last), &raw mut segments, &raw mut count) };
        if failed != 0 {
            return Err(Failed);
        }
        let count = usize::try_from(count).map_err(|_| Failed)?;
        if segments.is_null() {
            return Ok(Vec::new());
        }
        let turns = if count <= MAX_SEGMENTS {
            // SAFETY: the library returned `count` segments at `segments`, ours until freed below.
            let found = unsafe { std::slice::from_raw_parts(segments, count) };
            Ok(found.iter().filter_map(|s| Some(Turn { speaker: u32::try_from(s.speaker).ok()?, start: f64::from(s.start), end: f64::from(s.end) })).collect())
        } else {
            Err(Failed)
        };
        // SAFETY: `segments` came from the feed call and is freed once.
        unsafe { (self.free_segments)(segments) };
        turns
    }

    fn done(&self) -> f64 {
        // SAFETY: the stream is live.
        f64::from(unsafe { (self.time)(self.stream) })
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: the stream came from `begin`, borrows the context and is freed first.
        unsafe { (self.free_stream)(self.stream) };
        // SAFETY: the context came from `load` and its only stream is gone.
        unsafe { (self.free_context)(self.context) };
    }
}

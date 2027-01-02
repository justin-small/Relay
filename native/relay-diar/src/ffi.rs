//! The slice of `parakeet_capi.h` (v0.6.1) that streams diarization, declared by hand and resolved from the downloaded
//! library.

use std::ffi::{c_char, c_float, c_int, c_void, CStr, CString};
use std::path::Path;

use libloading::Library;

use crate::stream::{Diarizer, Failed, Turn};

/// `PARAKEET_DIAR_LATENCY_MODEL`: the model's own chunk of about 21 s, the setting the spike found most accurate
/// (`docs/diarization-offline-spike.md`). Turns still come at each pause, which [`crate::stream`] flushes.
const LATENCY_MODEL: c_int = 0;
/// More turns than this from one call means the library is not the one declared here.
const MAX_SEGMENTS: usize = 4096;
/// `void pk::set_num_threads(int)`, by its compiled name. The C API has no thread setting for a diarization model:
/// `parakeet_capi_set_concurrency` refuses one, and the engine then runs its default of eight threads (#1216). v0.6.1 is built to
/// export this everywhere; look for it again when the pinned version changes.
#[cfg(target_env = "msvc")]
const SET_THREADS: &CStr = c"?set_num_threads@pk@@YAXH@Z";
#[cfg(not(target_env = "msvc"))]
const SET_THREADS: &CStr = c"_ZN2pk15set_num_threadsEi";

#[repr(C)]
struct Segment {
    speaker: c_int,
    start: c_float,
    end: c_float,
}

type Load = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type Free = unsafe extern "C" fn(*mut c_void);
type SetThreads = unsafe extern "C" fn(c_int);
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

/// Why the system refused. The error itself names only the call that failed; the system's own words are its source.
fn reason(e: &libloading::Error) -> String {
    std::error::Error::source(e).map_or_else(|| e.to_string(), ToString::to_string)
}

fn symbol<T: Copy>(library: &Library, name: &CStr) -> Result<T, String> {
    // SAFETY: every caller names a function of the header with the signature declared above for it.
    unsafe { library.get::<T>(name) }.map(|s| *s).map_err(|e| reason(&e))
}

impl Engine {
    /// The error says why, for the log.
    pub fn load(library: &Path, model: &Path, threads: usize) -> Result<Self, String> {
        // SAFETY: the library is the pinned release Relay downloaded and checked; loading it runs no code of ours.
        let library = unsafe { Library::new(library) }.map_err(|e| reason(&e))?;
        let load: Load = symbol(&library, c"parakeet_capi_load")?;
        let free_context: Free = symbol(&library, c"parakeet_capi_free")?;
        let begin: Begin = symbol(&library, c"parakeet_capi_diarize_stream_begin_latency")?;
        let feed: Feed = symbol(&library, c"parakeet_capi_diarize_stream_feed")?;
        let time: Time = symbol(&library, c"parakeet_capi_diarize_stream_time")?;
        let free_stream: Free = symbol(&library, c"parakeet_capi_diarize_stream_free")?;
        let free_segments: FreeSegments = symbol(&library, c"parakeet_capi_free_diar_segments")?;
        let path = CString::new(model.to_str().ok_or("the model's path is not plain text")?).map_err(|e| e.to_string())?;
        let threads = c_int::try_from(threads).map_err(|e| e.to_string())?;
        // A library without it still names speakers, on more threads than its share.
        if let Ok(set_threads) = symbol::<SetThreads>(&library, SET_THREADS) {
            // SAFETY: it takes any number and stores it for the graphs this process computes later.
            unsafe { set_threads(threads) };
        }
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        let context = unsafe { load(path.as_ptr()) };
        if context.is_null() {
            return Err("the library could not load the model".to_owned());
        }
        // SAFETY: `context` is the live context just loaded.
        let stream = unsafe { begin(context, LATENCY_MODEL) };
        if stream.is_null() {
            // SAFETY: `context` came from `load` and nothing else holds it.
            unsafe { free_context(context) };
            return Err("the library could not start on the model".to_owned());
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `examples/fake_engine.rs`, which cargo builds beside the tests.
    fn fake_engine() -> std::path::PathBuf {
        let test = std::env::current_exe().expect("this test's program");
        let name = Path::new("examples").join(libloading::library_filename("fake_engine"));
        // How far down cargo puts a test's program depends on its version.
        test.ancestors().map(|folder| folder.join(&name)).find(|file| file.is_file()).expect("the fake engine is built")
    }

    #[test]
    fn a_library_that_does_not_load_says_why_in_the_systems_words() {
        let why = Engine::load(Path::new("no-such-library"), Path::new("any.gguf"), 1).err().expect("there is no such library");
        assert!(!why.ends_with(" failed"), "only the name of the call: {why}");
    }

    #[test]
    fn the_engine_runs_on_the_threads_it_was_given() {
        for threads in [1, 3] {
            let mut engine = Engine::load(&fake_engine(), Path::new("any.gguf"), threads).expect("the fake engine loads");
            let turns = engine.feed(&[0.0; 160], false).expect("the fake engine hears");
            // The fake names the threads it would compute on as the speaker.
            assert_eq!(turns.iter().map(|t| t.speaker as usize).collect::<Vec<_>>(), [threads]);
        }
    }
}

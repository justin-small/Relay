//! A stand-in for `parakeet.cpp`'s library with the slice of it `src/ffi.rs` uses. Like v0.6.1 it computes on eight threads until
//! told otherwise, and each feed answers with one turn whose speaker is the number of threads it would compute on.

use std::ffi::{c_char, c_float, c_int, c_void};
use std::sync::atomic::{AtomicI32, Ordering};

static THREADS: AtomicI32 = AtomicI32::new(8);
static MODEL: u8 = 0;

#[repr(C)]
pub struct Segment {
    speaker: c_int,
    start: c_float,
    end: c_float,
}

fn a_handle() -> *mut c_void {
    (&raw const MODEL).cast_mut().cast()
}

#[cfg_attr(target_env = "msvc", unsafe(export_name = "?set_num_threads@pk@@YAXH@Z"))]
#[cfg_attr(not(target_env = "msvc"), unsafe(export_name = "_ZN2pk15set_num_threadsEi"))]
pub extern "C" fn set_num_threads(n: c_int) {
    THREADS.store(n, Ordering::Relaxed);
}

#[unsafe(no_mangle)]
pub extern "C" fn parakeet_capi_load(_model: *const c_char) -> *mut c_void {
    a_handle()
}

#[unsafe(no_mangle)]
pub extern "C" fn parakeet_capi_free(_context: *mut c_void) {}

#[unsafe(no_mangle)]
pub extern "C" fn parakeet_capi_diarize_stream_begin_latency(_context: *mut c_void, _latency: c_int) -> *mut c_void {
    a_handle()
}

/// # Safety
/// `segments` and `count` must be valid to write to.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn parakeet_capi_diarize_stream_feed(
    _stream: *mut c_void,
    _pcm: *const c_float,
    _samples: c_int,
    _last: c_int,
    segments: *mut *mut Segment,
    count: *mut c_int,
) -> c_int {
    let turn = Box::new(Segment { speaker: THREADS.load(Ordering::Relaxed), start: 0.0, end: 1.0 });
    // SAFETY: the caller's promise.
    unsafe { segments.write(Box::into_raw(turn)) };
    // SAFETY: the caller's promise.
    unsafe { count.write(1) };
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn parakeet_capi_diarize_stream_time(_stream: *mut c_void) -> c_float {
    0.0
}

#[unsafe(no_mangle)]
pub extern "C" fn parakeet_capi_diarize_stream_free(_stream: *mut c_void) {}

/// # Safety
/// `segments` must come from `parakeet_capi_diarize_stream_feed` and be freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn parakeet_capi_free_diar_segments(segments: *mut Segment) {
    // SAFETY: the caller's promise.
    drop(unsafe { Box::from_raw(segments) });
}

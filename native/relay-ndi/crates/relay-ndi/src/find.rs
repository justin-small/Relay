//! Finding sources: through a discovery server, extra addresses, groups and mDNS, as the SDK is configured.

use crate::ffi::{self, Api, Handle, FindCreate};
use std::ffi::CString;
use std::ptr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    pub name: String,
    /// The address the sender advertises ("192.168.1.5:5961"), empty if it gave none.
    pub address: String,
}

pub struct Finder {
    api: Arc<Api>,
    h: Handle,
}

// SAFETY: a finder is used from one thread at a time (`&mut self` where it matters); the handle has no affinity.
unsafe impl Send for Finder {}

impl Finder {
    pub fn open(show_local: bool) -> Result<Finder, String> {
        let api = ffi::api()?;
        let create = FindCreate { show_local_sources: show_local, groups: ptr::null(), extra_ips: ptr::null() };
        // SAFETY: `create` outlives the call; null groups and extra IPs mean the SDK's configuration.
        let h = unsafe { (api.find_create)(&raw const create) };
        if h.is_null() {
            return Err("NDI would not start looking for sources.".into());
        }
        Ok(Finder { api, h })
    }

    /// Wait until the set of sources changes or `ms` pass.
    pub fn wait(&mut self, ms: u32) -> bool {
        // SAFETY: `h` is live until drop.
        unsafe { (self.api.find_wait)(self.h, ms) }
    }

    pub fn sources(&mut self) -> Vec<SourceInfo> {
        let mut n: u32 = 0;
        // SAFETY: `h` is live until drop, and `n` is valid for the call.
        let p = unsafe { (self.api.find_sources)(self.h, &raw mut n) };
        if p.is_null() {
            return Vec::new();
        }
        // The returned array is valid until the next call on this finder, and is copied out before then.
        (0..n as usize)
            .map(|i| {
                // SAFETY: the library returned `n` entries at `p`, and `i` is below `n`.
                let s = unsafe { &*p.wrapping_add(i) };
                // SAFETY: the library's names and addresses are NUL-terminated strings that live as long as the entry.
                let name = unsafe { ffi::text(s.name) };
                // SAFETY: as for the name.
                let address = unsafe { ffi::text(s.url) };
                SourceInfo { name, address }
            })
            .collect()
    }

}

/// The one finder the process keeps for looking sources up, and when it started looking. Each finder runs its own
/// discovery inside the NDI library, so there is not one per receiver or per scan.
static SHARED: Mutex<Option<(Finder, Instant)>> = Mutex::new(None);
/// How long one look holds the shared finder, so that several lookups take turns.
const STEP_MS: u32 = 100;

/// Run `look` on the shared finder, starting it first if there is none; `look` also gets how long it has been looking.
fn with_shared<T>(look: impl FnOnce(&mut Finder, Duration) -> T) -> Result<T, String> {
    let mut slot = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    let (finder, since) = match &mut *slot {
        Some(s) => s,
        None => slot.insert((Finder::open(true)?, Instant::now())),
    };
    Ok(look(finder, since.elapsed()))
}

/// The source called `name`, waiting up to `seconds` for it to appear.
pub fn locate(name: &str, seconds: f64) -> Result<Option<SourceInfo>, String> {
    let end = Instant::now() + Duration::from_secs_f64(seconds.max(0.0));
    loop {
        let left = u32::try_from(end.saturating_duration_since(Instant::now()).as_millis()).unwrap_or(u32::MAX);
        let found = with_shared(|f, _| {
            let found = f.sources().into_iter().find(|s| s.name == name);
            if found.is_none() && left > 0 {
                f.wait(left.min(STEP_MS));
            }
            found
        })?;
        if found.is_some() || left == 0 {
            return Ok(found);
        }
    }
}

/// What is on the network. A finder that has just started is given `seconds` to hear from everyone first.
pub fn scan(seconds: f64) -> Result<Vec<SourceInfo>, String> {
    let warm_up = Duration::from_secs_f64(seconds.max(0.0));
    loop {
        let found = with_shared(|f, looked| {
            if looked >= warm_up {
                return Some(f.sources());
            }
            f.wait(STEP_MS);
            None
        })?;
        if let Some(found) = found {
            return Ok(found);
        }
    }
}

/// Let the shared finder go (NDI is switched off); the next lookup starts another.
pub fn close() {
    let gone = SHARED.lock().unwrap_or_else(PoisonError::into_inner).take();
    drop(gone);
}

impl Drop for Finder {
    fn drop(&mut self) {
        // SAFETY: `h` came from find_create and is destroyed once.
        unsafe { (self.api.find_destroy)(self.h) }
    }
}

pub(crate) fn cstr(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

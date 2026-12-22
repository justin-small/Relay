//! The open-file limit. Every connection is an open file, and macOS gives an app started from the desktop 256 of them: past
//! that `accept` fails, and so does opening the database or a settings file. Relay raises its own limit at start and never
//! takes more connections than what was granted leaves room for.

use std::sync::atomic::{AtomicUsize, Ordering};

/// Open files kept back from connections: the database, settings, recordings, devices and calls Relay makes.
pub const RESERVED: usize = 256;

/// The most connections the open-file limit leaves room for; no limit until [`raise`] has run.
static ROOM: AtomicUsize = AtomicUsize::new(usize::MAX);

/// How many connections `granted` open files leave room for: all but [`RESERVED`], and never less than half.
pub fn room_for(granted: u64) -> usize {
    let granted = usize::try_from(granted).unwrap_or(usize::MAX);
    granted.saturating_sub(RESERVED).max(granted / 2)
}

pub fn room() -> usize {
    ROOM.load(Ordering::Relaxed)
}

/// Raise the soft limit towards the hard one (Windows has no such limit).
pub fn raise() {
    #[cfg(unix)]
    {
        use rustix::process::{getrlimit, setrlimit, Resource, Rlimit};
        // Plenty for every cap, and below what macOS refuses even when the hard limit says "unlimited".
        const WANT: u64 = 8192;
        let now = getrlimit(Resource::Nofile);
        let target = now.maximum.map_or(WANT, |m| m.min(WANT));
        if now.current.is_some_and(|c| c < target) && setrlimit(Resource::Nofile, Rlimit { current: Some(target), maximum: now.maximum }).is_err() {
            tracing::warn!("the open-file limit could not be raised");
        }
        if let Some(granted) = getrlimit(Resource::Nofile).current {
            let room = room_for(granted);
            ROOM.store(room, Ordering::Relaxed);
            tracing::info!(open_files = granted, connections = room, "open-file limit");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn some_files_are_always_kept_back() {
        assert_eq!(room_for(8192), 8192 - RESERVED);
        assert_eq!(room_for(256), 128);
        assert_eq!(room_for(0), 0);
    }
}

//! Keeps the computer from idling to sleep while captions run: a laptop nobody touches must not stop the service.
//! The screen may still turn off. Each system's own means is used, and is let go when the hold is dropped or
//! Relay ends: `caffeinate` on a Mac, `systemd-inhibit` on Linux, `SetThreadExecutionState` on Windows.

use crate::backend::Status;

/// The wake lock, following the backend's status.
#[derive(Default)]
pub struct Awake {
    hold: Option<Hold>,
}

impl Awake {
    /// Hold while capturing, and at no other time.
    pub fn follow(&mut self, status: Status) {
        if status != Status::Capturing {
            self.hold = None;
        } else if self.hold.is_none() {
            // A system that refuses is asked again at the next change.
            self.hold = Hold::take()
                .map_err(|e| eprintln!("could not keep the computer awake: {e}"))
                .ok();
        }
    }
}

/// Ends its thread when dropped. Windows ties the request to the thread that made it, so it has one of its own.
#[cfg(windows)]
struct Hold {
    _release: std::sync::mpsc::Sender<()>,
}

#[cfg(windows)]
impl Hold {
    fn take() -> std::io::Result<Hold> {
        use windows_sys::Win32::System::Power::{
            SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
        };
        let (release, released) = std::sync::mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("relay-awake".into())
            .spawn(move || {
                // SAFETY: takes flags by value and affects only this thread's execution state.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
                let _ = released.recv(); // returns when the sender is dropped
                                         // SAFETY: as above; this clears the request.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            })?;
        Ok(Hold { _release: release })
    }
}

/// A helper process that holds the system's lock for as long as it lives.
#[cfg(not(windows))]
struct Hold {
    child: std::process::Child,
}

#[cfg(not(windows))]
impl Hold {
    fn take() -> std::io::Result<Hold> {
        use std::process::{Command, Stdio};
        let mut command = if cfg!(target_os = "macos") {
            // -i: no idle sleep. -w: ends by itself if Relay does.
            let mut c = Command::new("/usr/bin/caffeinate");
            c.args(["-i", "-w"])
                .arg(std::process::id().to_string())
                .stdin(Stdio::null());
            c
        } else {
            // `cat` reads Relay's end of a pipe, so the lock also goes if Relay dies.
            let mut c = Command::new("systemd-inhibit");
            c.args([
                "--what=sleep:idle",
                "--who=Relay",
                "--why=Captions are running",
                "--mode=block",
                "cat",
            ])
            .stdin(Stdio::piped());
            c
        };
        Ok(Hold {
            child: command
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?,
        })
    }
}

#[cfg(not(windows))]
impl Drop for Hold {
    fn drop(&mut self) {
        // Closing the pipe ends `cat` and so systemd-inhibit; caffeinate, which has none, is stopped outright.
        if self.child.stdin.take().is_none() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(any(windows, target_os = "macos"))] // a Linux runner need not have systemd
    fn the_computer_is_held_awake_only_while_capturing() {
        let mut awake = Awake::default();
        awake.follow(Status::Running);
        assert!(awake.hold.is_none());
        awake.follow(Status::Capturing);
        awake.follow(Status::Capturing);
        assert!(awake.hold.is_some());
        awake.follow(Status::Error);
        assert!(awake.hold.is_none());
    }
}

//! Pictures for a multiview box, through ffmpeg when this computer has it. ffmpeg only decodes: it is fed the same fragments a browser
//! gets on its standard input, so it opens no connection of its own.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use relay_core::caps::PictureTap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::runtime::Handle;
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinHandle;

use crate::feed::{Feed, State};
use crate::service::{Service, MAX_LIVE};

/// The largest box decoded, each way.
const MAX_SIDE: usize = 1920;
const AGAIN: Duration = Duration::from_secs(3);

/// Where ffmpeg is: the `PATH`, then where package managers put it (a desktop app's `PATH` is short).
pub fn ffmpeg() -> Option<PathBuf> {
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let listed = std::env::var_os("PATH").map_or_else(Vec::new, |p| std::env::split_paths(&p).collect::<Vec<_>>());
    listed.into_iter().chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from)).map(|d| d.join(name)).find(|p| p.is_file())
}

type Latest = Arc<Mutex<Option<(Arc<[u8]>, Instant)>>>;

struct Tap {
    latest: Latest,
    /// The camera has no feed because `MAX_LIVE` others do.
    full: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

/// `MAX_LIVE`, said on the box of a camera over it.
const FULL: &str = "Only 8 cameras can be live";
const _: () = assert!(MAX_LIVE == 8, "`FULL` names the limit");

impl PictureTap for Tap {
    fn latest(&self) -> Option<(Arc<[u8]>, Instant)> {
        self.latest.lock().ok()?.clone()
    }

    fn note(&self) -> Option<&'static str> {
        self.full.load(Ordering::Relaxed).then_some(FULL)
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        // The task owns ffmpeg with `kill_on_drop`.
        self.task.abort();
    }
}

/// Decode camera `id` to `width` x `height` RGB until the tap is dropped.
pub fn open(service: &Arc<Service>, handle: &Handle, id: &str, width: usize, height: usize) -> Option<Box<dyn PictureTap>> {
    let program = ffmpeg()?;
    if !(2..=MAX_SIDE).contains(&width) || !(2..=MAX_SIDE).contains(&height) || !service.cameras().iter().any(|c| c.id == id) {
        return None;
    }
    let latest: Latest = Arc::default();
    let (service, id, out) = (Arc::clone(service), id.to_owned(), Arc::clone(&latest));
    let full = Arc::new(AtomicBool::new(false));
    let over = Arc::clone(&full);
    let task = handle.spawn(async move {
        loop {
            let feed = service.feed(&id);
            // The camera was there when the tap opened, so no feed means no room.
            over.store(feed.is_none() && service.running() && service.cameras().iter().any(|c| c.id == id), Ordering::Relaxed);
            if let Some(feed) = feed {
                run(&program, &feed, width, height, &out).await;
            }
            tokio::time::sleep(AGAIN).await;
        }
    });
    Some(Box::new(Tap { latest, full, task }))
}

/// One ffmpeg for as long as the camera plays.
async fn run(program: &std::path::Path, feed: &Feed, width: usize, height: usize, out: &Latest) {
    let mut state = feed.state.subscribe();
    let mut pictures = feed.pictures.subscribe();
    let segment = loop {
        match &*state.borrow_and_update() {
            State::Playing(init) => break init.segment.clone(),
            State::Failed(_) => return,
            State::Connecting => {}
        }
        if state.changed().await.is_err() {
            return;
        }
    };
    let fit = format!("scale={width}:{height}:force_original_aspect_ratio=decrease,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,fps=10");
    let spawned = Command::new(program)
        .args(["-hide_banner", "-loglevel", "quiet", "-fflags", "nobuffer", "-flags", "low_delay", "-probesize", "32768", "-f", "mp4", "-i", "pipe:0"])
        .args(["-vf", &fit, "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    let Ok(mut child) = spawned else { return };
    let (Some(mut stdin), Some(mut stdout)) = (child.stdin.take(), child.stdout.take()) else { return };
    let feeding = async {
        stdin.write_all(&segment).await.ok()?;
        let mut synced = false;
        loop {
            tokio::select! {
                next = pictures.recv() => match next {
                    Ok((keyframe, fragment)) => {
                        synced |= keyframe;
                        if synced {
                            stdin.write_all(&fragment).await.ok()?;
                        }
                    }
                    Err(RecvError::Lagged(_)) => synced = false,
                    Err(RecvError::Closed) => return None::<()>,
                },
                // New parameters or the end of the camera: start over.
                _ = state.changed() => return None,
            }
        }
    };
    let reading = async {
        let mut frame = vec![0u8; width * height * 3];
        loop {
            stdout.read_exact(&mut frame).await.ok()?;
            if let Ok(mut slot) = out.lock() {
                *slot = Some((Arc::from(frame.as_slice()), Instant::now()));
            }
        }
        #[allow(unreachable_code, reason = "gives the block its type")]
        None::<()>
    };
    tokio::select! {
        _ = feeding => {}
        _ = reading => {}
    }
}

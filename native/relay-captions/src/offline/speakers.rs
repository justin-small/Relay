//! Who spoke, beside an offline session: Relay started again as the diarizer (`relay-diar`), fed the same audio. Its turns
//! join the session's events as a `diarized_transcript`. Losing it costs the names, never the words.

use std::path::Path;
use std::process::Stdio;

use serde_json::json;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

use super::install;
use super::load::Share;
use crate::session::Incoming;

/// Pieces of audio waiting to be written; the diarizer works many times faster than speech.
const WAITING: usize = 512;
/// Room for why a library did not load; a turn is far shorter.
const MAX_LINE: u64 = 1024;

/// The diarizer's audio input. `None` once it has fallen behind or gone.
pub(super) struct Speakers(Option<mpsc::Sender<Vec<u8>>>);

impl Speakers {
    pub(super) fn off() -> Self {
        Self(None)
    }

    /// Start `program` as the diarizer on `threads`, sending its turns to `events`.
    pub(super) fn start(program: &Path, dir: &Path, threads: Share, events: mpsc::Sender<Incoming>) -> Self {
        let mut command = Command::new(program);
        command
            .arg(relay_diar::ARG)
            .arg(install::library_path(dir))
            .arg(install::diar_model_path(dir))
            .arg(threads.threads.to_string())
            .env("PARAKEET_DEVICE", "cpu")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // no console window
        let Ok(mut child) = command.spawn() else {
            tracing::warn!("speaker labels could not be started");
            return Self::off();
        };
        #[cfg(windows)]
        let job = super::tie_to_this_process(&child);
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Self::off();
        };
        let (audio, mut waiting) = mpsc::channel::<Vec<u8>>(WAITING);
        tokio::spawn(async move {
            while let Some(bytes) = waiting.recv().await {
                if stdin.write_all(&bytes).await.is_err() {
                    return;
                }
            }
        });
        tokio::spawn(async move {
            // Held until the last turn is read: dropping the child kills it.
            let _child = child;
            let _threads = threads;
            #[cfg(windows)]
            let _job = job;
            let mut lines = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                let mut one = (&mut lines).take(MAX_LINE);
                let read = tokio::select! {
                    read = one.read_line(&mut line) => read,
                    () = events.closed() => return,
                };
                if !matches!(read, Ok(1..)) {
                    return;
                }
                if let Some(why) = line.strip_prefix(relay_diar::NOT_STARTED) {
                    tracing::warn!("speaker labels could not be started: {}", why.trim_end());
                    return;
                }
                if let Some(event) = event(&line) {
                    if events.send(Incoming::Text(event)).await.is_err() {
                        return;
                    }
                }
            }
        });
        Self(Some(audio))
    }

    /// 16 kHz samples, the same ones the captions are cut from.
    pub(super) fn hear(&mut self, samples: &[i16]) {
        let Some(audio) = &self.0 else { return };
        // Dropping a piece would shift every later turn, so falling behind ends the labels.
        if audio.try_send(samples.iter().flat_map(|s| s.to_le_bytes()).collect()).is_err() {
            tracing::warn!("speaker labels stopped: the diarizer fell behind or closed");
            self.0 = None;
        }
    }
}

/// The diarizer's `speaker start end` line as the event the transcript reads.
fn event(line: &str) -> Option<String> {
    let mut parts = line.split_whitespace();
    let speaker: u32 = parts.next()?.parse().ok()?;
    let start: f64 = parts.next()?.parse().ok()?;
    let end: f64 = parts.next()?.parse().ok()?;
    (start.is_finite() && end >= start && end.is_finite())
        .then(|| json!({"type": "diarized_transcript", "words": [{"type": "word", "speaker_id": speaker.to_string(), "start": start, "end": end}]}).to_string())
}

//! Who spoke when, for offline Talkback: Nemotron 3 Diarization in `parakeet.cpp`'s library, in a process of its own so a
//! fault in it never takes Relay down. The program is Relay itself, started as `<relay> --diarize <library> <model> <threads>`: audio
//! comes in on standard input as 16 kHz mono 16-bit little-endian, and each turn that ends goes out as a line
//! `speaker start end`, in seconds of the audio that came in. An engine that does not start says why in one line, after
//! [`NOT_STARTED`].

mod ffi;
pub mod stream;

use std::io::{Read as _, Write as _};
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use stream::Failed;

/// The first argument that makes Relay the diarizer.
pub const ARG: &str = "--diarize";
/// Starts the line that says why the engine did not start.
pub const NOT_STARTED: &str = "not started: ";
/// No audio for this long is a pause: the capture holds silent frames back.
const GAP: Duration = Duration::from_millis(600);
/// Four threads at most: captions and the transcriber share the computer.
const MAX_THREADS: usize = 4;

/// The exit code when this process was started as the diarizer, or `None` to carry on as Relay.
pub fn run_if_asked() -> Option<u8> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != ARG {
        return None;
    }
    let (Some(library), Some(model)) = (args.next(), args.next()) else {
        return Some(2);
    };
    let threads = threads(args.next().and_then(|n| n.to_str()?.parse().ok()));
    Some(u8::from(run(Path::new(&library), Path::new(&model), threads).is_err()))
}

/// The number asked for, within what is sensible here; without one, all of that.
fn threads(asked: Option<usize>) -> usize {
    let most = std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(MAX_THREADS);
    asked.map_or(most, |n| n.clamp(1, most))
}

fn run(library: &Path, model: &Path, threads: usize) -> Result<(), Failed> {
    let engine = match ffi::Engine::load(library, model, threads) {
        Ok(engine) => engine,
        Err(why) => {
            // This process ends either way, so a closed pipe changes nothing.
            let _ = writeln!(std::io::stdout(), "{NOT_STARTED}{why}");
            return Err(Failed);
        }
    };
    let mut stream = stream::Stream::new(engine);
    // Read on a thread of its own, so a chunk being worked on never stalls the pipe.
    let (send, audio) = mpsc::sync_channel::<Vec<u8>>(64);
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        let mut piece = [0_u8; 3200];
        loop {
            match input.read(&mut piece) {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    if send.send(piece.get(..n).unwrap_or_default().to_vec()).is_err() {
                        return;
                    }
                }
            }
        }
    });
    let mut out = std::io::stdout().lock();
    let mut odd = Vec::new();
    loop {
        let (turns, ended) = match audio.recv_timeout(GAP) {
            Ok(bytes) => (stream.hear(&samples(&mut odd, &bytes))?, false),
            Err(RecvTimeoutError::Timeout) => (stream.pause()?, false),
            Err(RecvTimeoutError::Disconnected) => (stream.finish()?, true),
        };
        for t in turns {
            writeln!(out, "{} {:.2} {:.2}", t.speaker, t.start, t.end).map_err(|_| Failed)?;
        }
        out.flush().map_err(|_| Failed)?;
        if ended {
            return Ok(());
        }
    }
}

/// Whole samples from `bytes`, keeping a split one in `odd` for next time.
fn samples(odd: &mut Vec<u8>, bytes: &[u8]) -> Vec<f32> {
    odd.extend_from_slice(bytes);
    let (whole, rest) = odd.as_chunks::<2>();
    let out = whole.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0).collect();
    let rest = rest.to_vec();
    *odd = rest;
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_threads_asked_for_stay_within_the_limit() {
        let most = super::threads(None);
        assert!((1..=super::MAX_THREADS).contains(&most));
        assert_eq!((super::threads(Some(0)), super::threads(Some(1)), super::threads(Some(1000))), (1, 1, most));
    }

    #[test]
    fn a_sample_split_between_two_reads_is_kept_whole() {
        let mut odd = Vec::new();
        assert_eq!(super::samples(&mut odd, &[0, 64, 0]), [0.5]);
        assert_eq!(super::samples(&mut odd, &[192]), [-0.5]);
        assert!(odd.is_empty());
    }
}

//! One synthetic NDI camera for `tools/stress.py`: a moving picture at a given size and several channels of tone.
//!
//!     cargo run --release -p relay-ndi --example stress_camera -- STRESS-1080-1 1920x1080 --fps 30 --channels 6
//!
//! It is a process of its own so the senders do not share Relay's process, the way a real camera does not.
//! Prints "ready" once the source is up, then sends until it is stopped.

use std::f64::consts::TAU;
use std::io::Write;

use relay_ndi::send::Sender;

const RATE: f64 = 48_000.0;

fn option(args: &[String], flag: &str, default: f64) -> f64 {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// A few distinct pictures to cycle, so every frame is new to the encoder: a bar sweeps across.
fn pictures(w: usize, h: usize) -> Vec<Vec<u8>> {
    let ramp = |i: usize, n: usize, from: f64, to: f64| (from + (to - from) * i as f64 / n.saturating_sub(1).max(1) as f64) as u8;
    (0..8)
        .map(|k| {
            let bar = (k * w) / 8;
            let wide = (w / 40).max(8);
            let mut img = vec![0u8; w * h * 4];
            for y in 0..h {
                for x in 0..w {
                    let lit = x >= bar && x < bar + wide;
                    let px = if lit { [255, 255, 255, 255] } else { [ramp(x, w, 40.0, 200.0), ramp(y, h, 200.0, 40.0), 0, 255] };
                    img[(y * w + x) * 4..][..4].copy_from_slice(&px);
                }
            }
            img
        })
        .collect()
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: stress_camera NAME WxH [--fps 30] [--channels 6] [--level-db -30]";
    let name = args.first().ok_or(usage)?;
    let size = args.get(1).and_then(|s| s.split_once('x')).ok_or(usage)?;
    let (w, h): (usize, usize) = (size.0.parse().map_err(|_| usage)?, size.1.parse().map_err(|_| usage)?);
    let fps = option(&args, "--fps", 30.0).max(1.0);
    let channels = option(&args, "--channels", 6.0).max(1.0) as usize;
    let amp = 10f64.powf(option(&args, "--level-db", -30.0) / 20.0);

    // The sender clocks video, so each send returns at the frame rate.
    let sender = Sender::open(name, w as u32, h as u32, fps, "BGRA")?;
    let frames = pictures(w, h);
    let per = (RATE / fps).round() as usize;
    println!("ready");
    std::io::stdout().flush().map_err(|e| e.to_string())?;

    let mut audio = vec![0f32; channels * per];
    for n in 0usize.. {
        // Channel n carries its own tone (220 Hz steps), so a lane that is mis-patched is audible in the meters.
        for (c, row) in audio.chunks_mut(per).enumerate() {
            let step = TAU * 220.0 * (c + 1) as f64 / RATE;
            for (i, s) in row.iter_mut().enumerate() {
                *s = (amp * (step * (n * per + i) as f64).sin()) as f32;
            }
        }
        sender.send(&frames[n % frames.len()], Some((&audio, channels, per)))?;
    }
    Ok(())
}

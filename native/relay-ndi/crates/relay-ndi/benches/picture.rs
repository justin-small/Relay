//! What one 1080p picture costs the viewer (issue 781): `cargo bench -p relay-ndi --bench picture`.
//! No benchmark library: each case runs for about two seconds and prints the mean time per frame.

use relay_ndi::picture::{jpeg, to_rgb};
use std::hint::black_box;
use std::time::{Duration, Instant};

const W: usize = 1920;
const H: usize = 1080;

fn time(name: &str, mut f: impl FnMut()) {
    f(); // the first call sizes whatever is reused
    let (t0, mut n) = (Instant::now(), 0u32);
    while t0.elapsed() < Duration::from_secs(2) {
        f();
        n += 1;
    }
    println!("{name:<34}{:8.2} ms/frame", t0.elapsed().as_secs_f64() * 1000.0 / f64::from(n));
}

fn main() {
    let noise = |len: usize| (0..len).map(|i| (i * 31 + i / 7) as u8).collect::<Vec<u8>>();
    let (uyvy, bgra) = (noise(W * H * 2), noise(W * H * 4));
    for (fourcc, data) in [("UYVY", &uyvy), ("BGRA", &bgra)] {
        for width in [1920, 1280, 640] {
            time(&format!("to_rgb {fourcc} 1080p to {width}"), || {
                black_box(to_rgb(black_box(data), W, H, fourcc, width));
            });
        }
        time(&format!("jpeg {fourcc} 1080p to 1280"), || {
            black_box(jpeg(black_box(data), W, H, fourcc, 1280, 60));
        });
    }
}

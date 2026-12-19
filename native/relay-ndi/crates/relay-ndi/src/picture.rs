//! A received frame as an ordinary RGB picture, scaled down and, for the browser viewer, encoded as JPEG (issue 296).
//! The Python viewer did the conversion in numpy and the scaling and encoding in Pillow, and managed 5 to 8 frames a
//! second at 1080p; this does the same work in one native pass.

/// An 8-bit RGB picture, rows packed.
pub struct Rgb {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

/// The frame as RGB no wider than `max_width` (smaller pictures are not enlarged). UYVY is read as BT.709 limited
/// range with each pixel pair sharing its chroma, as the viewer always did. None for a pixel format not handled.
pub fn to_rgb(data: &[u8], width: usize, height: usize, fourcc: &str, max_width: usize) -> Option<Rgb> {
    SCRATCH.with_borrow_mut(|s| {
        let mut out = Vec::new();
        let (width, height) = render(data, width, height, fourcc, max_width, s, &mut out)?;
        Some(Rgb { width, height, data: out })
    })
}

/// What a thread keeps between frames (issue 781): a viewer converts on its receiver's thread, so a running picture
/// allocates nothing but what it hands out.
#[derive(Default)]
struct Scratch {
    /// The (input, output) sizes `xs` and `ys` were made for.
    sizes: [usize; 4],
    xs: Spans,
    ys: Spans,
    /// One UYVY row as RGB.
    row: Vec<u8>,
    /// The input rows under one output row, weighted and summed (weights add to 256, so it fits).
    acc: Vec<u16>,
    /// The picture `jpeg` encodes.
    rgb: Vec<u8>,
    /// The panel's glass, which `glass_jpeg` encodes.
    glass: Vec<u8>,
}

thread_local!(static SCRATCH: std::cell::RefCell<Scratch> = std::cell::RefCell::default());

/// Write the converted and scaled picture into `out`; its width and height.
fn render(data: &[u8], width: usize, height: usize, fourcc: &str, max_width: usize, s: &mut Scratch, out: &mut Vec<u8>) -> Option<(usize, usize)> {
    if width < 2 || height < 2 {
        return None;
    }
    let (uyvy, bpp) = match fourcc {
        "UYVY" if width.is_multiple_of(2) => (true, 2),
        "BGRA" | "BGRX" | "RGBA" | "RGBX" => (false, 4),
        _ => return None,
    };
    let stride = width.checked_mul(bpp)?;
    let data = data.get(..stride.checked_mul(height)?)?;
    let order = if fourcc.starts_with("BGR") { [2, 1, 0] } else { [0, 1, 2] };
    let new_w = width.min(max_width.max(1));
    let new_h = if new_w == width { height } else { ((height as f64 * new_w as f64 / width as f64).round() as usize).max(1) };
    out.resize(new_w * new_h * 3, 0);
    if new_w == width {
        if uyvy {
            for (src, dst) in data.chunks_exact(stride).zip(out.chunks_exact_mut(width * 3)) {
                uyvy_row(src, dst);
            }
        } else {
            // Two loops rather than one indexed by `order`: with the places fixed the compiler vectorizes them.
            let pixels = data.as_chunks::<4>().0.iter().zip(out.as_chunks_mut::<3>().0.iter_mut());
            if order[0] == 2 {
                pixels.for_each(|(p, o)| *o = [p[2], p[1], p[0]]);
            } else {
                pixels.for_each(|(p, o)| *o = [p[0], p[1], p[2]]);
            }
        }
        return Some((new_w, new_h));
    }
    if s.sizes != [width, height, new_w, new_h] {
        (s.xs, s.ys) = (spans(width, new_w), spans(height, new_h));
        s.sizes = [width, height, new_w, new_h];
    }
    s.row.resize(width * 3, 0);
    // Down first: summing whole rows is what the compiler vectorizes, and only `new_h` rows then go across.
    let mut in_row = usize::MAX; // which input row `s.row` holds: neighbouring output rows share one
    for ((&first, weights), dst) in s.ys.first.iter().zip(s.ys.weights.chunks_exact(s.ys.taps)).zip(out.chunks_exact_mut(new_w * 3)) {
        s.acc.resize(if uyvy { width * 3 } else { stride }, 0);
        // The first row is written over the last output row's sums rather than added to zeroes.
        for (n, (y, &wt)) in (first..).zip(weights).filter(|(_, wt)| **wt > 0).enumerate() {
            let src = &data[y * stride..(y + 1) * stride];
            let src = if uyvy {
                if in_row != y {
                    uyvy_row(src, &mut s.row);
                    in_row = y;
                }
                &s.row[..]
            } else {
                src
            };
            let sums = s.acc.iter_mut().zip(src);
            if n == 0 {
                sums.for_each(|(a, &v)| *a = u16::from(v) * wt);
            } else {
                sums.for_each(|(a, &v)| *a += u16::from(v) * wt);
            }
        }
        if uyvy {
            across::<3, false>(&s.acc, &s.xs, dst);
        } else if order[0] == 2 {
            across::<4, true>(&s.acc, &s.xs, dst);
        } else {
            across::<4, false>(&s.acc, &s.xs, dst);
        }
    }
    Some((new_w, new_h))
}

/// One row of UYVY as RGB.
fn uyvy_row(src: &[u8], dst: &mut [u8]) {
    for (px, o) in src.as_chunks::<4>().0.iter().zip(dst.as_chunks_mut::<6>().0.iter_mut()) {
        let (u, v) = (f32::from(px[0]) - 128.0, f32::from(px[2]) - 128.0);
        let (r, g, b) = (1.7927 * v, -0.2132 * u - 0.5329 * v, 2.1124 * u);
        for (k, y) in [px[1], px[3]].into_iter().enumerate() {
            let y = (f32::from(y) - 16.0) * 1.1644;
            o[3 * k] = (y + r).clamp(0.0, 255.0) as u8;
            o[3 * k + 1] = (y + g).clamp(0.0, 255.0) as u8;
            o[3 * k + 2] = (y + b).clamp(0.0, 255.0) as u8;
        }
    }
}

/// Shrink one summed row of `PX`-byte pixels into RGB; `BGR` says the first and third channels swap places.
fn across<const PX: usize, const BGR: bool>(acc: &[u16], xs: &Spans, dst: &mut [u8]) {
    // `acc` holds the vertical sums, still in 256ths.
    let pixels = acc.as_chunks::<PX>().0;
    // The tap counts of the usual ratios (1080p to 720p is 2) are written out, so the inner loop is unrolled.
    match xs.taps {
        2 => across_fixed::<PX, 2, BGR>(pixels, xs, dst),
        3 => across_fixed::<PX, 3, BGR>(pixels, xs, dst),
        4 => across_fixed::<PX, 4, BGR>(pixels, xs, dst),
        taps => {
            for ((&first, weights), o) in xs.first.iter().zip(xs.weights.chunks_exact(taps)).zip(dst.as_chunks_mut::<3>().0.iter_mut()) {
                *o = mix::<PX, BGR>(&pixels[first..first + taps], weights);
            }
        }
    }
}

fn across_fixed<const PX: usize, const T: usize, const BGR: bool>(pixels: &[[u16; PX]], xs: &Spans, dst: &mut [u8]) {
    for ((&first, weights), o) in xs.first.iter().zip(xs.weights.as_chunks::<T>().0).zip(dst.as_chunks_mut::<3>().0.iter_mut()) {
        let under: &[[u16; PX]; T] = pixels[first..first + T].try_into().unwrap_or(&[[0; PX]; T]);
        *o = mix::<PX, BGR>(under, weights);
    }
}

/// One output pixel: the input pixels under it, each by its weight.
#[allow(clippy::inline_always, reason = "called for every output pixel with constant parameters, so the scaling loops need it inlined")]
#[inline(always)]
fn mix<const PX: usize, const BGR: bool>(pixels: &[[u16; PX]], weights: &[u16]) -> [u8; 3] {
    let mut sum = [1u32 << 15; 4]; // half, to round; four lanes, so a pixel is one SIMD add
    for (p, &wt) in pixels.iter().zip(weights) {
        let wide: [u16; 4] = std::array::from_fn(|c| if c < PX { p[c] } else { 0 });
        for (s, v) in sum.iter_mut().zip(wide) {
            *s += u32::from(v) * u32::from(wt);
        }
    }
    let [a, b, c, _] = sum.map(|s| (s >> 16) as u8);
    if BGR {
        [c, b, a]
    } else {
        [a, b, c]
    }
}

/// For each output index, the `taps` input cells from `first[i]` and their weights (zero for cells it does not reach).
#[derive(Default)]
struct Spans {
    taps: usize,
    first: Vec<usize>,
    weights: Vec<u16>,
}

/// A box filter from `src` cells to `dst`, so shrinking averages every pixel it covers. Weights are in 256ths and
/// add up to exactly 256 for each output, so a flat colour stays that colour.
fn spans(src: usize, dst: usize) -> Spans {
    let ratio = src as f64 / dst as f64;
    let cells = |i: usize| {
        let (a, b) = (i as f64 * ratio, (i + 1) as f64 * ratio);
        let first = (a.floor() as usize).min(src - 1);
        // The tolerance keeps a boundary that is whole but for rounding from adding an empty tap.
        (a, first, ((b - 1e-9).ceil() as usize).clamp(first + 1, src))
    };
    let taps = (0..dst).map(|i| cells(i).2 - cells(i).1).max().unwrap_or(1);
    let mut out = Spans { taps, first: Vec::with_capacity(dst), weights: Vec::with_capacity(dst * taps) };
    for i in 0..dst {
        let (a, first, last) = cells(i);
        let start = first.min(src - taps);
        // Rounding the running total rather than each share keeps the sum exact.
        let upto = |j: usize| {
            if j >= last {
                256
            } else if j <= first {
                0
            } else {
                ((j as f64 - a) / ratio * 256.0).round().clamp(0.0, 256.0) as u16
            }
        };
        out.first.push(start);
        out.weights.extend((start..start + taps).map(|j| upto(j + 1) - upto(j)));
    }
    out
}

/// A packed RGB picture as a JPEG. None when `rgb` is not `width` by `height` or the encode fails.
pub fn jpeg_rgb(rgb: &[u8], width: usize, height: usize, quality: u8) -> Option<Vec<u8>> {
    if rgb.len() != width.checked_mul(height)?.checked_mul(3)? {
        return None;
    }
    let mut out = Vec::with_capacity(rgb.len() / 8);
    let enc = jpeg_encoder::Encoder::new(&mut out, quality.clamp(1, 100));
    enc.encode(rgb, u16::try_from(width).ok()?, u16::try_from(height).ok()?, jpeg_encoder::ColorType::Rgb).ok()?;
    Some(out)
}

/// The frame as a JPEG no wider than `max_width`. None for a pixel format not handled or a failed encode.
pub fn jpeg(data: &[u8], width: usize, height: usize, fourcc: &str, max_width: usize, quality: u8) -> Option<Vec<u8>> {
    SCRATCH.with_borrow_mut(|s| {
        let mut rgb = std::mem::take(&mut s.rgb);
        let out = render(data, width, height, fourcc, max_width, s, &mut rgb).and_then(|(w, h)| jpeg_rgb(&rgb, w, h, quality));
        s.rgb = rgb;
        out
    })
}

/// A panel's glass as it is scanned: portrait, both sides a multiple of 16 so a hardware JPEG decoder writes exactly
/// this many pixels.
pub const GLASS: (usize, usize) = (800, 1280);

/// The frame as a JPEG of a panel's whole glass: fitted into the panel as it hangs (`turn` is its rotation in degrees),
/// black around it, and turned here so the panel only has to decode it. A smaller frame is not enlarged.
pub fn glass_jpeg(data: &[u8], width: usize, height: usize, fourcc: &str, turn: u16, quality: u8) -> Option<Vec<u8>> {
    SCRATCH.with_borrow_mut(|s| {
        let mut rgb = std::mem::take(&mut s.rgb);
        let mut glass = std::mem::take(&mut s.glass);
        let (lw, lh) = if turn == 90 || turn == 270 { (GLASS.1, GLASS.0) } else { GLASS };
        let fit = lw.min(width.checked_mul(lh)?.checked_div(height)?);
        let out = render(data, width, height, fourcc, fit, s, &mut rgb).and_then(|(w, h)| {
            place(&rgb, w, h.min(lh), (lw, lh), turn, &mut glass);
            jpeg_rgb(&glass, GLASS.0, GLASS.1, quality)
        });
        s.rgb = rgb;
        s.glass = glass;
        out
    })
}

/// Put a `w` by `h` picture in the middle of a black `logical` screen, written in the glass's own order.
fn place(rgb: &[u8], w: usize, h: usize, logical: (usize, usize), turn: u16, glass: &mut Vec<u8>) {
    let (gw, gh) = GLASS;
    glass.clear();
    glass.resize(gw * gh * 3, 0);
    let (left, top) = (logical.0.saturating_sub(w) / 2, logical.1.saturating_sub(h) / 2);
    for (y, row) in rgb.chunks_exact(w * 3).take(h).enumerate() {
        for (x, pixel) in row.as_chunks::<3>().0.iter().enumerate() {
            let (lx, ly) = (left + x, top + y);
            let (px, py) = match turn {
                90 => (gw.wrapping_sub(1 + ly), lx),
                180 => (gw.wrapping_sub(1 + lx), gh.wrapping_sub(1 + ly)),
                270 => (ly, gh.wrapping_sub(1 + lx)),
                _ => (lx, ly),
            };
            if px < gw && py < gh {
                let at = (py * gw + px) * 3;
                if let Some(o) = glass.get_mut(at..at + 3) {
                    o.copy_from_slice(pixel);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grey_uyvy_is_grey_rgb() {
        let d: Vec<u8> = [128u8, 126, 128, 126].repeat(8 * 4 / 2);
        let img = to_rgb(&d, 8, 4, "UYVY", 100).unwrap();
        assert_eq!((img.width, img.height), (8, 4));
        assert!(img.data.iter().all(|v| (i32::from(*v) - 128).abs() <= 1), "{:?}", &img.data[..6]);
    }

    #[test]
    fn bgra_swaps_to_rgb_and_scales_down_by_averaging() {
        let mut d = Vec::new();
        for x in 0..8 {
            d.extend_from_slice(if x % 2 == 0 { &[0, 0, 255, 255] } else { &[0, 0, 0, 255] }); // red, black
        }
        let img = to_rgb(&d.repeat(4), 8, 4, "BGRA", 4).unwrap();
        assert_eq!((img.width, img.height), (4, 2));
        assert!(img.data.chunks(3).all(|p| p[0] == 128 && p[1] == 0 && p[2] == 0), "{:?}", &img.data[..6]);
    }

    /// The integer pass (issue 781) against a plain box filter over the full-size conversion, at awkward ratios,
    /// with sizes changing between calls so the kept tables are rebuilt.
    #[test]
    fn scaling_is_within_a_level_or_two_of_a_floating_point_box_filter() {
        for (w, h, to) in [(64, 36, 48), (64, 36, 20), (50, 30, 49), (64, 36, 1), (8, 200, 3), (64, 36, 48)] {
            for fourcc in ["UYVY", "BGRA", "RGBX"] {
                let d: Vec<u8> = (0..w * h * 4).map(|i| (i * 37 + i / 11) as u8).collect();
                let full = to_rgb(&d, w, h, fourcc, w).unwrap();
                let got = to_rgb(&d, w, h, fourcc, to).unwrap();
                assert_eq!(got.width, to);
                let (rx, ry) = (w as f64 / got.width as f64, h as f64 / got.height as f64);
                let cover = |i: usize, r: f64, j: usize| ((((i + 1) as f64 * r).min(j as f64 + 1.0) - (i as f64 * r).max(j as f64)) / r).max(0.0);
                for (n, &v) in got.data.iter().enumerate() {
                    let (x, y, c) = (n / 3 % got.width, n / 3 / got.width, n % 3);
                    let want: f64 = (0..h).flat_map(|j| (0..w).map(move |i| (i, j))).map(|(i, j)| f64::from(full.data[(j * w + i) * 3 + c]) * cover(x, rx, i) * cover(y, ry, j)).sum();
                    assert!((f64::from(v) - want).abs() <= 2.0, "{fourcc} {w}x{h} to {to} at {x},{y},{c}: {v} for {want:.2}");
                }
            }
        }
    }

    #[test]
    fn short_odd_or_huge_frames_give_none() {
        assert!(to_rgb(&[0; 8], 8, 4, "UYVY", 4).is_none());
        assert!(to_rgb(&[0; 400], 7, 4, "UYVY", 4).is_none());
        assert!(to_rgb(&[0; 400], usize::MAX, 4, "BGRA", 4).is_none());
        assert!(to_rgb(&[0; 400], 1 << 40, 1 << 40, "BGRA", 4).is_none());
    }

    #[test]
    fn a_landscape_frame_is_turned_onto_the_portrait_glass() {
        let (mut glass, red) = (Vec::new(), [255u8, 0, 0]);
        // A 2 by 1 picture: red then black, in the middle of the screen as the panel hangs.
        place(&[255, 0, 0, 0, 0, 0], 2, 1, (1280, 800), 90, &mut glass);
        // At 90 degrees the screen's left is the glass's top, so red is above black.
        let at = |g: &[u8], x: usize, y: usize| [g[(y * 800 + x) * 3], g[(y * 800 + x) * 3 + 1], g[(y * 800 + x) * 3 + 2]];
        assert_eq!((at(&glass, 400, 639), at(&glass, 400, 640)), (red, [0, 0, 0]));
        place(&[255, 0, 0, 0, 0, 0], 2, 1, (1280, 800), 270, &mut glass);
        assert_eq!((at(&glass, 399, 640), at(&glass, 399, 639)), (red, [0, 0, 0]));
        let d = vec![90u8; 64 * 36 * 4];
        for turn in [0, 90, 180, 270] {
            let j = glass_jpeg(&d, 64, 36, "BGRA", turn, 60).unwrap();
            assert_eq!(&j[..2], &[0xFF, 0xD8]);
        }
        assert!(glass_jpeg(&d, 64, 0, "BGRA", 0, 60).is_none());
    }

    #[test]
    fn jpeg_has_the_jpeg_markers_and_unknown_formats_give_none() {
        let d = vec![90u8; 64 * 36 * 4];
        let j = jpeg(&d, 64, 36, "BGRA", 32, 80).unwrap();
        assert_eq!(&j[..2], &[0xFF, 0xD8]);
        assert_eq!(&j[j.len() - 2..], &[0xFF, 0xD9]);
        assert!(jpeg(&d, 64, 36, "P216", 32, 80).is_none());
    }
}

//! Properties that hold for any input: a frame of any shape is converted to a whole picture or refused, never a panic.

use quickcheck::{quickcheck, TestResult};
use relay_ndi::picture::to_rgb;

quickcheck! {
    fn any_frame_gives_a_whole_picture_or_nothing(data: Vec<u8>, width: u8, height: u8, max_width: u8, kind: u8) -> TestResult {
        let fourcc = ["UYVY", "BGRA", "BGRX", "RGBA", "RGBX", "P216"][usize::from(kind) % 6];
        let (w, h) = (usize::from(width % 24), usize::from(height % 24));
        // Repeated so that most frames are long enough to convert; an empty one stays short.
        let data = data.repeat(64);
        TestResult::from_bool(match to_rgb(&data, w, h, fourcc, usize::from(max_width)) {
            Some(img) => img.width == w.min(usize::from(max_width).max(1)) && img.height >= 1 && img.data.len() == img.width * img.height * 3,
            None => true,
        })
    }

    fn a_flat_picture_stays_flat_at_any_size(level: u8, width: u8, height: u8, max_width: u8) -> bool {
        let (w, h) = (usize::from(width % 60) + 2, usize::from(height % 60) + 2);
        let img = to_rgb(&vec![level; w * h * 4], w, h, "BGRA", usize::from(max_width));
        img.is_some_and(|img| img.data.iter().all(|&v| v == level))
    }
}

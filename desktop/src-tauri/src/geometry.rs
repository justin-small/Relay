//! The main window's size and position, kept across restarts (#787).
//!
//! The window-state plugin saves and restores them. Visibility is left out, so a start with `--minimized` stays
//! hidden. A position on a monitor that has gone is not restored, so the window opens where the system puts it; the
//! size is, and `fit` brings one that was saved on a larger screen back down.

use tauri::{plugin::TauriPlugin, PhysicalSize, WebviewWindow, Wry};
use tauri_plugin_window_state::{Builder, StateFlags};

pub const FLAGS: StateFlags = StateFlags::SIZE.union(StateFlags::POSITION).union(StateFlags::MAXIMIZED);

/// Only the main window: the others are numbered in the order they were opened.
pub fn plugin() -> TauriPlugin<Wry> {
    Builder::new().with_state_flags(FLAGS).with_filter(|label| label == "main").build()
}

/// The size to shrink to when a window of `window` pixels does not fit on a screen of `screen` pixels.
fn shrunk(window: (u32, u32), screen: (u32, u32)) -> Option<(u32, u32)> {
    (window.0 > screen.0 || window.1 > screen.1).then(|| (window.0.min(screen.0), window.1.min(screen.1)))
}

pub fn fit(w: &WebviewWindow) {
    if w.is_maximized().unwrap_or(false) {
        return;
    }
    let (Ok(Some(monitor)), Ok(size)) = (w.current_monitor(), w.outer_size()) else { return };
    let screen = monitor.work_area().size;
    if let Some((width, height)) = shrunk((size.width, size.height), (screen.width, screen.height)) {
        let _ = w.set_size(PhysicalSize { width, height });
        let _ = w.center();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_window_bigger_than_the_screen_is_shrunk() {
        assert_eq!(shrunk((1280, 860), (1920, 1040)), None);
        assert_eq!(shrunk((1920, 1040), (1920, 1040)), None);
        assert_eq!(shrunk((2560, 860), (1920, 1040)), Some((1920, 860)));
        assert_eq!(shrunk((2560, 1720), (1920, 1040)), Some((1920, 1040)));
    }

    #[test]
    fn visibility_is_never_restored() {
        assert!(!FLAGS.contains(StateFlags::VISIBLE));
    }
}

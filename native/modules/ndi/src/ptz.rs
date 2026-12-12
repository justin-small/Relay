//! Moving PTZ cameras over NDI for another module (`ptz.ndi`): one control connection per camera, opened when first used.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use relay_core::caps::{PtzCameras, PtzMove};
use relay_ndi::recv::Controller;

use crate::pool::Known;
use crate::sync::Mutex;

const MAX_OPEN: usize = 8;
/// A new connection answers within this many tries, 100 ms apart.
const TRIES: u32 = 15;

type Open = Arc<Mutex<HashMap<String, Arc<Controller>>>>;

fn send(known: &Known, open: &Open, name: &str, command: PtzMove) -> bool {
    let controller = {
        let Ok(mut open) = open.lock() else { return false };
        if let Some(c) = open.get(name) {
            Arc::clone(c)
        } else {
            let Some(c) = known(name).and_then(|src| Controller::open(&src).ok()).map(Arc::new) else { return false };
            if open.len() >= MAX_OPEN {
                open.clear();
            }
            open.insert(name.to_owned(), Arc::clone(&c));
            c
        }
    };
    for attempt in 0..TRIES {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(100));
        }
        let taken = match command {
            PtzMove::Recall(n) => controller.recall(n),
            PtzMove::Store(n) => controller.store(n),
            PtzMove::Drive { pan, tilt, zoom } => controller.drive(pan, tilt, zoom),
        };
        if taken {
            return true;
        }
    }
    if let Ok(mut open) = open.lock() {
        open.remove(name);
    }
    false
}

/// The capability, finding sources through `known`.
pub fn capability(known: Known) -> PtzCameras {
    let open = Open::default();
    PtzCameras {
        send: Box::new(move |name, command| {
            let (known, open) = (Arc::clone(&known), Arc::clone(&open));
            Box::pin(async move { tokio::task::spawn_blocking(move || send(&known, &open, &name, command)).await.unwrap_or(false) })
        }),
    }
}

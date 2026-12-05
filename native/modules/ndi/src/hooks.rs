//! What other modules use of NDI (`ndi.sources`, `ndi.subscribe`, `ndi.register_output`, `gear.ndi`): core's [`relay_core::ndi::NdiHooks`]
//! answered from the service. A hook holds the service weakly, so one a caller kept does nothing after the module stops.

use std::sync::{Arc, Weak};

use relay_core::ndi::{NdiHooks, NdiOutput, OnFrame, Unsubscribe};
use serde_json::Value;

use crate::outputs::Sink;
use crate::service::Service;

/// The capability the network map reads for NDI's boxes and channels.
pub const GEAR_NDI: &str = "gear.ndi";

pub struct Hooks(pub Weak<Service>);

impl NdiHooks for Hooks {
    fn sources(&self) -> Vec<Value> {
        self.0.upgrade().filter(|s| s.running()).map(|s| s.sources()).unwrap_or_default()
    }

    fn subscribe(&self, source: &str, on_frame: OnFrame) -> Option<Unsubscribe> {
        self.0.upgrade()?.hook_subscribe(source, on_frame)
    }

    fn register_output(&self, name: &str, width: u32, height: u32, fps: f64) -> Option<Arc<dyn NdiOutput>> {
        self.0.upgrade()?.hook_output(name, width, height, fps)
    }
}

/// A sender another module registered. Closing it stops it and frees its name.
pub struct Output {
    pub service: Weak<Service>,
    pub name: String,
    pub sink: Arc<dyn Sink>,
    pub closed: std::sync::atomic::AtomicBool,
}

impl NdiOutput for Output {
    fn send(&self, bgra: &[u8]) -> Result<(), String> {
        self.sink.send(bgra)
    }

    fn close(&self) {
        if self.closed.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        self.sink.close();
        let Some(s) = self.service.upgrade() else { return };
        // The name is freed here, not in the task: the caller may register it again at once.
        if let (true, Ok(rt)) = (s.output_closed(&self.name), tokio::runtime::Handle::try_current()) {
            rt.spawn(async move { s.report_channels().await });
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.close();
    }
}

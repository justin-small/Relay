//! What a module that uses NDI asks of the NDI module (`ndi`, #294, #658): the sources found, a shared receiver per source, and a sender of
//! its own. The NDI module provides [`NdiHooks`] under [`NDI`] while it is on; a caller looks it up each time (`Host::using`) and does
//! nothing while it is off. Frames are borrowed for the call and never copied for the caller.

use std::sync::Arc;

use serde_json::Value;

/// The capability name (`Host::provide`, `Host::using`).
pub const NDI: &str = "ndi";

/// One picture from a source's receiver. `data` is tightly packed rows of `fourcc` ("UYVY", "BGRA", "BGRX", "RGBA", "RGBX").
pub struct NdiFrame<'a> {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub fourcc: &'static str,
    pub data: &'a [u8],
}

/// Called on the receiver's thread with each picture; it must not block.
pub type OnFrame = Arc<dyn for<'a> Fn(&NdiFrame<'a>) + Send + Sync>;

/// Stops listening when called.
pub type Unsubscribe = Box<dyn FnOnce() + Send>;

/// An NDI source a caller sends frames to.
pub trait NdiOutput: Send + Sync {
    /// One BGRA picture of the size the output was registered with.
    fn send(&self, bgra: &[u8]) -> Result<(), String>;
    /// Stop sending and free the name.
    fn close(&self);
}

pub trait NdiHooks: Send + Sync + 'static {
    /// Every source found: `{"name", "machine", "source", "address", "groups", "online", "width", "height", "fps", ...}`. Empty while NDI is not running.
    fn sources(&self) -> Vec<Value>;
    /// Receive `source`'s pictures through the module's shared receiver (one per source however many listen). `None` while NDI is not running or
    /// the source cannot be received.
    fn subscribe(&self, source: &str, on_frame: OnFrame) -> Option<Unsubscribe>;
    /// Send an NDI source called `name`. `None` while NDI is not running, or when the name is empty or already in use.
    fn register_output(&self, name: &str, width: u32, height: u32, fps: f64) -> Option<Arc<dyn NdiOutput>>;
}

/// What the module provides under [`NDI`].
pub struct NdiCap(pub Arc<dyn NdiHooks>);

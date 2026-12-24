//! Relay Helper: one small program per show computer. It dials out to Relay and runs the capabilities Relay asks for.
pub mod ableton;
pub mod autostart;
pub mod capability;
mod child;
pub mod client;
pub mod config;
mod listen;
pub mod music;
pub mod propresenter;
pub mod protocol;
pub mod reaper;
pub mod tls;

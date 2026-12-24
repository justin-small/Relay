//! Relay's Rust server (#652, part of #650): the listeners, TLS and port rules of #653 on top of the skeleton.
//!
//! The server opens the plain-HTTP viewer port, the HTTPS panel port and each module's own port, and serves core's routes
//! and those of its modules. The program is `main.rs` and the desktop app runs the same [`launch`] in its own process
//! (#664); everything they do is here.

pub mod audio;
pub use audio::{lanescap, routescap};
/// Offline Talkback's speaker labels run Relay again in this mode; a program that embeds the server asks this first.
pub use relay_diar::run_if_asked as diarize_if_asked;
mod web;
pub use web::{buttons, clock, pages, statics, status, streams, ws};
mod net;
pub use net::{announce, listen, mdnsscan, netinfo, netroute, netsock, openfiles, serve, tls};
pub mod accounts;
pub mod app;
pub mod boards_routes;
pub mod cli;
pub mod dbbackup;
pub mod launch;
pub mod modules;
pub mod upgrade;
pub mod connections_routes;
pub mod netops_routes;
pub mod outside;
pub mod network_routes;
pub mod campus;
mod campus_routes;
pub mod captions;
pub mod commands;
pub mod gate;
pub mod gearcap;
pub mod harden;
pub mod helperhub;
pub mod modcaps;
pub mod modulehost;
pub mod modules_routes;
pub mod nosound;
pub mod system_routes;
pub mod levels_routes;
pub mod automation;
pub mod scheduler;
pub mod schedules_routes;
pub mod settings_routes;
pub mod org_routes;
pub mod screens_routes;
pub mod show;
pub mod spare;
pub mod tagacts;
pub mod tally;
pub mod timeline;
pub mod viewer;

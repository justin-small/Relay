//! Relay's Rust server (#652, part of #650): the listeners, TLS and port rules of #653 on top of the skeleton.
//!
//! The server opens the plain-HTTP viewer port, the HTTPS panel port and each module's own port, serves the routes its modules
//! have, and forwards the rest to a running FastAPI app when it is given one (the strangler, #651). The program is `main.rs`
//! and the desktop app runs the same [`launch`] in its own process (#664); everything they do is here.

pub mod audio;
pub use audio::{internal, lanescap, routescap};
mod web;
pub use web::{pages, statics, status, streams, ws};
mod bridge;
pub use bridge::{forward, front, pyapp};
mod net;
pub use net::{announce, listen, mdnsscan, netinfo, netroute, netsock, serve, tls};
pub mod accounts;
pub mod app;
pub mod boards_routes;
pub mod cli;
pub mod dbbackup;
pub mod launch;
mod modules;
pub mod upgrade;
pub mod connections_routes;
pub mod network_routes;
pub mod captions;
pub mod gate;
pub mod harden;
pub mod helperhub;
pub mod modcaps;
pub mod modulehost;
pub mod modules_routes;
pub mod nosound;
pub mod system_routes;
pub mod scheduler;
pub mod schedules_routes;
pub mod settings_routes;
pub mod screens_routes;
pub mod show;
pub mod tagacts;
pub mod tally;
pub mod viewer;

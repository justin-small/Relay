//! Lightkey (`lightkey.py`, #383): fires a cue over OSC (UDP, port 21600). Lightkey is macOS only.
//!
//! Lightkey 4 takes OSC over UDP or TCP on 21600. The address Relay sends is the one Lightkey's "External Control > Copy OSC Address" writes:
//!
//! `/live/<page>/cue/<cue>/activate` (or `deactivate`), with an optional argument: a float, the fade time in seconds.
//!
//! Names have their spaces written as underscores. `<page>` may be `selected` for the page open in Lightkey. Lightkey's OSC has no list of cues and nothing
//! Relay can read back, so a cue never shows on or off. A cue id is `<page>:<cue>` in that underscore form (`My_Control_Panel:Walk-in`). Only letters, digits
//! and `_ . -` are allowed in either name: the characters OSC treats as patterns (`* ? [ ] { }`) are refused so a press can never hit every cue. Press
//! activates and release deactivates; a press is sent once and never retried.

use std::sync::Arc;
use std::time::Duration;

use relay_core::future::BoxFuture;
use relay_core::net::Net;
use serde_json::{json, Value};

use crate::backend::{send_udp, Backend, BackendError, Caps, Fut, Kind, Program, Timing};
use crate::osc::{message, Arg};

pub const DEFAULT_PORT: u16 = 21600;

pub static KIND: Kind = Kind {
    id: "lightkey",
    label: "Lightkey (OSC, macOS)",
    about: "Lightkey on a Mac, with OSC input on.",
    fields: &["host", "port", "fade"],
    default_port: DEFAULT_PORT,
    caps: Caps { list: false, state: false, level: false },
    open: |p, net, _t: Timing| Arc::new(Lightkey { p, net }),
};

fn is_name(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

pub fn address_for(cue_id: &str, action: &str) -> Result<String, BackendError> {
    match cue_id.split_once(':') {
        Some((page, cue)) if is_name(page) && is_name(cue) => Ok(format!("/live/{page}/cue/{cue}/{action}")),
        _ => Err(BackendError::new("A Lightkey cue id is Page:Cue with spaces written as underscores, like My_Control_Panel:Walk-in. Use letters, digits, _ . and - only.")),
    }
}

pub struct Lightkey {
    p: Program,
    net: Net,
}

impl Lightkey {
    fn target(&self) -> Result<(&str, u16), BackendError> {
        if self.p.host.is_empty() {
            return Err(BackendError::new("Enter the address of the Mac running Lightkey first."));
        }
        Ok((&self.p.host, if self.p.port == 0 { DEFAULT_PORT } else { self.p.port }))
    }

    fn packet(&self, address: &str) -> Vec<u8> {
        match self.p.fade {
            Some(f) => message(address, &[Arg::Float(f as f32)]),
            None => message(address, &[]),
        }
    }

    async fn send(&self, data: Vec<u8>) -> Result<(), BackendError> {
        let (host, port) = self.target()?;
        send_udp(&self.net, host, port, &[(data, Duration::ZERO)], "Could not send to Lightkey. Check the address and port.").await
    }
}

impl Backend for Lightkey {
    fn press<'a>(&'a self, cue: &'a str) -> Fut<'a, ()> {
        Box::pin(async move { self.send(self.packet(&address_for(cue, "activate")?)).await })
    }

    fn release<'a>(&'a self, cue: &'a str) -> Fut<'a, ()> {
        Box::pin(async move { self.send(self.packet(&address_for(cue, "deactivate")?)).await })
    }

    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let (host, port) = match self.target() {
                Ok(t) => t,
                Err(e) => return json!({"ok": false, "detail": e.0}),
            };
            if let Err(e) = self.send(message("/relay/test", &[])).await {
                return json!({"ok": false, "detail": e.0});
            }
            json!({"ok": true, "detail": format!("Sent a test message to {host} port {port}. Lightkey does not answer OSC, so Relay cannot tell it arrived: check Lightkey is running on that Mac and its OSC log (Window menu) shows the message.")})
        })
    }
}

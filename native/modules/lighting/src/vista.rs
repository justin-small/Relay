//! Chroma-Q Vista (`vista.py`, #382): fires a playback button over OSC (UDP).
//!
//! Vista 3 R5 and later: turn OSC on under File > Preferences > OSC (OSC Server Enabled) and give Relay's address as an OSC client. Vista listens on port 8000
//! unless the operator changed it. The addresses and argument format are the ones the Bitfocus Companion module for Vista sends:
//!
//! `/V3/console/<type>/<console>/playbackButton/panel/<p>/bank/<b>/row/<r>/col/<c>` with the OSC string "true", then "false".
//!
//! Vista has no OSC "jump to cue", so a cue here is a playback button or action grid cell that runs the cuelist, defined by hand on a cue page. There is no
//! button list and no state. A cue id says which button: `<type>.<console>.<panel>.<bank>.<row>.<col>` (`EX.1.0.1.0.0`), or without the type to use the
//! Console type setting. Companion warns that an out-of-range number has crashed Vista, so every number is checked against the console's own limits
//! before anything is sent. A press is a tap: "true", 20 ms, "false", sent once and never retried.

use std::sync::Arc;
use std::time::Duration;

use relay_core::future::BoxFuture;
use relay_core::net::Net;
use serde_json::{json, Value};

use crate::backend::{send_udp, Backend, BackendError, Caps, Fut, Kind, Program, Timing};
use crate::osc::{message, Arg};

pub const DEFAULT_PORT: u16 = 8000;
pub const DEFAULT_TYPE: &str = "EX";
const LIMITS: [(&str, i64, i64); 5] = [("console", 1, 9), ("panel", 0, 10), ("bank", 0, 100), ("row", 0, 11), ("col", 0, 59)];

pub static KIND: Kind = Kind {
    id: "vista",
    label: "Chroma-Q Vista (OSC)",
    about: "Vista with OSC on.",
    fields: &["host", "port", "console"],
    default_port: DEFAULT_PORT,
    caps: Caps { list: false, state: false, level: false },
    open: |p, net, t| Arc::new(Vista { p, net, t }),
};

/// The playback button's OSC address for a cue id, or the sentence saying what is wrong with the id.
pub fn address_for(cue_id: &str, default_type: &str) -> Result<String, BackendError> {
    let mut parts: Vec<&str> = cue_id.split('.').collect();
    let default_type = if default_type.is_empty() { DEFAULT_TYPE } else { default_type };
    if parts.len() == 5 {
        parts.insert(0, default_type);
    }
    if parts.len() != 6 {
        return Err(BackendError::new("A Vista cue id is type.console.panel.bank.row.column, like EX.1.0.1.0.0."));
    }
    let ctype = parts[0];
    if !(1..=8).contains(&ctype.len()) || !ctype.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(BackendError::new("The console type is letters and digits only, like EX."));
    }
    let mut values = Vec::new();
    for ((name, lo, hi), text) in LIMITS.iter().zip(&parts[1..]) {
        let n = if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) { text.parse::<i64>().ok() } else { None };
        match n {
            Some(n) if (*lo..=*hi).contains(&n) => values.push(n),
            _ => return Err(BackendError::new(format!("The Vista {name} must be a number from {lo} to {hi}."))),
        }
    }
    let [c, p, b, r, col] = [values[0], values[1], values[2], values[3], values[4]];
    Ok(format!("/V3/console/{ctype}/{c}/playbackButton/panel/{p}/bank/{b}/row/{r}/col/{col}"))
}

pub struct Vista {
    p: Program,
    net: Net,
    t: Timing,
}

impl Vista {
    fn target(&self) -> Result<(&str, u16), BackendError> {
        if self.p.host.is_empty() {
            return Err(BackendError::new("Enter the Vista console's address first."));
        }
        Ok((&self.p.host, if self.p.port == 0 { DEFAULT_PORT } else { self.p.port }))
    }

    async fn send(&self, packets: &[(Vec<u8>, Duration)]) -> Result<(), BackendError> {
        let (host, port) = self.target()?;
        send_udp(&self.net, host, port, packets, "Could not send to the Vista console. Check its address and port.").await
    }
}

impl Backend for Vista {
    fn press<'a>(&'a self, cue: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            let addr = address_for(cue, &self.p.console)?;
            self.send(&[(message(&addr, &[Arg::Str("true")]), self.t.tap), (message(&addr, &[Arg::Str("false")]), Duration::ZERO)]).await
        })
    }

    fn release<'a>(&'a self, cue: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            let addr = address_for(cue, &self.p.console)?;
            self.send(&[(message(&addr, &[Arg::Str("false")]), Duration::ZERO)]).await
        })
    }

    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let (host, port) = match self.target() {
                Ok(t) => t,
                Err(e) => return json!({"ok": false, "detail": e.0}),
            };
            if let Err(e) = self.send(&[(message("/relay/test", &[]), Duration::ZERO)]).await {
                return json!({"ok": false, "detail": e.0});
            }
            json!({"ok": true, "detail": format!("Sent a test message to {host} port {port}. Vista does not answer OSC, so Relay cannot tell it arrived: in Vista, check File > Preferences > OSC has OSC Server Enabled and this computer as an OSC client.")})
        })
    }
}

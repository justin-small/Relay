//! The webhook's one POST (`events.send_webhook`, through the `alert_events` traffic class in Python): `http://` or `https://` (checked against the
//! public roots), out through the network port the operator chose for the class (`Host::net()`). The answer is not read past a kilobyte; any status
//! of 300 or more is an error. A redirect is not followed.

use std::time::Duration;

use relay_core::http::{Method, Request};
use relay_core::Net;

pub const TRAFFIC: &str = "alert_events";
pub const TIMEOUT: Duration = Duration::from_secs(5);
const READ: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    /// The connection failed, timed out or sent something that is not HTTP.
    Unreachable,
    /// The server answered with a redirect.
    Moved,
    /// The server answered 400 or more.
    Refused,
}

/// POST `body` as JSON to `url`.
pub async fn post(net: &Net, url: &str, body: Vec<u8>, timeout: Duration) -> Result<(), Failed> {
    let request = Request::new(Method::POST, url, timeout, READ)
        .map_err(|_| Failed::Unreachable)?
        .truncate()
        .header("Content-Type", "application/json")
        .header("User-Agent", "Relay")
        .body(body);
    let reply = net.fetch(TRAFFIC, request).await.map_err(|_| Failed::Unreachable)?;
    match reply.status {
        300..=399 => Err(Failed::Moved),
        400.. => Err(Failed::Refused),
        _ => Ok(()),
    }
}

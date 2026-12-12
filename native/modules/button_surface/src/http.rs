//! The one POST a press makes: `http://` or `https://` (checked against the public roots), out through the network port the
//! operator chose for the module (`Host::net()`). The answer is not read past a kilobyte; any status of 400 or more is an
//! error. A redirect is not followed.

use std::time::Duration;

use relay_core::http::{Method, Request};
use relay_core::Net;

pub const TRAFFIC: &str = "button_surface";
/// Shorter than the panel waits for its answer.
pub const TIMEOUT: Duration = Duration::from_secs(4);
const READ: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    /// The connection failed, timed out or sent something that is not HTTP.
    Unreachable,
    /// The server answered 400 or more.
    Refused,
}

/// POST `body` (JSON, or nothing) to `url`.
pub async fn post(net: &Net, url: &str, body: Vec<u8>, timeout: Duration) -> Result<(), Failed> {
    let request = Request::new(Method::POST, url, timeout, READ)
        .map_err(|_| Failed::Unreachable)?
        .truncate()
        .header("Content-Type", "application/json")
        .header("User-Agent", "Relay")
        .body(body);
    let reply = net.fetch(TRAFFIC, request).await.map_err(|_| Failed::Unreachable)?;
    if reply.status >= 400 {
        Err(Failed::Refused)
    } else {
        Ok(())
    }
}

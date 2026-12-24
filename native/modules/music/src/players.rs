//! The players as the helper last said they were. The admin page and every panel showing them ask here, so however many are
//! watching, the music computer is asked at most once in [`FRESH`].

use std::time::Duration;

use relay_core::caps::{HelpersCap, HELPERS};
use relay_core::Host;
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tokio::time::Instant;

pub(crate) const NO_HELPER: &str = "No Relay Helper with music control is connected. On the Mac that plays the music, run: relay-helper music on";
pub(crate) const FRESH: Duration = Duration::from_secs(2);

/// Why a call did not happen.
#[derive(Debug)]
pub(crate) enum Refused {
    NoHelper,
    /// The helper's own sentence.
    Said(String),
}

pub(crate) struct Players {
    pub(crate) host: Host,
    seen: Mutex<Option<(Instant, Value)>>,
}

impl Players {
    pub(crate) fn new(host: Host) -> Self {
        Self { host, seen: Mutex::new(None) }
    }

    /// The connected helper that controls players, by name.
    pub(crate) fn helper(&self) -> Option<String> {
        self.host.using::<HelpersCap>(HELPERS)?.0.find("music", "status")
    }

    async fn ask(&self, op: &str, args: Value) -> Result<Value, Refused> {
        let helpers = self.host.using::<HelpersCap>(HELPERS).filter(|h| h.0.find("music", op).is_some()).ok_or(Refused::NoHelper)?;
        helpers.0.call("music", op, args).await.map_err(|e| Refused::Said(e.0))
    }

    /// The `players` list of the helper's `status`.
    pub(crate) async fn status(&self) -> Result<Value, Refused> {
        let mut seen = self.seen.lock().await;
        if let Some((at, players)) = seen.as_ref() {
            if at.elapsed() < FRESH && self.helper().is_some() {
                return Ok(players.clone());
            }
        }
        let players = self.ask("status", json!({})).await?["players"].clone();
        *seen = Some((Instant::now(), players.clone()));
        Ok(players)
    }

    /// Run one op. Anything but a listing changes what is playing, so the next `status` asks again.
    pub(crate) async fn run(&self, op: &str, args: Value) -> Result<Value, Refused> {
        let done = self.ask(op, args).await;
        if op != "playlists" {
            *self.seen.lock().await = None;
        }
        done
    }
}

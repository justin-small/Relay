//! A press. `POST /api/panels/{id}/buttons/{button}` with `{"key": "<the panel's button key>"}` on the viewer port, like
//! everything a panel sends: no login and plain HTTP. What bounds a stranger on the LAN:
//!
//! * a panel may press only while the operator has switched buttons on for it;
//! * it must send the random key Relay gave it then;
//! * half a second between presses from one panel;
//! * it names one of the operator's buttons: the panel never sends or sees an address.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use relay_core::caps::{PanelsCap, PANELS};
use relay_core::Host;
use serde_json::{json, Value};
use subtle::ConstantTimeEq;

use crate::http::{self, Failed};
use crate::{settings, KEY};

pub const MIN_GAP: Duration = Duration::from_millis(500);
pub const BODY_MAX_BYTES: usize = 512;

/// What a panel is told when a press does not go through: a short code it words itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused(pub &'static str);

impl Refused {
    pub fn status(self) -> u16 {
        match self.0 {
            "not_allowed" | "bad_key" => 403,
            "unknown_button" => 404,
            "too_fast" => 429,
            _ => 502,
        }
    }
}

pub struct Presser {
    host: Host,
    timeout: Duration,
    last: Mutex<BTreeMap<String, Instant>>,
    last_error: Mutex<&'static str>,
}

impl Presser {
    pub fn new(host: Host, timeout: Duration) -> Arc<Self> {
        Arc::new(Self { host, timeout, last: Mutex::new(BTreeMap::new()), last_error: Mutex::new("") })
    }

    pub fn settings(&self) -> Value {
        settings::clean_stored(&self.host.settings(KEY).unwrap_or(Value::Null))
    }

    /// What the last call out came to: `""` when it went through.
    pub fn last_error(&self) -> &'static str {
        *self.last_error.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn panels(&self) -> Option<Arc<PanelsCap>> {
        self.host.using::<PanelsCap>(PANELS)
    }

    pub fn knows_panel(&self, id: &str) -> bool {
        self.panels().is_some_and(|p| p.0.known(id))
    }

    /// Call what `button` is set to. `panel` is the name the webhook is told.
    pub async fn send(&self, button: &str, panel: &str) -> Result<(), Refused> {
        let cfg = self.settings();
        let one = cfg["buttons"].as_array().into_iter().flatten().find(|b| b["id"] == button).ok_or(Refused("unknown_button"))?;
        let (url, body) = settings::target(&cfg, one, panel);
        let result = http::post(self.host.net(), &url, body, self.timeout).await;
        *self.last_error.lock().unwrap_or_else(PoisonError::into_inner) = match result {
            Ok(()) => "",
            Err(Failed::Unreachable) => "The last press got no answer.",
            Err(Failed::Moved) => "The address has moved; enter the new one.",
            Err(Failed::Refused) => "The last press was answered with an error.",
        };
        result.map_err(|e| Refused(if e == Failed::Unreachable { "unreachable" } else { "refused" }))
    }

    /// A panel's press. Nothing is logged until the key has been checked: anyone on the LAN can get that far.
    pub async fn press(&self, panel: &str, button: &str, body: &Value) -> Result<(), Refused> {
        let panels = self.panels().ok_or(Refused("not_allowed"))?;
        let want = panels.0.button_key(panel).ok_or(Refused("not_allowed"))?;
        if !body["key"].as_str().is_some_and(|k| bool::from(k.as_bytes().ct_eq(want.as_bytes()))) {
            return Err(Refused("bad_key"));
        }
        {
            let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
            let now = Instant::now();
            if last.get(panel).is_some_and(|t| now.duration_since(*t) < MIN_GAP) {
                return Err(Refused("too_fast"));
            }
            last.insert(panel.to_owned(), now);
        }
        let name = panels.0.display_name(panel);
        let result = self.send(button, &name).await;
        let code = result.map_or_else(|r| r.0, |()| "ok");
        // `button` is one of ours by here unless it was refused as unknown, and then it is not echoed.
        let shown = if code == "unknown_button" { "?" } else { button };
        tracing::info!("Panel {name}: button {shown} -> {code}");
        result
    }

    /// For the answer a panel reads.
    pub fn answer(result: Result<(), Refused>) -> (u16, Value) {
        match result {
            Ok(()) => (200, json!({"ok": true})),
            Err(r) => (r.status(), json!({"ok": false, "error": r.0})),
        }
    }
}

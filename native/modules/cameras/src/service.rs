//! What is running: one feed per camera that someone is watching.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use relay_core::caps::{SecretsCap, SECRETS};
use relay_core::Host;
use serde_json::{json, Value};

use crate::feed::{Feed, State};
use crate::settings::{self, Camera};
use crate::KEY;

/// Cameras watched at once; each is a connection and its bandwidth.
pub const MAX_LIVE: usize = 8;

pub struct Service {
    pub host: Host,
    feeds: Mutex<HashMap<String, Arc<Feed>>>,
    /// What is sent to each camera that exists, one at a time, so at most one entry a camera. The number counts moves.
    moves: Mutex<HashMap<String, Arc<tokio::sync::Mutex<u64>>>>,
    /// The module was switched off: nothing may connect.
    stopped: AtomicBool,
}

impl Service {
    pub fn new(host: Host) -> Self {
        Self { host, feeds: Mutex::default(), moves: Mutex::default(), stopped: AtomicBool::new(false) }
    }

    pub fn saved(&self) -> Value {
        self.host.settings(KEY).unwrap_or_default()
    }

    pub fn cameras(&self) -> Vec<Camera> {
        settings::cameras(&self.saved())
    }

    fn purpose(id: &str) -> String {
        format!("{KEY}:{id}")
    }

    /// A password sealed with this computer's key, for the settings file. `None` when it cannot be.
    pub fn seal(&self, id: &str, password: &str) -> Option<String> {
        if password.is_empty() {
            return Some(String::new());
        }
        self.host.using::<SecretsCap>(SECRETS)?.0.seal(password, &Self::purpose(id))
    }

    /// One camera's password, to sign a control request with.
    pub(crate) fn password_of(&self, id: &str) -> String {
        self.password(&self.saved(), id)
    }

    /// The camera's queue of commands, holding the count of moves so an older one's automatic stop knows it was replaced.
    pub(crate) fn lane(&self, id: &str) -> Arc<tokio::sync::Mutex<u64>> {
        Arc::clone(self.moves.lock().unwrap_or_else(PoisonError::into_inner).entry(id.to_owned()).or_default())
    }

    /// The module was switched on or off. Off ends every feed and lets none start.
    pub fn set_running(&self, running: bool) {
        self.stopped.store(!running, Ordering::SeqCst);
        if !running {
            self.drop_feeds(None);
        }
    }

    pub fn running(&self) -> bool {
        !self.stopped.load(Ordering::SeqCst)
    }

    /// Watched cameras that cannot be played just now.
    pub fn failing(&self) -> usize {
        self.feeds.lock().unwrap_or_else(PoisonError::into_inner).values().filter(|f| f.failing()).count()
    }

    fn password(&self, saved: &Value, id: &str) -> String {
        let secrets = self.host.using::<SecretsCap>(SECRETS);
        secrets.and_then(|c| c.0.unseal(&settings::password(saved, id), &Self::purpose(id))).unwrap_or_default()
    }

    /// The camera's running feed, or a new one. `None`: no such camera, too many are live, or the module is off.
    pub fn feed(&self, id: &str) -> Option<Arc<Feed>> {
        let saved = self.saved();
        let camera = settings::cameras(&saved).into_iter().find(|c| c.id == id)?;
        let mut feeds = self.feeds.lock().unwrap_or_else(PoisonError::into_inner);
        // Read under the lock, so `set_running(false)` cannot miss a feed started beside it.
        if !self.running() {
            return None;
        }
        // A failed feed is kept a while, for health to report.
        feeds.retain(|_, f| !f.ended() || f.failing());
        if let Some(f) = feeds.get(id).filter(|f| !f.ended()) {
            return Some(Arc::clone(f));
        }
        if feeds.values().filter(|f| !f.ended()).count() >= MAX_LIVE {
            return None;
        }
        let again = feeds.get(id).is_some_and(|f| f.failing());
        let feed = Feed::start_again(self.host.net().clone(), camera, self.password(&saved, id), again);
        feeds.insert(id.to_owned(), Arc::clone(&feed));
        Some(feed)
    }

    /// Forget one camera's feed (it changed), or all of them: browsers see the stream end.
    pub fn drop_feeds(&self, id: Option<&str>) {
        let mut feeds = self.feeds.lock().unwrap_or_else(PoisonError::into_inner);
        feeds.retain(|key, feed| {
            let gone = id.is_none_or(|id| id == key);
            if gone {
                feed.stop();
            }
            !gone
        });
    }

    /// The cameras for the admin page: never a password.
    pub fn snapshot(&self) -> Value {
        let saved = self.saved();
        let feeds = self.feeds.lock().unwrap_or_else(PoisonError::into_inner);
        let cameras: Vec<Value> = settings::cameras(&saved)
            .into_iter()
            .map(|c| {
                let (state, detail) = match feeds.get(&c.id).map(|f| f.state.borrow().clone()) {
                    None => ("idle", String::new()),
                    Some(State::Connecting) => ("connecting", String::new()),
                    Some(State::Playing(i)) => ("playing", format!("{}x{} H.264", i.width, i.height)),
                    Some(State::Failed(why)) => ("failed", why.to_owned()),
                };
                let mut out = settings::entry(&c);
                out["has_password"] = json!(!settings::password(&saved, &c.id).is_empty());
                // Whether it has a link, never the link itself: everyone who may view the cameras reads this.
                out["shared"] = json!(settings::share(&saved, &c.id).is_some());
                out["state"] = json!(state);
                out["detail"] = json!(detail);
                out
            })
            .collect();
        let share_port = saved["share_port"].as_i64().unwrap_or_else(|| i64::from(settings::SHARE_PORT));
        json!({"cameras": cameras, "share_port": share_port, "problem": self.host.net().problem(crate::forward::TRAFFIC)})
    }
}

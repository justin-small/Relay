//! The shared tally state (`app/tally.py`, #242): which cameras are on program and which on preview.
//!
//! Modules that read a video switcher (ATEM, OBS, Tally Arbiter) publish into this one place under their own id and clear it when they stop; the tally
//! screens read only this, whichever module filled it, so core never names a switcher. Two sources may publish at once: a camera is on program or preview
//! when any source says so, and the first source (by id) to name a number names it. The state goes to the viewer port with no login, so it carries camera
//! names and on-air flags only.
//!
//! A camera may carry `"channel"`, the ref of a core video channel; the name shown is then that channel's, so every page calls the camera the same thing.
//! This crate holds no channels: the server reads their names and hands them over with [`Tally::set_names`].

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use relay_core::caps::channel_id;
use relay_core::fanout::{Fanout, Framed};
use serde_json::{json, Value};
use tokio::sync::watch;

pub const STREAM: &str = "tally";
pub const MAX_CAMERAS: usize = 64;
pub const NAME_MAX: usize = 24;
/// The state is sent again this often when nothing changed, so a screen's silence timer never fires (seconds).
pub const TICK_S: f64 = 5.0;

/// `[a-z][a-z0-9_]{0,31}`, the whole text.
pub fn valid_source(source: &str) -> bool {
    let b = source.as_bytes();
    (1..=32).contains(&b.len()) && b[0].is_ascii_lowercase() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn name(value: &Value, n: i64) -> String {
    let text: String = value.as_str().map_or_default(|s| s.split(py_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ").chars().take(NAME_MAX).collect());
    if text.is_empty() {
        format!("Camera {n}")
    } else {
        text
    }
}

/// One camera from a module, or `None` when it is not usable.
pub fn clean_camera(raw: &Value) -> Option<Value> {
    let n = raw.get("n")?.as_i64().filter(|n| (1..=999).contains(n))?;
    let mut cam = json!({"n": n, "name": name(&raw["name"], n), "program": raw["program"] == json!(true), "preview": raw["preview"] == json!(true)});
    if let Some(link) = raw["channel"].as_str().filter(|l| channel_id(l).is_some()) {
        cam["channel"] = json!(link);
    }
    Some(cam)
}

#[derive(Default)]
struct Inner {
    sources: BTreeMap<String, Vec<Value>>,
    version: u64,
    /// `{channel ref: name shown}`, as last handed over.
    names: HashMap<String, String>,
}

#[derive(Default)]
pub struct Tally {
    state: Mutex<Inner>,
    /// Told the version after each change, so feeds wait instead of asking.
    changed: watch::Sender<u64>,
    /// The open screens' feeds: one producer for the whole state (`None`) and one per camera asked for.
    pub feeds: Arc<Fanout<Option<i64>, Framed>>,
}

impl Tally {
    pub fn new() -> Self {
        Self::default()
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bump(&self, inner: &mut Inner) {
        inner.version += 1;
        self.changed.send_replace(inner.version);
    }

    /// Hears of every change to what [`Tally::version`] counts.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    /// Replace everything `source` knows. Ignored for an id that is not a module id.
    pub fn publish(&self, source: &str, cameras: &[Value]) {
        if !valid_source(source) {
            return;
        }
        let mut cleaned: BTreeMap<i64, Value> = BTreeMap::new();
        for cam in cameras.iter().filter_map(clean_camera) {
            let n = cam["n"].as_i64().unwrap_or(0);
            if !cleaned.contains_key(&n) && cleaned.len() < MAX_CAMERAS {
                cleaned.insert(n, cam);
            }
        }
        let new: Vec<Value> = cleaned.into_values().collect();
        let mut inner = self.inner();
        if inner.sources.get(source) != Some(&new) {
            inner.sources.insert(source.to_owned(), new);
            self.bump(&mut inner);
        }
    }

    pub fn clear(&self, source: &str) {
        let mut inner = self.inner();
        if inner.sources.remove(source).is_some() {
            self.bump(&mut inner);
        }
    }

    pub fn reset(&self) {
        let mut inner = self.inner();
        inner.sources.clear();
        self.bump(&mut inner);
    }

    /// Whether any camera points at a channel, so the channel names are worth reading.
    pub fn linked(&self) -> bool {
        self.inner().sources.values().flatten().any(|c| c.get("channel").is_some())
    }

    /// The names of the channels cameras may point at: `{channel ref: name shown}`, a merged-away ref included.
    pub fn set_names(&self, names: HashMap<String, String>) {
        let mut inner = self.inner();
        if inner.names != names {
            inner.names = names;
            self.bump(&mut inner);
        }
    }

    /// Every source's cameras together: `[{"n", "name", "program", "preview", "channel"?}]`, by number, at most 64. A camera whose channel is
    /// known shows the channel's name.
    pub fn cameras(&self) -> Vec<Value> {
        let inner = self.inner();
        let mut merged: BTreeMap<i64, Value> = BTreeMap::new();
        for cams in inner.sources.values() {
            for cam in cams {
                let n = cam["n"].as_i64().unwrap_or(0);
                match merged.get_mut(&n) {
                    None => {
                        merged.insert(n, cam.clone());
                    }
                    Some(have) => {
                        for k in ["program", "preview"] {
                            if cam[k] == json!(true) {
                                have[k] = json!(true);
                            }
                        }
                        if have.get("channel").is_none() {
                            if let Some(link) = cam.get("channel") {
                                have["channel"] = link.clone();
                            }
                        }
                    }
                }
            }
        }
        let mut out: Vec<Value> = merged.into_values().take(MAX_CAMERAS).collect();
        for cam in &mut out {
            let shown = cam["channel"].as_str().and_then(|l| inner.names.get(l)).filter(|s| !s.is_empty());
            if let Some(shown) = shown.map(|s| s.chars().take(NAME_MAX).collect::<String>()) {
                cam["name"] = json!(shown);
            }
        }
        out
    }

    /// The message the stream carries. `server_time` is epoch seconds.
    pub fn payload(&self, server_time: f64) -> Value {
        let cams = self.cameras();
        let numbers = |keep: &dyn Fn(&Value) -> bool| -> Vec<Value> { cams.iter().filter(|c| keep(c)).map(|c| c["n"].clone()).collect() };
        json!({
            "type": "tally",
            "live": numbers(&|c| c["program"] == json!(true)),
            "next": numbers(&|c| c["preview"] == json!(true) && c["program"] != json!(true)),
            "active": !self.inner().sources.is_empty(),
            "cameras": cams,
            "server_time": server_time,
        })
    }

    /// Changes whenever what a screen would see changes.
    pub fn version(&self) -> u64 {
        self.inner().version
    }
}

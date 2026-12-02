//! The shared tally state (`app/tally.py`, #242): which cameras are on program and which on preview.
//!
//! Modules that read a video switcher (ATEM, OBS, Tally Arbiter) publish into this one place under their own id and clear it when they stop; the tally
//! screens read only this, whichever module filled it, so core never names a switcher. Two sources may publish at once: a camera is on program or preview
//! when any source says so, and the first source (by id) to name a number names it. The state goes to the viewer port with no login, so it carries camera
//! names and on-air flags only.
//!
//! Not ported: a camera's `channel` link (the name taken from a core video channel), because Rust core holds no channels yet; a camera keeps the name its
//! source gave it.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use serde_json::{json, Value};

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
    let text: String = value.as_str().map(|s| s.split(py_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ").chars().take(NAME_MAX).collect()).unwrap_or_default();
    if text.is_empty() {
        format!("Camera {n}")
    } else {
        text
    }
}

/// One camera from a module, or `None` when it is not usable.
pub fn clean_camera(raw: &Value) -> Option<Value> {
    let n = raw.get("n")?.as_i64().filter(|n| (1..=999).contains(n))?;
    Some(json!({"n": n, "name": name(&raw["name"], n), "program": raw["program"] == json!(true), "preview": raw["preview"] == json!(true)}))
}

#[derive(Default)]
struct Inner {
    sources: BTreeMap<String, Vec<Value>>,
    version: u64,
}

#[derive(Default)]
pub struct Tally(Mutex<Inner>);

impl Tally {
    pub fn new() -> Self {
        Self::default()
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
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
            inner.version += 1;
        }
    }

    pub fn clear(&self, source: &str) {
        let mut inner = self.inner();
        if inner.sources.remove(source).is_some() {
            inner.version += 1;
        }
    }

    pub fn reset(&self) {
        let mut inner = self.inner();
        inner.sources.clear();
        inner.version += 1;
    }

    /// Every source's cameras together: `[{"n", "name", "program", "preview"}]`, by number, at most 64.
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
                    }
                }
            }
        }
        merged.into_values().take(MAX_CAMERAS).collect()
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

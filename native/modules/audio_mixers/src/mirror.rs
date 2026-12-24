//! What one desk is doing, as Relay last heard it: the mirror every driver writes and every view reads (`mirror.py`).
//!
//! A value Relay has not heard is `None` ("unknown"), never a guess: an Allen & Heath desk says a mute only when it changes, so until then the mute is
//! unknown, not "on". Each change is reported to the `on_change(what, key)` listener with `what` one of `"name"`, `"colour"`, `"mute"`, `"level"`,
//! `"scene"`, `"send"`, `"meter"`, `"link"`, so the service can push it to pages, tell core about new names and let the watchdog look.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{json, Value};

use crate::models::{clamp_db, default_name, strips, wall, Model};

pub type OnChange = Arc<dyn Fn(&str, &str) + Send + Sync>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Strip {
    pub key: String,
    pub name: Option<String>,
    pub colour: Option<String>,
    pub muted: Option<bool>,
    pub db: Option<f64>,
    /// dBFS; only heard from a desk whose model has `meters`.
    pub meter: Option<f64>,
    /// Mix n: (on, dB).
    pub sends: BTreeMap<u32, (Option<bool>, Option<f64>)>,
}

impl Strip {
    pub fn new(key: &str) -> Self {
        Self { key: key.to_owned(), ..Self::default() }
    }

    pub fn shown(&self) -> String {
        self.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| default_name(&self.key))
    }

    pub fn public(&self) -> Value {
        json!({"key": self.key, "name": self.name, "shown": self.shown(), "colour": self.colour, "muted": self.muted, "db": self.db, "meter": self.meter})
    }
}

#[derive(Debug, Default)]
pub struct State {
    pub connected: bool,
    pub heard_at: f64,
    pub scene: Option<i64>,
    pub scene_names: BTreeMap<i64, String>,
    pub strips: Vec<Strip>,
    pub index: BTreeMap<String, usize>,
    pub product: String,
}

impl State {
    pub fn strip(&self, key: &str) -> Option<&Strip> {
        self.index.get(key).map(|i| &self.strips[*i])
    }

    fn strip_mut(&mut self, key: &str) -> Option<&mut Strip> {
        let i = *self.index.get(key)?;
        Some(&mut self.strips[i])
    }

    pub fn scene_name(&self) -> String {
        self.scene.and_then(|s| self.scene_names.get(&s)).cloned().unwrap_or_default()
    }

    /// Whether this show has no such strip: an Avantis answers a name ask for every strip it has and says nothing for the rest. Mute groups have no
    /// names to ask, and until the desk has answered for something, nothing is known to be missing.
    pub fn absent(&self, model: &Model, s: &Strip) -> bool {
        model.id == "avantis" && s.name.is_none() && !s.key.starts_with("mgrp") && self.strips.iter().any(|o| o.name.is_some())
    }
}

/// What a driver tells the mirror about one strip; a `None` field is left as it was.
#[derive(Clone, Debug, Default)]
pub struct Heard<'a> {
    pub name: Option<&'a str>,
    pub colour: Option<&'a str>,
    pub muted: Option<bool>,
    pub db: Option<f64>,
}

pub struct Mirror {
    pub model: &'static Model,
    state: Mutex<State>,
    on_change: Mutex<Option<OnChange>>,
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

impl Mirror {
    pub fn new(model: &'static Model) -> Arc<Self> {
        let mut st = State::default();
        for (i, k) in strips(model).into_iter().enumerate() {
            st.strips.push(Strip::new(&k));
            st.index.insert(k, i);
        }
        Arc::new(Self { model, state: Mutex::new(st), on_change: Mutex::new(None) })
    }

    pub fn on_change(&self, f: OnChange) {
        *self.on_change.lock().unwrap_or_else(PoisonError::into_inner) = Some(f);
    }

    /// Read the state. Do not hold it across an `await`.
    pub fn read(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tell(&self, events: &[(&'static str, String)]) {
        let f = self.on_change.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(f) = f {
            for (what, key) in events {
                f(what, key);
            }
        }
    }

    pub fn connected(&self) -> bool {
        self.read().connected
    }

    pub fn heard_at(&self) -> f64 {
        self.read().heard_at
    }

    pub fn scene(&self) -> Option<i64> {
        self.read().scene
    }

    pub fn scene_name(&self) -> String {
        self.read().scene_name()
    }

    /// The scenes the desk has named, and the current one.
    pub fn scene_numbers(&self) -> Vec<i64> {
        let st = self.read();
        let mut out: Vec<i64> = st.scene_names.keys().copied().chain(st.scene).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    pub fn product(&self) -> String {
        self.read().product.clone()
    }

    pub fn set_product(&self, name: &str) {
        self.read().product = cut(name, 40);
    }

    pub fn strip(&self, key: &str) -> Option<Strip> {
        self.read().strip(key).cloned()
    }

    pub fn heard(&self) {
        self.read().heard_at = wall();
    }

    pub fn link(&self, up: bool) {
        {
            let mut st = self.read();
            if up == st.connected {
                return;
            }
            st.connected = up;
            if !up {
                // What the desk said before may have changed while Relay could not hear it.
                // Names and colours stay: every desk that has them is asked again. A mute or fader that is not is unknown, not as it was.
                st.scene = None;
                for s in &mut st.strips {
                    s.meter = None;
                    s.muted = None;
                    s.db = None;
                    s.sends.clear();
                }
            }
        }
        self.tell(&[("link", String::new())]);
    }

    pub fn set(&self, key: &str, h: &Heard) {
        let mut events = Vec::new();
        {
            let mut st = self.read();
            if st.strip_mut(key).is_none() {
                return;
            }
            st.heard_at = wall();
            let Some(s) = st.strip_mut(key) else { return };
            if let Some(n) = h.name.filter(|n| s.name.as_deref() != Some(*n)) {
                s.name = Some(n.to_owned());
                events.push(("name", key.to_owned()));
            }
            if let Some(c) = h.colour.filter(|c| s.colour.as_deref() != Some(*c)) {
                s.colour = Some(c.to_owned());
                events.push(("colour", key.to_owned()));
            }
            if let Some(m) = h.muted.filter(|m| s.muted != Some(*m)) {
                s.muted = Some(m);
                events.push(("mute", key.to_owned()));
            }
            if let Some(v) = h.db.and_then(clamp_db).filter(|v| s.db != Some(*v)) {
                s.db = Some(v);
                events.push(("level", key.to_owned()));
            }
        }
        self.tell(&events);
    }

    pub fn set_name(&self, key: &str, name: &str) {
        self.set(key, &Heard { name: Some(name), ..Heard::default() });
    }

    pub fn set_muted(&self, key: &str, muted: bool) {
        self.set(key, &Heard { muted: Some(muted), ..Heard::default() });
    }

    pub fn set_db(&self, key: &str, db: f64) {
        self.set(key, &Heard { db: Some(db), ..Heard::default() });
    }

    pub fn set_colour(&self, key: &str, colour: &str) {
        self.set(key, &Heard { colour: Some(colour), ..Heard::default() });
    }

    pub fn set_send(&self, key: &str, mix: u32, on: Option<bool>, db: Option<f64>) {
        let changed = {
            let mut st = self.read();
            let count = self.model.count("mix");
            if st.strip_mut(key).is_none() || !(1..=count).contains(&mix) {
                return;
            }
            st.heard_at = wall();
            let Some(s) = st.strip_mut(key) else { return };
            let (old_on, old_db) = s.sends.get(&mix).copied().unwrap_or((None, None));
            let new = (on.or(old_on), db.map_or(old_db, clamp_db));
            let changed = new != (old_on, old_db);
            if changed {
                s.sends.insert(mix, new);
            }
            changed
        };
        if changed {
            self.tell(&[("send", key.to_owned())]);
        }
    }

    pub fn set_meter(&self, key: &str, dbfs: Option<f64>) {
        self.set_meters([(key, dbfs)]);
    }

    /// Several meters under one lock, for a packet that carries them all. A desk that is not connected keeps none: a WING's come over a connection of
    /// their own, which may outlast the desk's by a moment.
    pub fn set_meters<'a>(&self, meters: impl IntoIterator<Item = (&'a str, Option<f64>)>) {
        let mut st = self.read();
        if !st.connected {
            return;
        }
        for (key, dbfs) in meters {
            if let Some(s) = st.strip_mut(key) {
                s.meter = dbfs.map(|v| crate::models::round_to(v.clamp(-90.0, 20.0), 1));
            }
        }
    }

    pub fn set_scene(&self, number: Option<i64>, name: Option<&str>) {
        let changed = {
            let mut st = self.read();
            st.heard_at = wall();
            if let Some(n) = name.filter(|n| !n.is_empty()) {
                st.scene_names.insert(number.unwrap_or(0), n.to_owned());
            }
            let changed = number.is_some() && number != st.scene;
            if changed {
                st.scene = number;
            }
            changed
        };
        if changed {
            self.tell(&[("scene", String::new())]);
        }
    }

    pub fn name_scene(&self, number: i64, name: &str) {
        let changed = {
            let mut st = self.read();
            let new = cut(name, 64);
            let changed = !name.is_empty() && st.scene_names.get(&number) != Some(&new);
            if changed {
                st.scene_names.insert(number, new);
            }
            changed
        };
        if changed {
            self.tell(&[("scene", String::new())]);
        }
    }

    pub fn set_scenes(&self, names: &[String]) {
        let new: BTreeMap<i64, String> = names.iter().enumerate().filter(|(_, s)| !s.is_empty()).map(|(i, s)| (i as i64 + 1, cut(s, 64))).collect();
        let changed = {
            let mut st = self.read();
            let changed = new != st.scene_names;
            if changed {
                st.scene_names = new;
            }
            changed
        };
        if changed {
            self.tell(&[("scene", String::new())]);
        }
    }

    /// The desk said something about the last change that the pages should show.
    pub fn noticed(&self) {
        self.tell(&[("notice", String::new())]);
    }

    pub fn meters_read(&self) {
        self.tell(&[("meter", String::new())]);
    }

    pub fn public(&self) -> Value {
        let st = self.read();
        let strips: Vec<Value> = st
            .strips
            .iter()
            .map(|s| {
                let mut o = s.public();
                o["absent"] = json!(st.absent(self.model, s));
                o
            })
            .collect();
        json!({"connected": st.connected, "heard_at": st.heard_at, "product": st.product, "scene": st.scene, "scene_name": st.scene_name(), "strips": strips})
    }
}

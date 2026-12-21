//! Settings, cue pages and the open programs for the lighting module (`service.py`, #377).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures_util::future::join_all;
use relay_core::text::same_name;
use relay_core::Host;
use serde_json::{json, Value};
use subtle::ConstantTimeEq;

use crate::backend::{self, Backend, BackendError, Cue, Program, Timing};
use crate::settings::{clean_settings, cue_ref, public, runtime_programs};
use crate::KEY;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A page and a cue on it, as the settings hold them.
pub type Found = (Value, Value);

pub struct Service {
    host: Host,
    timing: Timing,
    /// Program id to its open backend.
    backends: Mutex<HashMap<String, Arc<dyn Backend>>>,
    /// Program id to the last thing it could not do, in the order they happened.
    errors: Mutex<Vec<(String, String)>>,
    running: Mutex<bool>,
    /// Held across a start, stop or restart, so one closes what it opened before the next opens.
    life: tokio::sync::Mutex<()>,
}

impl Service {
    pub fn new(host: Host, timing: Timing) -> Arc<Self> {
        Arc::new(Self { host, timing, backends: Mutex::default(), errors: Mutex::default(), running: Mutex::new(false), life: tokio::sync::Mutex::default() })
    }

    fn raw(&self) -> Value {
        self.host.settings(KEY).unwrap_or_else(|| json!({}))
    }

    pub fn settings(&self) -> Value {
        clean_settings(&self.raw())
    }

    /// The programs as backends are opened with them: passwords included.
    pub fn programs(&self) -> Vec<Value> {
        runtime_programs(&self.raw())
    }

    pub fn is_open(&self, program_id: &str) -> bool {
        lock(&self.backends).contains_key(program_id)
    }

    pub fn any_open(&self) -> bool {
        !lock(&self.backends).is_empty()
    }

    pub fn backend(&self, program_id: &str) -> Option<Arc<dyn Backend>> {
        lock(&self.backends).get(program_id).cloned()
    }

    fn set_error(&self, id: &str, text: &str) {
        let mut e = lock(&self.errors);
        match e.iter_mut().find(|(k, _)| k == id) {
            Some(slot) => text.clone_into(&mut slot.1),
            None => e.push((id.to_owned(), text.to_owned())),
        }
    }

    /// Keep what is already said: the first complaint stands until the programs are opened again.
    fn set_error_once(&self, id: &str, text: &str) {
        if self.error_of(id).is_empty() {
            self.set_error(id, text);
        }
    }

    pub fn error_of(&self, id: &str) -> String {
        lock(&self.errors).iter().find(|(k, _)| k == id).map_or_default(|(_, v)| v.clone())
    }

    /// The first program's complaint, or none.
    pub fn error(&self) -> String {
        lock(&self.errors).iter().find(|(_, v)| !v.is_empty()).map_or_default(|(_, v)| v.clone())
    }

    // ------------------------------------------------------------------------------------------------------------------ life cycle
    pub async fn start(&self) {
        let _life = self.life.lock().await;
        self.close().await;
        *lock(&self.running) = true;
        self.open();
    }

    pub async fn stop(&self) {
        let _life = self.life.lock().await;
        *lock(&self.running) = false;
        self.close().await;
    }

    pub async fn restart(&self) {
        let _life = self.life.lock().await;
        self.close().await;
        self.open();
    }

    fn open(&self) {
        lock(&self.errors).clear();
        if !*lock(&self.running) {
            return;
        }
        for prog in self.programs() {
            let Some(kind) = prog["backend"].as_str().and_then(backend::kind) else { continue };
            let id = prog["id"].as_str().unwrap_or("").to_owned();
            lock(&self.backends).insert(id, (kind.open)(Program::from_value(&prog), self.host.net().clone(), self.timing.clone()));
        }
    }

    pub async fn close(&self) {
        let open: Vec<Arc<dyn Backend>> = lock(&self.backends).drain().map(|(_, b)| b).collect();
        for b in open {
            b.close().await;
        }
    }

    // ------------------------------------------------------------------------------------------------------------------ programs and cues
    /// (program id, the program's own cue id) for a Relay cue id: a `<program>:<cue>` whose prefix is a program goes to that program, anything else to the
    /// first.
    pub fn resolve(&self, cue_ref_id: &str) -> (String, String) {
        let programs = self.programs();
        if let Some((head, rest)) = cue_ref_id.split_once(':') {
            if programs.iter().skip(1).any(|p| p["id"] == json!(head)) {
                return (head.to_owned(), rest.to_owned());
            }
        }
        (programs.first().and_then(|p| p["id"].as_str()).unwrap_or("").to_owned(), cue_ref_id.to_owned())
    }

    /// The page whose screen key is `key`, else `None`. The key is checked in constant time, and only while the page's screen is switched on.
    pub fn screen_page(&self, page_id: &str, key: &str) -> Option<Value> {
        let settings = self.settings();
        let page = settings["pages"].as_array()?.iter().find(|p| p["id"] == json!(page_id))?;
        let saved = page["key"].as_str().unwrap_or("");
        let ok = page["key_on"] == json!(true) && !saved.is_empty() && bool::from(saved.as_bytes().ct_eq(key.as_bytes()));
        ok.then(|| page.clone())
    }

    /// The page and cue for the first page holding `cue_id`: only these may be fired from a screen or panel.
    pub fn page_cue(&self, cue_id: &str) -> Option<Found> {
        let settings = self.settings();
        settings["pages"].as_array()?.iter().find_map(|p| p["cues"].as_array()?.iter().find(|c| c["id"] == json!(cue_id)).map(|c| (p.clone(), c.clone())))
    }

    /// The page and cue for the first cue called `name` (any case, spaces squeezed) on any page, in page order.
    pub fn page_cue_named(&self, name: &str) -> Option<Found> {
        let settings = self.settings();
        settings["pages"].as_array()?.iter().find_map(|p| p["cues"].as_array()?.iter().find(|c| same_name(c["name"].as_str().unwrap_or(""), name)).map(|c| (p.clone(), c.clone())))
    }

    /// Relay cue id and cue, from every program that lists its cues.
    pub async fn listed(&self) -> Vec<(String, Cue)> {
        let programs = self.programs();
        let asked = programs.iter().enumerate().filter_map(|(index, prog)| {
            let id = prog["id"].as_str().unwrap_or("");
            let b = self.backend(id).filter(|b| b.caps().list)?;
            Some(async move { (index, id, b.list_cues().await) })
        });
        let mut out = Vec::new();
        for (index, id, got) in join_all(asked).await {
            match got {
                Ok(cues) => out.extend(cues.into_iter().map(|c| (cue_ref(id, &c.id, index == 0), c))),
                Err(e) => self.set_error(id, &e.0),
            }
        }
        out
    }

    /// (label for the audit trail, cue id) when `cue_id` may be fired, else `None`.
    pub async fn find(&self, cue_id: &str, page_only: bool) -> Option<(String, String)> {
        if let Some((p, c)) = self.page_cue(cue_id) {
            return Some((format!("{}, {}", p["name"].as_str().unwrap_or(""), c["name"].as_str().unwrap_or("")), cue_id.to_owned()));
        }
        if page_only {
            return None;
        }
        self.listed().await.into_iter().find(|(r, _)| r == cue_id).map(|(_, c)| (c.name, cue_id.to_owned()))
    }

    /// One try, never repeated: a dropped connection may already have done it. `cue_id` is Relay's id for the cue (see `resolve`).
    pub async fn act(&self, verb: &str, cue_id: &str, level: Option<i64>) -> Result<(), BackendError> {
        let (pid, own) = self.resolve(cue_id);
        let Some(b) = self.backend(&pid) else { return Err(BackendError::new("No lighting program is connected.")) };
        match verb {
            "press" => b.press(&own).await,
            "release" => b.release(&own).await,
            _ => b.set_level(&own, level.unwrap_or(0)).await,
        }
    }

    /// Relay cue id to is-it-on, from every program that reports state; a program that does not answer is left out.
    pub async fn states(&self) -> BTreeMap<String, bool> {
        let programs = self.programs();
        let asked = programs.iter().enumerate().filter_map(|(index, prog)| {
            let id = prog["id"].as_str().unwrap_or("");
            let b = self.backend(id).filter(|b| b.caps().state)?;
            Some(async move { (index, id, b.state().await) })
        });
        let mut out = BTreeMap::new();
        for (index, id, got) in join_all(asked).await {
            match got {
                Ok(lit) => out.extend(lit.into_iter().map(|(k, v)| (cue_ref(id, &k, index == 0), v))),
                Err(_) => self.set_error_once(id, "The lighting program did not report its state."),
            }
        }
        out
    }

    /// What each program last reported, without asking: for a board, which reads a page's state synchronously.
    pub fn cached_states(&self) -> BTreeMap<String, bool> {
        let mut out = BTreeMap::new();
        for (index, prog) in self.programs().iter().enumerate() {
            let id = prog["id"].as_str().unwrap_or("");
            if let Some(lit) = self.backend(id).and_then(|b| b.cached_state()) {
                out.extend(lit.into_iter().map(|(k, v)| (cue_ref(id, &k, index == 0), v)));
            }
        }
        out
    }

    pub async fn snapshot(&self) -> Value {
        let mut out = public(&self.raw());
        let programs = self.programs();
        let kinds: Vec<Value> = backend::kinds().into_iter().map(|k| json!({"id": k.id, "label": if k.label.is_empty() { k.id } else { k.label }, "about": k.about, "fields": k.fields, "default_port": k.default_port})).collect();
        let (mut can_list, mut can_state, mut can_level) = (false, false, false);
        let mut leveled = Vec::new();
        for (index, prog) in programs.iter().enumerate() {
            let id = prog["id"].as_str().unwrap_or("");
            let b = self.backend(id);
            if let Some(row) = out["programs"].as_array_mut().and_then(|rows| rows.iter_mut().find(|r| r["id"] == json!(id))) {
                row["active"] = json!(b.is_some());
                row["can_report_state"] = json!(b.as_ref().is_some_and(|b| b.caps().state));
            }
            let Some(b) = b else { continue };
            let caps = b.caps();
            (can_list, can_state, can_level) = (can_list || caps.list, can_state || caps.state, can_level || caps.level);
            if caps.level {
                leveled.push(async move { (index, id, b.levels().await) });
            }
        }
        // All three at once: a program's own reads are shared (see `Flight`), and one that is off holds up none of the others.
        let (read, listed, state) = tokio::join!(join_all(leveled), self.listed(), self.states());
        let mut levels = serde_json::Map::new();
        for (index, id, got) in read {
            match got {
                Ok(l) => levels.extend(l.into_iter().map(|(k, v)| (cue_ref(id, &k, index == 0), json!(v)))),
                Err(_) => self.set_error_once(id, "The lighting program did not report its levels."),
            }
        }
        let cues: Vec<Value> = listed.into_iter().map(|(r, c)| {
            let program = self.resolve(&r).0;
            json!({"id": r, "name": c.name, "kind": c.kind, "program": program})
        }).collect();
        let state: serde_json::Map<String, Value> = state.into_iter().map(|(k, v)| (k, json!(v))).collect();
        for prog in out["programs"].as_array_mut().into_iter().flatten() {
            let e = self.error_of(prog["id"].as_str().unwrap_or(""));
            prog["error"] = json!(e);
        }
        let any = self.any_open();
        if let Some(o) = out.as_object_mut() {
            o.insert("backends".into(), json!(kinds));
            o.insert("active".into(), json!(any));
            o.insert("can_list".into(), json!(can_list));
            o.insert("can_report_state".into(), json!(can_state));
            o.insert("can_set_level".into(), json!(can_level));
            o.insert("cues".into(), json!(cues));
            o.insert("state".into(), Value::Object(state));
            o.insert("levels".into(), Value::Object(levels));
            o.insert("error".into(), json!(self.error()));
        }
        out
    }
}

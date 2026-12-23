//! Settings, cue pages and the open programs for the lighting module (`service.py`, #377).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::future::join_all;
use relay_core::text::same_name;
use relay_core::Host;
use serde_json::{json, Value};
use subtle::ConstantTimeEq;
use tokio::task::JoinHandle;

use crate::backend::{self, Backend, BackendError, Cue, Program, Timing};
use crate::settings::{bare_of, clean_settings, cue_ref, public, route, runtime_programs};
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
    /// Shared with the probes.
    seen: Arc<Seen>,
    /// One per open program that answers, asking it until it is closed.
    probes: Mutex<Vec<JoinHandle<()>>>,
    running: Mutex<bool>,
    /// Held across a start, stop or restart, so one closes what it opened before the next opens.
    life: tokio::sync::Mutex<()>,
}

/// What each program has said for itself since it was opened.
#[derive(Default)]
struct Seen {
    /// Program id to the last thing it could not do, in the order they happened.
    errors: Mutex<Vec<(String, String)>>,
    /// Programs that have answered, and have not since failed to.
    reached: Mutex<HashSet<String>>,
}

impl Seen {
    fn set_error(&self, id: &str, text: &str) {
        let mut e = lock(&self.errors);
        match e.iter_mut().find(|(k, _)| k == id) {
            Some(slot) => text.clone_into(&mut slot.1),
            None => e.push((id.to_owned(), text.to_owned())),
        }
    }

    /// It answered: what it could not do before is over.
    fn answered(&self, id: &str) {
        lock(&self.reached).insert(id.to_owned());
        self.set_error(id, "");
    }

    fn unanswered(&self, id: &str, why: &str) {
        lock(&self.reached).remove(id);
        self.set_error(id, why);
    }
}

/// Ask a program for its cues at once and then every `every`, so health does not wait for someone to open a page.
async fn probe(backend: Arc<dyn Backend>, seen: Arc<Seen>, id: String, every: Duration) {
    loop {
        match backend.list_cues().await {
            Ok(_) => seen.answered(&id),
            Err(e) => seen.unanswered(&id, &e.0),
        }
        tokio::time::sleep(every).await;
    }
}

impl Service {
    pub fn new(host: Host, timing: Timing) -> Arc<Self> {
        Arc::new(Self { host, timing, backends: Mutex::default(), seen: Arc::default(), probes: Mutex::default(), running: Mutex::new(false), life: tokio::sync::Mutex::default() })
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

    /// Keep what is already said: the first complaint stands until the program answers or is opened again.
    fn set_error_once(&self, id: &str, text: &str) {
        if self.error_of(id).is_empty() {
            self.seen.set_error(id, text);
        }
    }

    /// A connection test's answer: what failed stands as the program's complaint, and a success takes it back.
    pub fn tested(&self, id: &str, result: &Value) {
        if result["ok"] == json!(true) {
            self.seen.answered(id);
        } else {
            self.seen.unanswered(id, result["detail"].as_str().unwrap_or(""));
        }
    }

    pub fn error_of(&self, id: &str) -> String {
        lock(&self.seen.errors).iter().find(|(k, _)| k == id).map_or_default(|(_, v)| v.clone())
    }

    /// The first program's complaint, or none.
    pub fn error(&self) -> String {
        lock(&self.seen.errors).iter().find(|(_, v)| !v.is_empty()).map_or_default(|(_, v)| v.clone())
    }

    /// Whether the program can be asked anything at all: Lightkey and Vista are only told things.
    pub fn answers(&self, program_id: &str) -> bool {
        self.backend(program_id).is_some_and(|b| b.caps().list)
    }

    pub fn reached(&self, program_id: &str) -> bool {
        lock(&self.seen.reached).contains(program_id)
    }

    // ------------------------------------------------------------------------------------------------------------------ life cycle
    pub async fn start(self: &Arc<Self>) {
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

    pub async fn restart(self: &Arc<Self>) {
        let _life = self.life.lock().await;
        self.close().await;
        self.open();
    }

    fn open(&self) {
        lock(&self.seen.errors).clear();
        lock(&self.seen.reached).clear();
        if !*lock(&self.running) {
            return;
        }
        for prog in self.programs() {
            let Some(kind) = prog["backend"].as_str().and_then(backend::kind) else { continue };
            let id = prog["id"].as_str().unwrap_or("").to_owned();
            let backend = (kind.open)(Program::from_value(&prog), self.host.net().clone(), self.timing.clone());
            if backend.caps().list {
                lock(&self.probes).push(tokio::spawn(probe(Arc::clone(&backend), Arc::clone(&self.seen), id.clone(), self.timing.probe)));
            }
            lock(&self.backends).insert(id, backend);
        }
    }

    pub async fn close(&self) {
        let probes: Vec<JoinHandle<()>> = lock(&self.probes).drain(..).collect();
        for p in probes {
            p.abort();
            let _ = p.await;
        }
        let open: Vec<Arc<dyn Backend>> = lock(&self.backends).drain().map(|(_, b)| b).collect();
        for b in open {
            b.close().await;
        }
    }

    // ------------------------------------------------------------------------------------------------------------------ programs and cues
    /// (program id, the program's own cue id) for a Relay cue id (see [`route`]); `None` when its program was removed.
    pub fn resolve(&self, cue_ref_id: &str) -> Option<(String, String)> {
        route(&self.settings(), cue_ref_id)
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

    /// Whether a page marks this cue "Hold": it is on only while pressed.
    pub fn is_hold(&self, cue_id: &str) -> bool {
        self.settings()["pages"].as_array().into_iter().flatten().filter_map(|p| p["cues"].as_array()).flatten().any(|c| c["id"] == json!(cue_id) && c["hold"] == json!(true))
    }

    /// Ask every program for its cues again, for one added or renamed while it was connected.
    pub async fn rescan(&self) {
        let open: Vec<(String, Arc<dyn Backend>)> = lock(&self.backends).iter().map(|(id, b)| (id.clone(), Arc::clone(b))).collect();
        for (id, got) in join_all(open.into_iter().map(|(id, b)| async move { (id, b.rescan().await) })).await {
            match got {
                Ok(()) => self.seen.set_error(&id, ""),
                Err(e) => self.seen.unanswered(&id, &e.0),
            }
        }
    }

    /// Relay cue id and cue, from every program that lists its cues.
    pub async fn listed(&self) -> Vec<(String, Cue)> {
        let (programs, bare) = (self.programs(), bare_of(&self.settings()));
        let asked = programs.iter().filter_map(|prog| {
            let id = prog["id"].as_str().unwrap_or("");
            let b = self.backend(id).filter(|b| b.caps().list)?;
            Some(async move { (id, b.list_cues().await) })
        });
        let mut out = Vec::new();
        for (id, got) in join_all(asked).await {
            match got {
                Ok(cues) => {
                    self.seen.answered(id);
                    out.extend(cues.into_iter().map(|c| (cue_ref(id, &c.id, id == bare), c)));
                }
                Err(e) => self.seen.unanswered(id, &e.0),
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
        let Some((pid, own)) = self.resolve(cue_id) else { return Err(BackendError::new("That cue's lighting program was removed.")) };
        let Some(b) = self.backend(&pid) else { return Err(BackendError::new("No lighting program is connected.")) };
        let done = match verb {
            "press" => b.press(&own).await,
            "release" => b.release(&own).await,
            _ => b.set_level(&own, level.unwrap_or(0)).await,
        };
        if done.is_ok() {
            self.seen.set_error(&pid, "");
        }
        done
    }

    /// Relay cue id to is-it-on, from every program that reports state; a program that does not answer is left out.
    pub async fn states(&self) -> BTreeMap<String, bool> {
        let (programs, bare) = (self.programs(), bare_of(&self.settings()));
        let asked = programs.iter().filter_map(|prog| {
            let id = prog["id"].as_str().unwrap_or("");
            let b = self.backend(id).filter(|b| b.caps().state)?;
            Some(async move { (id, b.state().await) })
        });
        let mut out = BTreeMap::new();
        for (id, got) in join_all(asked).await {
            match got {
                Ok(lit) => out.extend(lit.into_iter().map(|(k, v)| (cue_ref(id, &k, id == bare), v))),
                Err(_) => self.set_error_once(id, "The lighting program did not report its state."),
            }
        }
        out
    }

    /// What each program last reported, without asking: for a board, which reads a page's state synchronously.
    pub fn cached_states(&self) -> BTreeMap<String, bool> {
        let mut out = BTreeMap::new();
        let bare = bare_of(&self.settings());
        for prog in self.programs() {
            let id = prog["id"].as_str().unwrap_or("");
            if let Some(lit) = self.backend(id).and_then(|b| b.cached_state()) {
                out.extend(lit.into_iter().map(|(k, v)| (cue_ref(id, &k, id == bare), v)));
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
        for prog in &programs {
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
                leveled.push(async move { (id, b.levels().await) });
            }
        }
        // All three at once: a program's own reads are shared (see `Flight`), and one that is off holds up none of the others.
        let (read, listed, state) = tokio::join!(join_all(leveled), self.listed(), self.states());
        let mut levels = serde_json::Map::new();
        let bare = bare_of(&self.settings());
        for (id, got) in read {
            match got {
                Ok(l) => levels.extend(l.into_iter().map(|(k, v)| (cue_ref(id, &k, id == bare), json!(v)))),
                Err(_) => self.set_error_once(id, "The lighting program did not report its levels."),
            }
        }
        let cues: Vec<Value> = listed.into_iter().map(|(r, c)| {
            let program = self.resolve(&r).map_or_default(|(p, _)| p);
            json!({"id": r, "name": c.name, "kind": c.kind, "program": program})
        }).collect();
        let state: serde_json::Map<String, Value> = state.into_iter().map(|(k, v)| (k, json!(v))).collect();
        for prog in out["programs"].as_array_mut().into_iter().flatten() {
            let id = prog["id"].as_str().unwrap_or("").to_owned();
            prog["error"] = json!(self.error_of(&id));
            prog["answers"] = json!(self.answers(&id));
            prog["reached"] = json!(self.reached(&id));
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

//! Live captions in each building, at the same time (#1025). The first building's captions are the engine, scheduler and settings Relay
//! has always had, so its routes, viewer link and recordings do not move. Every other building gets an engine, a hub and a scheduler of
//! its own, reading its own `building_captions.<ref>` block of the settings: audio lane, languages, schedules and cue. Keys, models,
//! the blocklist and recording are the church's. Recordings of another building are kept under `buildings/<id>` of the recordings folder.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use relay_captions::engine::{Captions, NotSaved, Outside, Settings};
use relay_core::screens::{BuildingsCap, BUILDINGS};
use relay_core::Host;
use serde_json::{json, Value};

use crate::captions::ConfigSettings;
use crate::scheduler::Scheduler;

const LOOK: Duration = Duration::from_secs(2);
/// The settings block holding each other building's captions.
pub const BLOCK: &str = "building_captions";
/// What an unset audio lane reads as: the capture refuses it, rather than captioning another building's lane.
pub const NO_LANE: &str = "none";

/// Makes the captions engine of one building; the server's reads the audio bus, a test's its own.
pub type Maker = Arc<dyn Fn(Arc<dyn Settings>, Arc<dyn Outside>) -> Arc<Captions> + Send + Sync>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The church's settings as one building's captions read them.
pub struct BuildingSettings {
    base: Arc<ConfigSettings>,
    building: String,
}

/// `cfg` with `building`'s own captions settings in place of the first building's.
pub fn overlay(mut cfg: Value, building: &str) -> Value {
    let own = cfg[BLOCK][building].clone();
    let lane = match &own["audio_lane"] {
        Value::Number(n) => n.to_string(),
        Value::String(s) if !s.is_empty() => s.clone(),
        _ => NO_LANE.to_owned(),
    };
    // Every language the church has, on only where this building turned it on: nothing is translated (and billed) by inheritance.
    if let Some(targets) = cfg.get_mut("targets").and_then(Value::as_object_mut) {
        for (name, spec) in targets.iter_mut() {
            let on = own["targets"][name.as_str()]["enabled"] == true;
            if let Some(spec) = spec.as_object_mut() {
                spec.insert("enabled".to_owned(), json!(on));
            }
        }
    }
    if let Some(o) = cfg.as_object_mut() {
        o.remove(BLOCK);
        o.insert("audio_lane".to_owned(), json!(lane));
        o.insert("engine_schedules".to_owned(), own["engine_schedules"].as_array().map_or_else(|| json!([]), |a| json!(a)));
        o.insert("engine_cue".to_owned(), json!(own["engine_cue"].as_str().unwrap_or("")));
        if let Some(source) = own["source_language"].as_str().filter(|s| !s.is_empty()) {
            o.insert("source_language".to_owned(), json!(source));
        }
    }
    cfg
}

/// `building` is becoming the first: its own captions settings become the church's, so they stay what they were.
pub fn promote(cfg: &mut Value, building: &str) {
    let mut own = overlay(cfg.clone(), building);
    let Some(church) = cfg.as_object_mut() else { return };
    for key in ["targets", "audio_lane", "engine_schedules", "engine_cue", "source_language"] {
        if let Some(v) = own.get_mut(key) {
            church.insert(key.to_owned(), v.take());
        }
    }
    if let Some(blocks) = church.get_mut(BLOCK).and_then(Value::as_object_mut) {
        blocks.remove(building);
    }
}

/// A building ref's last part, safe as a folder name.
fn folder(building: &str) -> String {
    building.rsplit(':').next().unwrap_or_default().chars().filter(char::is_ascii_alphanumeric).collect()
}

impl Settings for BuildingSettings {
    fn get(&self) -> Value {
        overlay(self.base.get(), &self.building)
    }
    fn save(&self, patch: &Value) -> Result<(), NotSaved> {
        self.base.save(&json!({BLOCK: {self.building.as_str(): patch}}))
    }
    fn blocklist_path(&self) -> PathBuf {
        self.base.blocklist_path()
    }
    fn recordings_path(&self) -> PathBuf {
        self.base.recordings_path().join("buildings").join(folder(&self.building))
    }
}

/// One building's captions.
pub struct Site {
    /// The building ref; `""` for the first building of a church that has no buildings list.
    pub building: String,
    pub name: String,
    pub first: bool,
    pub captions: Arc<Captions>,
    pub scheduler: Arc<Scheduler>,
    pub settings: Arc<dyn Settings>,
}

#[derive(Default)]
struct Known {
    first: String,
    first_name: String,
    others: BTreeMap<String, Arc<Site>>,
}

pub struct Campus {
    base: Arc<ConfigSettings>,
    host: Option<Host>,
    captions: Arc<Captions>,
    scheduler: Arc<Scheduler>,
    /// `None` where only the first building can be captioned.
    make: Option<Maker>,
    /// What a new building's engine is told about the rest of Relay.
    outside: Box<dyn Fn(Arc<Scheduler>) -> Arc<dyn Outside> + Send + Sync>,
    shutdown: relay_core::Shutdown,
    known: Mutex<Known>,
    /// One look at the buildings list at a time.
    looking: tokio::sync::Mutex<()>,
}

impl Campus {
    pub fn new(
        base: Arc<ConfigSettings>,
        host: Option<Host>,
        first: (Arc<Captions>, Arc<Scheduler>),
        make: Option<Maker>,
        outside: Box<dyn Fn(Arc<Scheduler>) -> Arc<dyn Outside> + Send + Sync>,
        shutdown: relay_core::Shutdown,
    ) -> Arc<Self> {
        Arc::new(Self { base, host, captions: first.0, scheduler: first.1, make, outside, shutdown, known: Mutex::default(), looking: tokio::sync::Mutex::default() })
    }

    /// Follow the buildings list until shutdown, then stop every building's captions.
    pub fn run(self: &Arc<Self>) {
        let me = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                me.sync().await;
                tokio::select! {
                    () = me.shutdown.wait() => break,
                    () = tokio::time::sleep(LOOK) => {}
                }
            }
            for site in me.others() {
                site.captions.shutdown().await;
            }
        });
    }

    /// Make the engines of new buildings and stop those of removed ones.
    pub async fn sync(self: &Arc<Self>) {
        let Some(cap) = self.host.as_ref().and_then(|h| h.using::<BuildingsCap>(BUILDINGS)) else { return };
        let _one = self.looking.lock().await;
        // Not read: keep what is running rather than stopping a service over a database hiccup.
        let Ok(all) = cap.0.all().await else { return };
        let named: Vec<(String, String)> = all.iter().filter_map(|b| Some((b["ref"].as_str()?.to_owned(), b["name"].as_str().unwrap_or("").to_owned()))).collect();
        let Some(((first, first_name), rest)) = named.split_first() else { return };
        self.scheduler.set_building(if rest.is_empty() { "" } else { first });
        let gone: Vec<Arc<Site>> = {
            let mut known = lock(&self.known);
            known.first.clone_from(first);
            known.first_name.clone_from(first_name);
            let gone: Vec<String> = known.others.keys().filter(|k| !rest.iter().any(|(r, _)| r == *k)).cloned().collect();
            let gone = gone.iter().filter_map(|k| known.others.remove(k)).collect();
            for (building, name) in rest {
                if let Some(site) = known.others.get(building) {
                    if site.name != *name {
                        let renamed = Site { building: building.clone(), name: name.clone(), first: false, captions: Arc::clone(&site.captions), scheduler: Arc::clone(&site.scheduler), settings: Arc::clone(&site.settings) };
                        known.others.insert(building.clone(), Arc::new(renamed));
                    }
                } else if let Some(site) = self.open(building, name) {
                    known.others.insert(building.clone(), site);
                }
            }
            gone
        };
        for site in gone {
            site.captions.stop().await;
            site.captions.shutdown().await;
        }
    }

    fn open(&self, building: &str, name: &str) -> Option<Arc<Site>> {
        let make = self.make.as_ref()?;
        let settings: Arc<dyn Settings> = Arc::new(BuildingSettings { base: Arc::clone(&self.base), building: building.to_owned() });
        let scheduler = Scheduler::new(Arc::clone(&settings), self.host.clone());
        scheduler.set_building(building);
        let captions = make(Arc::clone(&settings), (self.outside)(Arc::clone(&scheduler)));
        captions.attach();
        let cfg = settings.get();
        captions.load_blocklist();
        // So the list of recordings is there before the first start.
        captions.recorder().lock().unwrap_or_else(std::sync::PoisonError::into_inner).configure(&settings.recordings_path(), cfg.pointer("/recording/keep_runs").and_then(Value::as_i64).unwrap_or(20));
        scheduler.attach(&captions);
        scheduler.run(self.shutdown.clone());
        Some(Arc::new(Site { building: building.to_owned(), name: name.to_owned(), first: false, captions, scheduler, settings }))
    }

    pub fn first(&self) -> Arc<Site> {
        let (building, name) = {
            let known = lock(&self.known);
            (known.first.clone(), known.first_name.clone())
        };
        let settings = Arc::clone(&self.base) as Arc<dyn Settings>;
        Arc::new(Site { building, name, first: true, captions: Arc::clone(&self.captions), scheduler: Arc::clone(&self.scheduler), settings })
    }

    /// The other buildings' captions, in the order of their refs.
    pub fn others(&self) -> Vec<Arc<Site>> {
        lock(&self.known).others.values().cloned().collect()
    }

    /// Every building's captions, the first building's first.
    pub fn all(&self) -> Vec<Arc<Site>> {
        std::iter::once(self.first()).chain(self.others()).collect()
    }

    /// The building whose captions what is known by `key` (a panel, a place) shows: `""` for the first building, or for none.
    pub async fn building_of_key(&self, key: &str) -> String {
        let Some(cap) = self.host.as_ref().and_then(|h| h.using::<BuildingsCap>(BUILDINGS)) else { return String::new() };
        if key.is_empty() || !cap.0.several().await.unwrap_or(false) {
            return String::new();
        }
        let found = cap.0.of_key(key).await.ok().flatten().unwrap_or_default();
        if found == self.first().building {
            String::new()
        } else {
            found
        }
    }

    /// The captions of `which`: a building's ref, id or name, or `""` for the first. `None` when it is no building of this church.
    pub async fn find(self: &Arc<Self>, which: &str) -> Option<Arc<Site>> {
        let which = which.trim();
        if which.is_empty() {
            return Some(self.first());
        }
        let search = || {
            self.all().into_iter().find(|s| !s.building.is_empty() && (s.building == which || folder(&s.building) == which || relay_core::text::same_name(&s.name, which)))
        };
        if let Some(site) = search() {
            return Some(site);
        }
        self.sync().await;
        search()
    }
}

//! Runs one client per configured Blackmagic device and publishes the switchers' tally into core's shared state (`service.py`, #243, #386, #432, #433).
//!
//! Settings are a list of devices of three kinds: an ATEM switcher, a HyperDeck recorder or a Videohub router. Each has its own address, an on/off switch and a
//! kind; a switcher also says whether it drives the tally lights and the number its camera 1 becomes on the tally screens (so camera 1 on the overflow
//! switcher can be tally 101), and a Videohub keeps its saved route presets. Each switcher that drives tally publishes as its own tally source
//! (`atem_<id>`), so core merges them the same way it merges any two sources. A device found by discovery keeps its mDNS unique id: when it stops answering,
//! Relay looks for that id on the LAN and follows it to its new address (a DHCP lease that changed).

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, Weak};

use relay_core::caps::{ChannelsCap, InterfacesCap, TallyCap, CHANNELS, INTERFACES, TALLY};
use relay_core::future::BoxFuture;
use relay_core::gear::{Gear, GearCap, GearResult, GEAR};
use relay_core::routes::{ReadSource, RouteProvider, Routes, RoutesCap, WantedSource, ROUTES};
use relay_core::Host;
use serde_json::{json, Map, Value};
use tokio::task::JoinHandle;

use crate::atem::{self, AtemClient, OnChange};
use crate::book::{self, Book};
use crate::drawings;
use crate::hyperdeck::{self, DeckWire};
use crate::settings::{self, clean_config, clean_label, clean_settings,kind_tag, version_text, DRAWINGS};
use crate::textlink::TextLink;
use crate::timing::{mono, Timing};
use crate::videohub::{self, HubWire};
use crate::KEY;

pub type Deck = TextLink<DeckWire>;
pub type Hub = TextLink<HubWire>;

/// How the module looks for gear on the network; a test swaps it for answers it chooses.
#[derive(Clone)]
pub struct Finder {
    pub discover: Arc<dyn Fn() -> BoxFuture<'static, Vec<Value>> + Send + Sync>,
    pub probe: Arc<dyn Fn() -> BoxFuture<'static, Vec<Value>> + Send + Sync>,
}

pub enum Client {
    Atem(Arc<AtemClient>),
    Deck(Arc<Deck>),
    Hub(Arc<Hub>),
}

impl Client {
    pub fn connected(&self) -> bool {
        match self {
            Self::Atem(c) => c.connected(),
            Self::Deck(c) => c.connected(),
            Self::Hub(c) => c.connected(),
        }
    }

    pub fn error(&self) -> String {
        match self {
            Self::Atem(c) => c.error(),
            Self::Deck(c) => c.error(),
            Self::Hub(c) => c.error(),
        }
    }

    async fn close(&self) {
        match self {
            Self::Atem(c) => c.close().await,
            Self::Deck(c) => c.close().await,
            Self::Hub(c) => c.close().await,
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One device's running connection.
pub struct Device {
    cfg: Mutex<Value>,
    pub client: Option<Client>,
    down_since: Mutex<f64>,
    last_refind: Mutex<f64>,
    refound: Mutex<String>,
}

impl Device {
    pub fn cfg(&self) -> Value {
        lock(&self.cfg).clone()
    }

    pub fn id(&self) -> String {
        self.cfg()["id"].as_str().unwrap_or("").to_owned()
    }

    pub fn kind(&self) -> String {
        self.cfg()["kind"].as_str().unwrap_or("atem").to_owned()
    }

    pub fn name(&self) -> String {
        self.cfg()["name"].as_str().unwrap_or("").to_owned()
    }

    pub fn connected(&self) -> bool {
        self.client.as_ref().is_some_and(Client::connected)
    }

    pub fn atem(&self) -> Option<&Arc<AtemClient>> {
        match &self.client {
            Some(Client::Atem(c)) => Some(c),
            _ => None,
        }
    }

    pub fn deck(&self) -> Option<&Arc<Deck>> {
        match &self.client {
            Some(Client::Deck(c)) => Some(c),
            _ => None,
        }
    }

    pub fn hub(&self) -> Option<&Arc<Hub>> {
        match &self.client {
            Some(Client::Hub(c)) => Some(c),
            _ => None,
        }
    }

    fn source(&self) -> String {
        format!("atem_{}", self.id())
    }
}

/// What decides whether a device's connection must be opened again.
fn connection(cfg: &Value) -> (String, String, i64, bool) {
    (cfg["kind"].as_str().unwrap_or("").to_owned(), cfg["host"].as_str().unwrap_or("").to_owned(), cfg["port"].as_i64().unwrap_or(0), cfg["enabled"] == json!(true))
}

pub struct Service {
    host: Host,
    timing: Timing,
    devices: RwLock<Vec<(String, Arc<Device>)>>,
    published: Mutex<BTreeSet<String>>,
    /// Held from reading the switchers to recording what was published, so an older reading cannot bring back a dropped one's tally.
    publishing: Mutex<()>,
    /// `{channel key: core channel ref}` for this module's video channels.
    channel_refs: Mutex<HashMap<String, String>>,
    channel_watch: Mutex<Option<JoinHandle<()>>>,
    running: Mutex<bool>,
    watch: Mutex<Option<JoinHandle<()>>>,
    gate: tokio::sync::Mutex<()>,
    finder: Mutex<Option<Finder>>,
    /// What core holds about the devices; `None` until core has answered, and always without the gear capability.
    book: Mutex<Option<Arc<Book>>>,
    /// One read or change of core's records (and of the settings they move out of) at a time.
    book_gate: tokio::sync::Mutex<()>,
    /// Held from reading the device list to saving it, so two changes made at once are both kept.
    pub(crate) edits: tokio::sync::Mutex<()>,
    me: Weak<Service>,
}

impl Service {
    pub fn new(host: Host, timing: Timing) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            host,
            timing,
            devices: RwLock::new(Vec::new()),
            published: Mutex::new(BTreeSet::new()),
            publishing: Mutex::new(()),
            channel_refs: Mutex::default(),
            channel_watch: Mutex::new(None),
            running: Mutex::new(false),
            watch: Mutex::new(None),
            gate: tokio::sync::Mutex::new(()),
            finder: Mutex::new(None),
            book: Mutex::default(),
            book_gate: tokio::sync::Mutex::new(()),
            edits: tokio::sync::Mutex::new(()),
            me: std::sync::Weak::clone(me),
        })
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    pub fn timing(&self) -> &Timing {
        &self.timing
    }

    /// Look for gear with `finder` instead of the network (a test's answers).
    pub fn set_finder(&self, finder: Finder) {
        *lock(&self.finder) = Some(finder);
    }

    /// What finds gear now: the network, or what a test set.
    pub fn finder(&self) -> Finder {
        if let Some(f) = lock(&self.finder).clone() {
            return f;
        }
        let (net, host) = (self.host.net().clone(), self.host.clone());
        let n2 = net.clone();
        Finder {
            discover: Arc::new(move || {
                let net = net.clone();
                Box::pin(async move { crate::discovery::discover(&net, 2.5).await })
            }),
            probe: Arc::new(move || {
                let (net, host) = (n2.clone(), host.clone());
                Box::pin(async move {
                    let ports = host.using::<InterfacesCap>(INTERFACES).map_or_default(|i| (i.0)());
                    let targets = crate::discovery::probe_targets(&net, &ports);
                    crate::discovery::probe(&net, &targets, atem::PORT, 1.5).await
                })
            }),
        }
    }

    // -- the saved devices ----------------------------------------------------------------------------------------------------------
    /// The saved settings, cleaned.
    pub fn saved(&self) -> Value {
        clean_settings(&self.host.settings(KEY).unwrap_or(Value::Null))
    }

    // -- what core holds ------------------------------------------------------------------------------------------------------------
    /// Core's gear, when the server offers it.
    pub fn gear(&self) -> Option<Arc<dyn Gear>> {
        self.host.using::<GearCap>(GEAR).map(|c| Arc::clone(&c.0))
    }

    fn routes_cap(&self) -> Option<Arc<dyn Routes>> {
        self.host.using::<RoutesCap>(ROUTES).map(|c| Arc::clone(&c.0))
    }

    fn book(&self) -> Option<Arc<Book>> {
        lock(&self.book).clone()
    }

    /// Core's routes, when the presets and routes of a Videohub are kept there.
    pub fn core_routes(&self) -> Option<Arc<dyn Routes>> {
        self.routes_cap().filter(|_| self.book().is_some_and(|b| b.presets_here))
    }

    /// Ask core again what it holds, moving anything still in `config.json` there first. The last answer stays while core cannot.
    pub async fn reload(&self) {
        let Some(gear) = self.gear() else { return };
        let _one = self.book_gate.lock().await;
        if let Err(e) = self.read_core(&gear).await {
            tracing::debug!("Blackmagic: core's records were not read: {e:?}");
        }
    }

    /// With `book_gate` held.
    async fn read_core(&self, gear: &Arc<dyn Gear>) -> GearResult<()> {
        let routes = self.routes_cap();
        let raw = self.host.settings(KEY).unwrap_or(Value::Null);
        if let Some(block) = book::migrate(gear.as_ref(), routes.as_ref(), &raw, &clean_settings(&raw)).await? {
            if self.host.replace_settings(KEY, &clean_config(&block)).is_err() {
                tracing::warn!("Blackmagic: what moved to core could not be cleared from the settings");
            }
        }
        let held = book::read(gear.as_ref(), routes.as_ref(), &self.saved()).await?;
        *lock(&self.book) = Some(Arc::new(held));
        Ok(())
    }

    /// Save the devices. A device's name, model, drawing and place go to its gear, and with `reorder` so does its place in the list. `false` when the
    /// settings could not be written.
    pub async fn store(&self, items: &[Value], reorder: bool) -> bool {
        let Some(gear) = self.gear() else { return self.save(items) };
        let _one = self.book_gate.lock().await;
        let id = |d: &Value| d["id"].as_str().unwrap_or("").to_owned();
        let kept: BTreeSet<String> = items.iter().map(id).collect();
        let gone: Vec<String> = self.saved()["devices"].as_array().into_iter().flatten().map(id).filter(|d| !kept.contains(d)).collect();
        let written: GearResult<()> = async {
            for (i, dev) in items.iter().enumerate() {
                book::write(gear.as_ref(), dev, reorder.then_some(i as i64)).await?;
            }
            for device in &gone {
                gear.forget_key(&book::gear_key(device)).await?;
            }
            Ok(())
        }
        .await;
        if written.is_err() {
            return self.save(items); // without the database the identity stays in config
        }
        let routes_here = self.routes_cap().is_some();
        let stored: Vec<Value> = items
            .iter()
            .map(|d| {
                let mut d = d.clone();
                if let Some(o) = d.as_object_mut() {
                    for k in settings::IDENTITY {
                        o.remove(k);
                    }
                    o.remove("notes");
                    if routes_here {
                        o.remove("presets");
                    }
                }
                d
            })
            .collect();
        if !self.save(&stored) {
            return false;
        }
        if let Err(e) = self.read_core(&gear).await {
            tracing::debug!("Blackmagic: core's records were not read: {e:?}");
        }
        true
    }

    /// The devices in rack order, each with its place in the list and, once core has answered, what core holds for it.
    pub fn devices_cfg(&self) -> Vec<Value> {
        let book = self.book();
        let mut out = self.saved()["devices"].as_array().cloned().unwrap_or_default();
        for (i, d) in out.iter_mut().enumerate() {
            d["position"] = json!(i);
            d["gear_id"] = Value::Null;
            let Some(held) = book.as_ref().and_then(|b| b.devices.get(d["id"].as_str().unwrap_or(""))) else { continue };
            d["name"] = json!(held.item.name);
            d["model"] = json!(held.item.model);
            d["drawing"] = json!(held.item.drawing);
            d["place"] = json!(held.item.place);
            d["position"] = json!(held.item.position);
            d["gear_id"] = json!(held.item.id);
            d["notes"] = json!(held.notes);
        }
        out.sort_by_key(|d| d["position"].as_i64()); // stable: the settings' order where core's is the same
        out
    }

    pub fn cables(&self) -> Vec<Value> {
        if let Some(book) = self.book() {
            return book.cables.clone();
        }
        self.saved()["cables"].as_array().cloned().unwrap_or_default().into_iter().map(|c| json!({"id": c["id"], "ref": "", "a": c["a"], "b": c["b"], "by": "operator", "reported": false, "note": ""})).collect()
    }

    /// A Videohub's presets as the page lists them.
    fn presets(&self, cfg: &Value) -> Vec<Value> {
        if let Some(book) = self.book().filter(|b| b.presets_here) {
            return book.devices.get(cfg["id"].as_str().unwrap_or("")).map_or_default(|h| h.presets.clone());
        }
        cfg["presets"].as_array().into_iter().flatten().map(|p| json!({"id": p["id"], "name": p["name"], "outputs": p["routes"].as_object().map_or(0, serde_json::Map::len)})).collect()
    }

    /// Save the devices (and the cables that still join two of them). `false` when the settings could not be written.
    pub fn save(&self, items: &[Value]) -> bool {
        self.save_with(items, self.saved()["cables"].clone())
    }

    pub fn save_with(&self, items: &[Value], cables: Value) -> bool {
        let stored: Vec<Value> = items
            .iter()
            .map(|d| {
                let mut d = d.clone();
                if let Some(o) = d.as_object_mut() {
                    o.remove("position");
                    o.remove("gear_id");
                }
                d
            })
            .collect();
        self.host.replace_settings(KEY, &clean_config(&json!({"devices": stored, "cables": cables}))).is_ok()
    }

    // -- tally ----------------------------------------------------------------------------------------------------------------------
    pub fn publish(&self) {
        let _one = lock(&self.publishing);
        let tally = self.host.using::<TallyCap>(TALLY);
        let mut live: BTreeSet<String> = BTreeSet::new();
        for (_, dev) in self.device_list() {
            let cfg = dev.cfg();
            {
                let mut down = lock(&dev.down_since);
                if dev.connected() {
                    *down = 0.0;
                } else if *down == 0.0 {
                    *down = mono();
                }
            }
            let Some(client) = dev.atem().filter(|_| cfg["tally"] == json!(true) && dev.connected()) else { continue };
            let offset = cfg["tally_offset"].as_i64().unwrap_or(0);
            let cams: Vec<Value> = client.cameras().into_iter().filter(|c| i64::from(c.n) + offset <= 999).map(|c| {
                let mut cam = json!({"n": i64::from(c.n) + offset, "name": c.name, "program": c.program, "preview": c.preview});
                if let Some(link) = lock(&self.channel_refs).get(&format!("{}:in{}", dev.id(), c.n)) {
                    cam["channel"] = json!(link);
                }
                cam
            }).collect();
            if let Some(t) = &tally {
                t.0.publish(&dev.source(), cams);
            }
            live.insert(dev.source());
        }
        let gone: Vec<String> = lock(&self.published).difference(&live).cloned().collect();
        if let Some(t) = &tally {
            for g in gone {
                t.0.clear(&g);
            }
        }
        *lock(&self.published) = live;
    }

    /// Read which core channel each input is, and publish the tally again when that has changed.
    async fn read_channel_refs(&self) {
        let Some(channels) = self.host.using::<ChannelsCap>(CHANNELS) else { return };
        channels.0.refresh().await;
        let refs = channels.0.refs(KEY);
        let changed = {
            let mut held = lock(&self.channel_refs);
            let changed = *held != refs;
            *held = refs;
            changed
        };
        if changed && *lock(&self.running) {
            self.publish();
        }
    }

    pub fn clear_tally(&self) {
        let _one = lock(&self.publishing);
        let old = std::mem::take(&mut *lock(&self.published));
        if let Some(t) = self.host.using::<TallyCap>(TALLY) {
            for s in old {
                t.0.clear(&s);
            }
        }
    }

    // -- life -----------------------------------------------------------------------------------------------------------------------
    pub async fn start(&self) {
        *lock(&self.running) = true;
        self.reload().await;
        if let Some(routes) = self.routes_cap() {
            routes.register(KEY, Arc::new(HubRoutes(std::sync::Weak::clone(&self.me))));
        }
        self.open_all();
        let mut channel_watch = lock(&self.channel_watch);
        if channel_watch.is_none() {
            let me = std::sync::Weak::clone(&self.me);
            let poll = self.timing.channel_poll;
            *channel_watch = Some(tokio::spawn(async move {
                loop {
                    let Some(s) = me.upgrade() else { break };
                    s.read_channel_refs().await;
                    s.reload().await; // a name or note changed on the Network page
                    drop(s);
                    tokio::time::sleep(poll).await;
                }
            }));
        }
        drop(channel_watch);
        let mut watch = lock(&self.watch);
        if watch.is_none() {
            let me = std::sync::Weak::clone(&self.me);
            let poll = self.timing.refind_poll;
            *watch = Some(tokio::spawn(async move {
                loop {
                    tokio::time::sleep(poll).await;
                    let Some(s) = me.upgrade() else { break };
                    s.refind_once().await;
                }
            }));
        }
    }

    pub async fn stop(&self) {
        *lock(&self.running) = false;
        if let Some(routes) = self.routes_cap() {
            routes.withdraw(KEY);
        }
        let watch = lock(&self.watch).take();
        if let Some(w) = watch {
            w.abort();
            let _ = w.await;
        }
        let channel_watch = lock(&self.channel_watch).take();
        if let Some(w) = channel_watch {
            w.abort();
            let _ = w.await;
        }
        self.close_all().await;
        self.clear_tally();
    }

    fn on_change(&self) -> OnChange {
        let me = std::sync::Weak::clone(&self.me);
        Arc::new(move || {
            if let Some(s) = me.upgrade() {
                s.publish();
            }
        })
    }

    fn make(&self, cfg: Value) -> Arc<Device> {
        let on = cfg["enabled"] == json!(true) && cfg["host"].as_str().is_some_and(|h| !h.is_empty());
        let (host, port) = (cfg["host"].as_str().unwrap_or("").to_owned(), u16::try_from(cfg["port"].as_i64().unwrap_or(0)).unwrap_or(0));
        let net = self.host.net().clone();
        let client = on.then(|| match cfg["kind"].as_str().unwrap_or("atem") {
            "hyperdeck" => {
                let c = TextLink::new(DeckWire::new(self.timing.scale), net, &host, port, self.timing.clone(), self.on_change());
                c.start();
                Client::Deck(c)
            }
            "videohub" => {
                let c = TextLink::new(HubWire::new(), net, &host, port, self.timing.clone(), self.on_change());
                c.start();
                Client::Hub(c)
            }
            _ => {
                let c = AtemClient::new(net, &host, port, self.timing.clone(), self.on_change());
                c.start();
                Client::Atem(c)
            }
        });
        Arc::new(Device { cfg: Mutex::new(cfg), client, down_since: Mutex::new(mono()), last_refind: Mutex::new(f64::NEG_INFINITY), refound: Mutex::new(String::new()) })
    }

    fn open_all(&self) {
        if !*lock(&self.running) {
            return;
        }
        let made: Vec<(String, Arc<Device>)> = self.devices_cfg().into_iter().map(|cfg| (cfg["id"].as_str().unwrap_or("").to_owned(), self.make(cfg))).collect();
        *self.devices.write().unwrap_or_else(PoisonError::into_inner) = made;
    }

    async fn close_all(&self) {
        let old = std::mem::take(&mut *self.devices.write().unwrap_or_else(PoisonError::into_inner));
        for (_, d) in old {
            if let Some(c) = &d.client {
                c.close().await;
            }
        }
    }

    /// Every device again, from the settings as they are now.
    pub async fn restart(&self) {
        let _g = self.gate.lock().await;
        self.close_all().await;
        self.publish();
        self.open_all();
    }

    /// Bring the running devices in line with the settings, reopening only the ones that changed.
    pub async fn sync(&self) {
        let _g = self.gate.lock().await;
        let want = self.devices_cfg();
        let have = self.device_list();
        let mut keep: Vec<(String, Arc<Device>)> = Vec::new();
        for (id, dev) in have {
            match want.iter().find(|c| c["id"].as_str() == Some(&id)) {
                Some(cfg) if connection(cfg) == connection(&dev.cfg()) => {
                    *lock(&dev.cfg) = cfg.clone();
                    keep.push((id, dev));
                }
                _ => {
                    if let Some(c) = &dev.client {
                        c.close().await;
                    }
                }
            }
        }
        if *lock(&self.running) {
            for cfg in want {
                let id = cfg["id"].as_str().unwrap_or("").to_owned();
                if !keep.iter().any(|(k, _)| *k == id) {
                    keep.push((id, self.make(cfg)));
                }
            }
        }
        // Keep the settings' order.
        let order: Vec<String> = self.devices_cfg().iter().map(|c| c["id"].as_str().unwrap_or("").to_owned()).collect();
        keep.sort_by_key(|(id, _)| order.iter().position(|o| o == id).unwrap_or(usize::MAX));
        *self.devices.write().unwrap_or_else(PoisonError::into_inner) = keep;
        self.publish();
    }

    pub fn device_list(&self) -> Vec<(String, Arc<Device>)> {
        self.devices.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn device_by_id(&self, id: &str) -> Option<Arc<Device>> {
        self.device_list().into_iter().find(|(k, _)| k == id).map(|(_, d)| d)
    }

    /// The device with that id; with none given, the first switcher (a page written for one switcher keeps working).
    pub fn device(&self, id: &Value) -> Option<Arc<Device>> {
        match id {
            Value::Null => self.device_list().into_iter().map(|(_, d)| d).find(|d| d.kind() == "atem"),
            Value::String(s) => self.device_by_id(s),
            _ => None,
        }
    }

    // -- following a move -----------------------------------------------------------------------------------------------------------
    /// Look for any lost device by its unique id, and learn the id of a connected one that has none. `true` when a setting changed.
    pub async fn refind_once(&self) -> bool {
        let now = mono();
        let after = self.timing.refind_after;
        let every = self.timing.refind_every;
        let devs = self.device_list();
        let lost: Vec<String> = devs
            .iter()
            .filter(|(_, d)| {
                let c = d.cfg();
                let down = *lock(&d.down_since);
                c["enabled"] == json!(true) && c["uid"] != json!("") && !d.connected() && down != 0.0 && now - down >= after && now - *lock(&d.last_refind) >= every
            })
            .map(|(id, _)| id.clone())
            .collect();
        let unknown: Vec<String> = devs.iter().filter(|(_, d)| d.connected() && d.cfg()["uid"] == json!("") && now - *lock(&d.last_refind) >= every).map(|(id, _)| id.clone()).collect();
        if lost.is_empty() && unknown.is_empty() {
            return false;
        }
        for id in lost.iter().chain(unknown.iter()) {
            if let Some(d) = self.device_by_id(id) {
                *lock(&d.last_refind) = now;
            }
        }
        let found = (self.finder().discover)().await;
        let usable = |f: &&Value| f["uid"] != json!("") && f["addable"] == json!(true);
        let edit = self.edits.lock().await;
        let mut items = self.devices_cfg();
        let (mut changed, mut moved): (bool, Vec<(String, String)>) = (false, Vec::new());
        for item in &mut items {
            let id = item["id"].as_str().unwrap_or("").to_owned();
            if self.device_by_id(&id).is_none() {
                continue;
            }
            let (kind, uid, host) = (item["kind"].clone(), item["uid"].as_str().unwrap_or("").to_lowercase(), item["host"].clone());
            if lost.contains(&id) {
                let hit = found.iter().filter(usable).find(|f| f["family"] == kind && f["uid"].as_str().unwrap_or("").to_lowercase() == uid);
                if let Some(hit) = hit.filter(|h| h["address"] != json!("") && h["address"] != host) {
                    let addr = hit["address"].as_str().unwrap_or("").to_owned();
                    tracing::info!("Blackmagic {} moved from {} to {addr}", item["name"], host);
                    moved.push((id, format!("Found again at {addr} (it was at {}).", host.as_str().unwrap_or(""))));
                    item["host"] = json!(addr);
                    changed = true;
                }
            } else if unknown.contains(&id) {
                if let Some(hit) = found.iter().filter(usable).find(|f| f["family"] == kind && f["address"] == host) {
                    item["uid"] = hit["uid"].clone();
                    if item["model"] == json!("") {
                        item["model"] = hit["model"].clone();
                    }
                    changed = true;
                }
            }
        }
        if changed {
            self.store(&items, false).await;
            drop(edit);
            self.sync().await;
            for (id, text) in moved {
                if let Some(d) = self.device_by_id(&id) {
                    *lock(&d.refound) = text;
                }
            }
        }
        changed
    }

    // -- what the page shows --------------------------------------------------------------------------------------------------------
    pub fn snapshot(&self) -> Value {
        let items = self.devices_cfg();
        let devices: Vec<Value> = items.iter().map(|d| self.device_snapshot(d)).collect();
        let drawings: Map<String, Value> = DRAWINGS.iter().map(|(k, v)| ((*k).to_owned(), json!(v))).collect();
        json!({
            "devices": devices, "cables": self.cables(), "warnings": settings::overlaps(&items),
            "configured": items.iter().any(|d| d["host"] != json!("")), "drawings": drawings,
            "connected": items.iter().filter(|d| self.device_by_id(d["id"].as_str().unwrap_or("")).is_some_and(|x| x.connected())).count(),
        })
    }

    /// One device as the page reads it: its settings and, while it is connected, what it reports.
    pub fn device_snapshot(&self, cfg: &Value) -> Value {
        let dev = self.device_by_id(cfg["id"].as_str().unwrap_or(""));
        let kind = cfg["kind"].as_str().unwrap_or("atem");
        let mut out = cfg.clone();
        out["configured"] = json!(cfg["host"] != json!(""));
        out["connected"] = json!(false);
        out["error"] = json!(dev.as_ref().and_then(|d| d.client.as_ref()).map_or_default(Client::error));
        out["refound"] = json!(dev.as_ref().map_or_default(|d| lock(&d.refound).clone()));
        out["product"] = json!("");
        match kind {
            "atem" => {
                out["version"] = json!("");
                out["old_firmware"] = json!(false);
                out["inputs"] = json!([]);
                out["mix_effects"] = json!([]);
                out["macros"] = json!([]);
                out["downstream_keyers"] = json!(0);
            }
            "hyperdeck" => out["hyperdeck"] = json!({}),
            _ => {
                out["videohub"] = json!({});
                out["presets"] = json!(self.presets(cfg));
            }
        }
        let Some(dev) = dev.filter(|d| d.connected()) else { return faced(out) };
        out["connected"] = json!(true);
        match &dev.client {
            Some(Client::Atem(c)) => {
                let st = c.state();
                out["product"] = json!(st.product);
                out["downstream_keyers"] = json!(st.downstream_keyers);
                out["version"] = json!(version_text(st.version));
                out["old_firmware"] = json!(st.version != 0 && st.version < atem::V8_0_1);
                out["inputs"] = json!(st.inputs.iter().filter(|(i, _)| **i <= 40 || matches!(**i, 1000 | 2001 | 2002)).map(|(i, v)| json!({"id": i, "name": if !v.long.is_empty() { v.long.clone() } else if !v.short.is_empty() { v.short.clone() } else { format!("Input {i}") }})).collect::<Vec<_>>());
                out["mix_effects"] = json!((0..st.mix_effects).map(|m| json!({"me": m, "program": st.program.get(&m), "preview": st.preview.get(&m)})).collect::<Vec<_>>());
                out["macros"] = json!(st.macros.iter().map(|(k, v)| json!({"slot": k, "name": v})).collect::<Vec<_>>());
            }
            Some(Client::Deck(c)) => {
                out["product"] = json!(c.read(|w| w.state.model.clone()));
                out["hyperdeck"] = c.read(hyperdeck::snapshot);
            }
            Some(Client::Hub(c)) => {
                out["product"] = json!(c.read(|w| w.state.model.clone()));
                out["videohub"] = c.read(videohub::snapshot);
            }
            None => {}
        }
        faced(out)
    }

    /// What a gear feed carries: the devices for the network map, and the connectors and video channels of each connected one. Core finds each one's gear
    /// by its key, so none of it names a gear id.
    pub fn gear_list(&self) -> Value {
        let mut devices = Vec::new();
        let (mut ports, mut channels) = (Vec::new(), Vec::new());
        for cfg in self.devices_cfg() {
            let host = cfg["host"].as_str().unwrap_or("");
            let snap = self.device_snapshot(&cfg);
            if !host.is_empty() {
                let mut d = settings::addr(host);
                d["name"] = json!(cfg["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(settings::kind_name(cfg["kind"].as_str().unwrap_or("atem"))));
                d["kind"] = json!("av");
                d["tags"] = json!([kind_tag(cfg["kind"].as_str().unwrap_or("atem"))]);
                d["offline"] = json!(snap["connected"] != json!(true));
                devices.push(d);
            }
            if snap["connected"] != json!(true) {
                continue; // an unreachable device says nothing, so nothing turns missing
            }
            let id = cfg["id"].as_str().unwrap_or("");
            ports.push(json!({"gear": Value::Null, "key": format!("blackmagic:{id}"), "items": drawings::connectors(&snap["face"])}));
            if cfg["kind"] != json!("hyperdeck") {
                channels.push(json!({"gear": Value::Null, "key": format!("blackmagic:{id}"), "items": video_channels(&snap)}));
            }
        }
        json!({"devices": devices, "ports": ports, "channels": channels})
    }

    /// The signal path's hops (`trace.blackmagic`, #821): each connected device's input connector to the signal it brings in, and each Videohub output
    /// signal to its connector. A connector the drawing does not have is left out by core.
    pub fn trace_hops(&self) -> Vec<Value> {
        let mut out = Vec::new();
        for cfg in self.devices_cfg() {
            let snap = self.device_snapshot(&cfg);
            if snap["connected"] != json!(true) || cfg["kind"] == json!("hyperdeck") {
                continue;
            }
            let gear = format!("blackmagic:{}", cfg["id"].as_str().unwrap_or(""));
            for ch in video_channels(&snap) {
                let Some(key) = ch["key"].as_str() else { continue };
                // A channel's number counts from 1, as the connectors do (a Videohub's own ports count from 0).
                let n = ch["number"].as_i64().unwrap_or(0);
                let incoming = ch["direction"] == json!("source");
                let connector = json!({"port": [gear, format!("{}{n}", if incoming { "in" } else { "out" })]});
                let signal = json!({"end": [crate::KEY, key]});
                let (from, to) = if incoming { (connector, signal) } else { (signal, connector) };
                out.push(json!({"from": from, "to": to, "by": "reported by Blackmagic", "state": "ok", "why": ""}));
            }
        }
        out
    }

    /// The enabled devices with an address, as the page shows them.
    pub fn live(&self) -> Vec<Value> {
        self.snapshot()["devices"].as_array().cloned().unwrap_or_default().into_iter().filter(|d| d["enabled"] == json!(true) && d["host"] != json!("")).collect()
    }

    // -- control --------------------------------------------------------------------------------------------------------------------
    fn send_atem(dev: &Device, cmds: &[Vec<u8>]) -> bool {
        dev.atem().is_some_and(|c| c.send(cmds))
    }

    pub fn cut(&self, dev: &Device, me: u8) -> bool {
        Self::send_atem(dev, &[atem::cut(me)])
    }

    pub fn auto(&self, dev: &Device, me: u8) -> bool {
        Self::send_atem(dev, &[atem::auto(me)])
    }

    pub fn fade_to_black(&self, dev: &Device, me: u8) -> bool {
        Self::send_atem(dev, &[atem::fade_to_black(me)])
    }

    pub fn set_program(&self, dev: &Device, me: u8, source: u16) -> bool {
        Self::send_atem(dev, &[atem::set_program(me, source)])
    }

    pub fn set_preview(&self, dev: &Device, me: u8, source: u16) -> bool {
        Self::send_atem(dev, &[atem::set_preview(me, source)])
    }

    pub fn downstream(&self, dev: &Device, keyer: u8, action: &str) -> bool {
        let version = dev.atem().map_or(0, |c| c.state().version);
        match action {
            "auto" => Self::send_atem(dev, &[atem::downstream_auto(keyer, version)]),
            _ => Self::send_atem(dev, &[atem::downstream_on_air(keyer, action == "on")]),
        }
    }

    pub fn macro_(&self, dev: &Device, slot: u16, action: &str) -> bool {
        Self::send_atem(dev, &[if action == "run" { atem::macro_run(slot) } else { atem::macro_stop() }])
    }

    /// `record`, `stop` or `play` on a connected HyperDeck.
    pub fn deck(&self, dev: &Device, action: &str) -> bool {
        match dev.deck().filter(|c| c.connected()) {
            Some(c) => c.send_text(&format!("{action}\r\n")),
            None => false,
        }
    }

    /// The connected Videohub of a device.
    pub fn hub(&self, dev: &Device) -> Option<Arc<Hub>> {
        dev.hub().filter(|c| c.connected()).cloned()
    }

    /// The connected Videohub and port a channel end `<device id>:vin<n>` or `:vout<n>` names.
    fn labelled(&self, key: &str) -> Option<(Arc<Hub>, &'static str, i64)> {
        let (id, tail) = key.rsplit_once(':')?;
        let (kind, n) = match tail.strip_prefix("vin") {
            Some(n) => ("input", n),
            None => ("output", tail.strip_prefix("vout")?),
        };
        let device = self.device_by_id(id)?;
        Some((self.hub(&device)?, kind, n.parse().ok()?))
    }

    /// Whether a rename of this channel on the Network page can be sent to its device.
    pub fn can_rename(&self, key: &str) -> bool {
        self.labelled(key).is_some()
    }

    /// Give a Videohub port its new label (a rename on the Network page).
    pub fn rename(&self, key: &str, name: &str) -> Result<(), String> {
        const GONE: &str = "The Videohub is not connected, so its label was not changed.";
        let Some((hub, kind, n)) = self.labelled(key) else { return Err(GONE.to_owned()) };
        let label = clean_label(&json!(name));
        let ports = hub.read(|w| if kind == "input" { w.state.inputs } else { w.state.outputs });
        if label.is_empty() || !(0..ports).contains(&n) {
            return Err("The Videohub has no such port, or the name is empty.".to_owned());
        }
        let sent = videohub::labels_text(kind, &std::collections::BTreeMap::from([(n, label)])).is_some_and(|t| hub.send_text(&t));
        if sent { Ok(()) } else { Err(GONE.to_owned()) }
    }

    /// Send routes the router would take; leave out any output another control surface holds. `(sent, left out)`
    pub fn route(&self, dev: &Device, pairs: &std::collections::BTreeMap<i64, i64>) -> (usize, usize) {
        let Some(c) = self.hub(dev) else { return (0, pairs.len()) };
        let ok: std::collections::BTreeMap<i64, i64> = c.read(|w| pairs.iter().filter(|(o, i)| (0..w.state.outputs).contains(*o) && (0..w.state.inputs).contains(*i) && w.can_route(**o)).map(|(o, i)| (*o, *i)).collect());
        if let Some(text) = videohub::route_text(&ok) {
            if !c.send_text(&text) {
                return (0, pairs.len());
            }
        }
        (ok.len(), pairs.len() - ok.len())
    }

    /// The mix effects and downstream keyers a switcher has.
    pub fn limits(&self, dev: Option<&Device>) -> (i64, i64) {
        match dev.and_then(Device::atem) {
            Some(c) => {
                let st = c.state();
                (i64::from(st.mix_effects), i64::from(st.downstream_keyers))
            }
            None => (0, 0),
        }
    }
}

/// What core's routes ask of this module (#544): a Videohub output takes one input.
struct HubRoutes(Weak<Service>);

struct Output {
    service: Arc<Service>,
    device: Arc<Device>,
    hub: Arc<Hub>,
    number: i64,
}

impl HubRoutes {
    /// The connected hub of a channel end `<device id>:vout<n>`.
    fn output(&self, end: &Value) -> Option<Output> {
        let service = self.0.upgrade()?;
        let (id, tail) = end["key"].as_str()?.rsplit_once(':')?;
        let number = tail.strip_prefix("vout")?.parse().ok()?;
        let device = service.device_by_id(id)?;
        let hub = service.hub(&device)?;
        Some(Output { service, device, hub, number })
    }
}

impl RouteProvider for HubRoutes {
    fn exclusive(&self) -> bool {
        true
    }

    fn gain(&self) -> bool {
        false
    }

    fn permission(&self) -> Option<String> {
        Some("blackmagic.control".to_owned())
    }

    fn apply<'a>(&'a self, end: &'a Value, wanted: &'a [WantedSource]) -> BoxFuture<'a, String> {
        Box::pin(async move {
            let Some(Output { service, device, hub, number: n }) = self.output(end) else { return "The Videohub is not connected.".to_owned() };
            if wanted.is_empty() {
                return "A Videohub always shows an input, so it is left as it is.".to_owned();
            }
            let prefix = format!("{}:vin", device.id());
            let input = wanted.iter().flat_map(|w| &w.ends).filter(|e| e["provider"] == json!(KEY)).find_map(|e| e["key"].as_str()?.strip_prefix(&prefix)?.parse::<i64>().ok());
            let Some(input) = input else { return "That source is not an input of this Videohub.".to_owned() };
            if !hub.read(|w| w.can_route(n)) {
                return "Another control surface has locked that output.".to_owned();
            }
            if !(0..hub.read(|w| w.state.outputs)).contains(&n) || !(0..hub.read(|w| w.state.inputs)).contains(&input) {
                return "The Videohub did not take that route.".to_owned();
            }
            drop(service);
            let Some(text) = videohub::route_text(&std::collections::BTreeMap::from([(n, input)])) else { return String::new() };
            if hub.send_asking(&text).await.is_err() { "The Videohub did not take that route.".to_owned() } else { String::new() }
        })
    }

    fn read<'a>(&'a self, end: &'a Value) -> BoxFuture<'a, Option<Vec<ReadSource>>> {
        Box::pin(async move {
            let Output { device, hub, number: n, .. } = self.output(end)?;
            let id = device.id();
            let (ready, input) = hub.read(|w| (!w.state.routing.is_empty(), w.state.routing.get(&n).copied()));
            ready.then(|| input.map(|i| ReadSource { provider: None, key: book::input_key(&id, i), gain_db: None }).into_iter().collect())
        })
    }
}

/// The snapshot with the device's automatic drawing and its faces (what it reports decides the connectors it has).
fn faced(mut out: Value) -> Value {
    out["auto_drawing"] = json!(drawings::auto(out["kind"].as_str().unwrap_or(""), out["product"].as_str().unwrap_or(""), out["model"].as_str().unwrap_or("")));
    out["face"] = drawings::spec(&out);
    out
}

/// The video channels a device has: a switcher's inputs and a Videohub's inputs (sources) and outputs (destinations). The key is the device id and the
/// device's own number, so a rename on the device keeps the channel.
fn video_channels(out: &Value) -> Vec<Value> {
    let id = out["id"].as_str().unwrap_or("");
    if out["kind"] == json!("atem") {
        return out["inputs"].as_array().into_iter().flatten().map(|i| json!({"key": format!("{id}:in{}", i["id"]), "kind": "video", "direction": "source", "number": i["id"], "gear_name": i["name"]})).collect();
    }
    let hub = &out["videohub"];
    let mut v: Vec<Value> = hub["inputs"].as_array().into_iter().flatten().map(|i| json!({"key": format!("{id}:vin{}", i["n"]), "kind": "video", "direction": "source", "number": i["n"].as_i64().unwrap_or(0) + 1, "gear_name": i["label"]})).collect();
    v.extend(hub["outputs"].as_array().into_iter().flatten().map(|o| json!({"key": format!("{id}:vout{}", o["n"]), "kind": "video", "direction": "destination", "number": o["n"].as_i64().unwrap_or(0) + 1, "gear_name": o["label"]})));
    v
}

//! The Network page (#767): `app/main.py`'s `/api/admin/network`, `map*`, `cables*`, `classes*` and `ports*` (`channels*` is in
//! `audio`), on `relay_show::gear` and `relay_show::netmap`. A module's devices, connectors and channels are asked for by name
//! (`gear.<id>`).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{Path, RawQuery, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use relay_audio::routing::Routing;
use relay_audio::Channels;
use relay_core::caps::{GearFeed, GearRename, TraceSource, GEAR_RENAME_PREFIX, TRACE_PREFIX};
use relay_core::future::BoxFuture;
use relay_core::module::Host;
use relay_core::Registry as Modules;
use relay_show::gear::{self, Registry};
use relay_show::netmap::{self, Source};
use relay_show::screens::{Error, Screens};
use relay_show::trace::{Edge, Graph, Node, Side};
use serde_json::{json, Map, Value};

use crate::accounts::{detail, Accounts, Caller};
use crate::mdnsscan::Found;
use crate::netinfo::{self, Port};
use crate::netroute::{self, Class, Policy};
use crate::schedules_routes::body_of;
use crate::serve::{Conn, LocalIp};
use crate::system_routes::SharedServing;

/// How often what the modules say about their gear is written down.
pub const SYNC_EVERY: Duration = Duration::from_secs(5);
const SCAN: Duration = Duration::from_secs(2);
/// How long the page waits for an older map to be read again before it gets the last one. The read is normally much quicker.
const PAGE_WAIT: Duration = Duration::from_millis(500);

/// Listens on these local addresses for devices that announce NDI or Dante.
pub type Scan = Arc<dyn Fn(Vec<String>) -> BoxFuture<'static, Vec<Found>> + Send + Sync>;

/// How long what was read is used again.
#[derive(Clone, Copy)]
pub struct Ages {
    pub map: Duration,
    /// The alert watcher reads the map every few seconds, and a search each time would fill a service with multicast.
    pub scan: Duration,
}

impl Default for Ages {
    fn default() -> Self {
        Self { map: Duration::from_secs(8), scan: Duration::from_secs(60) }
    }
}

/// The search the server uses. It takes at least [`SCAN`].
pub fn mdns() -> Scan {
    Arc::new(|ips| Box::pin(async move { crate::mdnsscan::scan(&ips, SCAN).await }))
}

const RELAY_KEY: &str = "relay:this";
const NOT_VALID: &str = "That request is not valid.";

pub struct Network {
    pub acc: Arc<Accounts>,
    pub host: Host,
    pub modules: Arc<Modules>,
    pub gear: Arc<Registry>,
    pub places: Screens,
    pub settings: Arc<relay_config::Settings>,
    pub channels: Option<Arc<Channels>>,
    /// Core's routes, for the signal path; they come with the audio bus.
    pub routing: Option<Arc<Routing>>,
    /// How to listen for NDI and Dante announcements; `None` does not (most tests have no network to ask).
    pub scan: Option<Scan>,
    pub ages: Ages,
    /// Where the server's listeners answer now and what its modules were told.
    pub serving: SharedServing,
}

#[derive(Default)]
struct Cache {
    /// The last map read and when that read began.
    map: Option<(Instant, Value)>,
    /// Source id to when and what it last said.
    last: HashMap<String, (f64, Vec<Value>)>,
    /// What the last mDNS search found and when it began.
    scan: Option<(Instant, Vec<Value>)>,
    /// The network alert raised here: its button, and which alert it was when the board says.
    raised: Option<(String, Option<String>)>,
}

pub struct Ctx {
    pub(crate) n: Network,
    cache: Mutex<Cache>,
    /// One change to routes, labels or places at a time.
    write: tokio::sync::Mutex<()>,
    /// One mDNS search at a time, one read of the map, and one refresh behind the page's back. Whoever waited for one uses what it got.
    scanning: tokio::sync::Mutex<()>,
    reading: tokio::sync::Mutex<()>,
    refreshing: Arc<tokio::sync::Mutex<()>>,
    /// Changes when a map was read.
    read: tokio::sync::watch::Sender<()>,
}

type St = State<Arc<Ctx>>;
/// The gear registry as one answer reads it: each record with its keys, and the ports by gear.
type GearTables = (Vec<(gear::Gear, Vec<String>)>, BTreeMap<i64, Vec<gear::Port>>);
type Peer = Option<axum::Extension<Conn>>;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn epoch() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

pub(crate) fn said(status: u16, sentence: &str) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST), Json(json!({"error": sentence}))).into_response()
}

/// A database that cannot be read or written: the fixed sentence for what was being done.
pub(crate) fn failed(e: Error, status: u16, what: &str) -> Response {
    match e {
        Error::Refused(key) => said(status, gear::sentence(key)),
        Error::Unavailable(why) => {
            tracing::error!("the database could not be used: {why}");
            said(503, &format!("The database is down, so {what} right now."))
        }
    }
}

pub(crate) async fn guard(ctx: &Ctx, conn: Peer, headers: &HeaderMap, perm: &'static str) -> Result<Caller, Response> {
    ctx.n.acc.caller(headers, conn.map(|c| c.0), Some(perm)).await
}

pub(crate) async fn manage(ctx: &Ctx, conn: Peer, headers: &HeaderMap) -> Result<Caller, Response> {
    guard(ctx, conn, headers, "network.manage").await
}

impl Ctx {
    pub(crate) fn raised(&self) -> Option<(String, Option<String>)> {
        lock(&self.cache).raised.clone()
    }

    pub(crate) fn set_raised(&self, raised: Option<(String, Option<String>)>) {
        lock(&self.cache).raised = raised;
    }

    fn network_cfg(&self) -> Value {
        let _ = self.n.modules.config().reload();
        self.n.modules.config().get("network").unwrap_or(Value::Null)
    }

    fn classes(&self) -> Vec<Class> {
        netroute::classes(&self.n.modules)
    }

    fn resolve(&self, class: &Class, network: &Value, ports: &[Port]) -> netroute::Resolved {
        netroute::resolve(class.id, class.label, class.default_policy(), network, ports)
    }

    // -- this computer's ports (core ports) ---------------------------------------------------------------
    async fn relay_gear(&self) -> Result<i64, Error> {
        match self.n.gear.by_key(RELAY_KEY).await? {
            Some(g) => Ok(g.id),
            None => Ok(self.n.gear.adopt(&[RELAY_KEY.to_owned()], "This Relay computer", "relay", "", false).await?.id),
        }
    }

    /// This computer's hardware network ports as core ports. A virtual one is kept only while a route uses it.
    async fn remember_ports(&self, ports: &[Port]) -> Result<(), Error> {
        let gid = self.relay_gear().await?;
        let network = self.network_cfg();
        let routed: Vec<String> = network["routes"].as_object().into_iter().flatten().filter_map(|(_, r)| netroute::route_key(r)).collect();
        let have = self.n.gear.ports_of(gid).await?;
        netroute::remember_names(have.iter().map(|h| (h.key.clone(), if h.name.is_empty() { h.gear_name.clone() } else { h.name.clone() })));
        let show: Vec<gear::Reported> = ports
            .iter()
            .filter(|p| netroute::route_key(&json!(p.id)).is_some() && (!p.virtual_ || routed.contains(&p.id) || have.iter().any(|h| h.key == p.id)))
            .map(|p| gear::Reported {
                key: p.id.clone(),
                kind: if p.kind() == "ethernet" { "eth" } else { "other" }.to_owned(),
                direction: "both".to_owned(),
                gear_name: if p.friendly_name.is_empty() { p.name.clone() } else { p.friendly_name.clone() },
                link_up: p.up,
                ..gear::Reported::default()
            })
            .collect();
        self.n.gear.ports_sync(gid, &show).await
    }

    // -- what the modules say --------------------------------------------------------------------------------
    fn feed(&self, module: &str) -> Option<Arc<GearFeed>> {
        self.n.host.using::<GearFeed>(&format!("gear.{module}"))
    }

    /// Write down the connectors and channels every running module reports, and this computer's ports.
    pub async fn sync_gear(&self) {
        if let Err(e) = self.remember_ports(&netinfo::listed().await).await {
            tracing::warn!("this computer's network ports were not recorded: {e:?}");
        }
        for module in self.n.modules.ids() {
            let Some(got) = self.feed(module).and_then(|f| (f.0)()) else { continue };
            if let Err(e) = self.record(module, &got).await {
                tracing::warn!("{module}'s gear was not recorded: {e:?}");
            }
        }
    }

    async fn record(&self, module: &str, got: &Value) -> Result<(), Error> {
        let mut known: HashMap<String, i64> = HashMap::new();
        for group in got["ports"].as_array().into_iter().flatten() {
            let Some(key) = group["key"].as_str() else { continue };
            let gid = if let Some(g) = self.n.gear.by_key(key).await? {
                g.id
            } else {
                let text = |k: &str| group[k].as_str().unwrap_or("");
                self.n.gear.adopt(&[key.to_owned()], text("name"), text("kind"), text("model"), true).await?.id
            };
            known.insert(key.to_owned(), gid);
            let items: Vec<gear::Reported> = group["items"].as_array().into_iter().flatten().filter_map(gear::Reported::from_json).collect();
            self.n.gear.ports_sync(gid, &items).await?;
        }
        let Some(channels) = &self.n.channels else { return Ok(()) };
        for group in got["channels"].as_array().into_iter().flatten() {
            let Some(items) = group["items"].as_array() else { continue };
            // A group naming gear that no ports group did (a sound desk) makes that gear, joined to the box at its `device` address. A name that
            // cannot be gear leaves the group unrecorded, so what its channels already point at is kept.
            let gid = match group["key"].as_str() {
                None => None,
                Some(key) => if let Some(id) = known.get(key) { Some(*id) } else {
                    let mut keys = vec![key.to_owned()];
                    keys.extend(netmap::clean_device(&group["device"]).iter().flat_map(netmap::device_keys));
                    let text = |k: &str| group[k].as_str().unwrap_or("");
                    match self.n.gear.adopt(&keys, text("name"), text("kind"), text("model"), true).await {
                        Ok(g) => Some(g.id),
                        Err(Error::Refused(_)) => continue,
                        Err(e) => return Err(e),
                    }
                },
            };
            let within = group["within"].as_str().or(group["key"].as_str().map(|_| "")).unwrap_or("");
            // A group with its gear's key and no prefix holds that device's channels, whose keys start with its id.
            let within = match (within, group["key"].as_str().and_then(|k| k.split_once(':'))) {
                ("", Some((_, id))) => format!("{id}:"),
                _ => within.to_owned(),
            };
            if channels.sync(module, items, gid, &within).await.is_err() {
                tracing::warn!("{module}'s channels were not recorded");
            }
        }
        Ok(())
    }

    // -- the map ----------------------------------------------------------------------------------------------
    /// The map for work that needs a current one: it waits for the search when the last is old, and for one that began just now with
    /// `force`.
    pub(crate) async fn snapshot(&self, force: bool) -> Result<Value, Error> {
        let asked = Instant::now();
        let held = lock(&self.cache).map.clone().filter(|(began, _)| !force && began.elapsed() < self.n.ages.map);
        if let Some((_, map)) = held {
            return self.labelled(map).await;
        }
        self.search(|began| if force { began >= asked } else { began.elapsed() < self.n.ages.scan }).await;
        let searched = Instant::now();
        let map = self.read_map(|began| if force { began >= searched } else { began.elapsed() < self.n.ages.map }).await;
        self.labelled(map).await
    }

    /// The map for the page, which never waits for the search: a new one when it is read quickly, else the last one. Only the very
    /// first waits for all of it, since there is nothing to show yet. What an operator typed is always current ([`Self::labelled`]).
    async fn page_map(self: &Arc<Self>) -> Result<Value, Error> {
        let last = || lock(&self.cache).map.clone();
        let Some((began, map)) = last() else { return self.snapshot(false).await };
        if began.elapsed() < self.n.ages.map {
            return self.labelled(map).await;
        }
        let mut read = self.read.subscribe();
        self.refresh();
        let _ = tokio::time::timeout(PAGE_WAIT, read.changed()).await;
        self.labelled(last().map_or(map, |(_, newer)| newer)).await
    }

    /// Read the map again in the background, and once more after a search when the last one is old. Nothing when that is already going on.
    fn refresh(self: &Arc<Self>) {
        let Ok(one) = Arc::clone(&self.refreshing).try_lock_owned() else { return };
        let ctx = Arc::clone(self);
        tokio::spawn(async move {
            let _one = one;
            let ages = ctx.n.ages;
            ctx.read_map(|began| began.elapsed() < ages.map).await;
            if ctx.search(|began| began.elapsed() < ages.scan).await {
                let searched = Instant::now();
                ctx.read_map(|began| began >= searched).await;
            }
        });
    }

    /// Search for devices that announce themselves, unless the last search began at a time that will do. Says whether it searched.
    async fn search(&self, will_do: impl Fn(Instant) -> bool) -> bool {
        let Some(scan) = &self.n.scan else { return false };
        let _one = self.scanning.lock().await;
        if lock(&self.cache).scan.as_ref().is_some_and(|(began, _)| will_do(*began)) {
            return false;
        }
        let began = Instant::now();
        let found = scan(addresses(&netinfo::listed().await)).await;
        let devices: Vec<Value> = found
            .iter()
            .map(|f| {
                let ndi = f.service.starts_with("_ndi.");
                let dante = f.service.starts_with("_netaudio");
                json!({"ips": f.ips.iter().filter(|i| !i.contains(':')).collect::<Vec<_>>(), "host": f.host, "name": if ndi { f.label() } else { "" },
                       "ndi": ndi.then_some(true), "dante": dante.then_some(true), "identified_by": [format!("mDNS {}", f.service.split('.').next().unwrap_or(""))]})
            })
            .collect();
        lock(&self.cache).scan = Some((began, devices));
        true
    }

    /// Ask every source for its devices, with what the last search found, unless the last read began at a time that will do.
    async fn read_map(&self, will_do: impl Fn(Instant) -> bool) -> Value {
        let _one = self.reading.lock().await;
        if let Some((_, map)) = lock(&self.cache).map.clone().filter(|(began, _)| will_do(*began)) {
            return map;
        }
        let began = Instant::now();
        let now = epoch();
        let ports = netinfo::listed().await;
        let real: Vec<&Port> = ports.iter().filter(|p| !p.virtual_ && !p.ipv4.is_empty()).collect();
        let known = speeds().await;
        let relay_ports: Vec<Value> = real.iter().map(|p| port_json(p, &known)).collect();
        struct Row {
            id: String,
            label: String,
            kind: &'static str,
            on: bool,
            adds: String,
            error: String,
            devices: Vec<Value>,
            at: Option<f64>,
            stale: Option<u64>,
        }
        let row = |id: &str, label: &str, kind, on, adds: &str, devices| Row { id: id.into(), label: label.into(), kind, on, adds: adds.into(), error: String::new(), devices, at: None, stale: None };
        let mut sources = Vec::new();
        for module in self.n.modules.modules() {
            let adds = module.network_map_adds();
            if adds.is_empty() {
                continue;
            }
            let id = module.manifest().id;
            let on = self.n.modules.enabled(id);
            let got = if on { self.feed(id).and_then(|f| (f.0)()) } else { None };
            // On with nothing to say (restarting, or its first read is not done) is not "no devices": the last list stands.
            let silent = on && got.is_none();
            let devices = got.and_then(|g| g["devices"].as_array().cloned()).unwrap_or_default().into_iter().filter(Value::is_object).collect();
            let mut source = row(id, module.manifest().name, "module", on, adds, devices);
            if silent {
                "It is not reporting right now.".clone_into(&mut source.error);
            }
            sources.push(source);
        }
        let own = json!({"name": "This Relay computer", "kind": "relay", "ips": addresses(&ports), "tags": ["Relay"], "identified_by": []});
        sources.push(row("relay", "Relay", "core", true, "This computer and its network ports.", vec![own]));
        let devices = lock(&self.cache).scan.as_ref().map_or_default(|(_, d)| d.clone());
        sources.push(row("discovery", "Discovery (mDNS)", "core", true, "NDI and Dante devices that announce themselves on Relay's networks.", devices));
        {
            let mut cache = lock(&self.cache);
            for s in &mut sources {
                if s.on && s.error.is_empty() {
                    cache.last.insert(s.id.clone(), (now, s.devices.clone()));
                    s.at = Some(now);
                } else if let Some((at, devices)) = cache.last.get(&s.id).filter(|_| s.on) {
                    (s.at, s.devices, s.stale) = (Some(*at), devices.clone(), Some((now - at).max(0.0) as u64));
                }
            }
        }
        let live: Vec<Source> = sources.iter().filter(|s| s.on).map(|s| Source { id: s.id.clone(), label: s.label.clone(), stale: s.stale, devices: s.devices.clone() }).collect();
        let mut devices = netmap::merge(&live);
        let nets: Vec<(String, Vec<String>)> = real.iter().map(|p| (p.id.clone(), p.ipv4.clone())).collect();
        netmap::assign_ports(&mut devices, &nets);
        let reporting: Vec<String> = sources.iter().filter(|s| s.on && s.kind == "module" && s.error.is_empty() && s.stale.is_none()).map(|s| s.id.clone()).collect();
        if let Err(e) = self.adopt_devices(&devices, &reporting).await {
            tracing::warn!("network map: gear was not recorded: {e:?}");
        }
        let has_switch = devices.iter().any(|d| d["kind"].as_str().is_some_and(|k| netmap::SWITCHES.contains(&k)));
        let shown: Vec<Value> = sources
            .iter()
            .map(|s| json!({"id": s.id, "label": s.label, "kind": s.kind, "on": s.on, "adds": s.adds, "error": s.error, "at": s.at, "stale": s.stale, "count": s.devices.len()}))
            .collect();
        let map = json!({"generated_at": now, "devices": devices, "relay_ports": relay_ports, "sources": shown, "has_switch_source": has_switch});
        lock(&self.cache).map = Some((began, map.clone()));
        self.read.send_replace(());
        map
    }

    /// Every device heard from just now is gear, a switch's ports are its core ports, and the cables the modules in `live`
    /// report (a device on a switch port) are core cables.
    async fn adopt_devices(&self, devices: &[Value], live: &[String]) -> Result<(), Error> {
        for d in devices {
            let keys = netmap::device_keys(d);
            // Gear is not marked heard from on an old read, or when every source that knows it only remembers it.
            let gone = d["missed_by"].as_array().is_some_and(|m| !m.is_empty() && d["seen_by"].as_array().is_some_and(|s| s.len() == m.len()));
            if keys.is_empty() || gone || d["stale_by"].as_array().is_some_and(|s| !s.is_empty()) {
                continue;
            }
            let kind = d["kind"].as_str().unwrap_or("");
            let kind = if d["dante"] == json!(true) && matches!(kind, "av" | "client" | "other") { "dante" } else { kind };
            match self.n.gear.adopt(&keys, d["name"].as_str().unwrap_or(""), kind, d["model"].as_str().unwrap_or(""), true).await {
                Ok(g) => {
                    let reported = netmap::reported_ports(d);
                    if netmap::SWITCHES.contains(&d["kind"].as_str().unwrap_or("")) && !reported.is_empty() {
                        self.n.gear.ports_sync(g.id, &reported).await?;
                    }
                }
                Err(Error::Refused(_)) => tracing::warn!("network map: too much gear to keep another"),
                Err(e) => return Err(e),
            }
        }
        if live.is_empty() {
            return Ok(());
        }
        let every = self.n.gear.by_keys().await?;
        let by_id: HashMap<&str, &Value> = devices.iter().filter_map(|d| Some((d["id"].as_str()?, d))).collect();
        let mut found: BTreeMap<&str, Vec<(i64, i64)>> = live.iter().map(|s| (s.as_str(), Vec::new())).collect();
        let gear_of = |d: &Value| netmap::device_keys(d).iter().find_map(|k| every.get(k).map(|g| g.id));
        for d in devices {
            let stale: Vec<&str> = d["stale_by"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let by = d["seen_by"].as_array().into_iter().flatten().filter_map(Value::as_str).find(|s| found.contains_key(s) && !stale.contains(s));
            let parent = d["parent"].as_str().and_then(|p| by_id.get(p));
            let (Some(by), Some(parent), Some(number)) = (by, parent, d["uplink_port"].as_i64()) else { continue };
            let (Some(up), Some(mine)) = (gear_of(parent), gear_of(d)) else { continue };
            // A switch whose source lists no ports (SNMP) still has the port a neighbour was heard on.
            let top = match self.n.gear.port_by_key(up, &number.to_string()).await? {
                Some(p) => p,
                None if parent["ports"].as_array().is_none_or(Vec::is_empty) => self.n.gear.port_adopt(up, &number.to_string(), "eth", "both", "", true).await?,
                None => continue,
            };
            // The port a device is cabled by: the one its source flags as the uplink when it lists ports, else its one network port.
            let own = if netmap::SWITCHES.contains(&d["kind"].as_str().unwrap_or("")) && d["ports"].as_array().is_some_and(|p| !p.is_empty()) {
                // A device that lists one port (an access point's network port) is cabled by it even when its source does not flag it.
                let listed: Vec<&Value> = d["ports"].as_array().into_iter().flatten().collect();
                let flagged = listed.iter().find(|p| p["uplink"] == json!(true)).or(if let [only] = listed.as_slice() { Some(only) } else { None });
                match flagged.and_then(|p| p["port"].as_i64()) {
                    Some(n) => self.n.gear.port_by_key(mine, &n.to_string()).await?,
                    None => None,
                }
            } else {
                Some(self.n.gear.port_adopt(mine, netmap::UPLINK_KEY, "eth", "both", "Ethernet", true).await?)
            };
            if let (Some(own), Some(list)) = (own, found.get_mut(by)) {
                list.push((top.id, own.id));
            }
        }
        for (by, pairs) in found {
            self.n.gear.cables_sync(by, &pairs).await?;
        }
        Ok(())
    }

    // -- what the operator adds -------------------------------------------------------------------------------
    /// The gear a map id names, made when Relay has not seen it yet.
    async fn gear_for(&self, map_id: &str) -> Result<Option<i64>, Error> {
        let Some(key) = netmap::id_key(map_id) else { return Ok(None) };
        Ok(Some(match self.n.gear.by_key(&key).await? {
            Some(g) => g.id,
            None => self.n.gear.adopt(&[key], "", "", "", false).await?.id,
        }))
    }

    /// The core port a page key `<switch id>#<number>` names, made when Relay has not listed it yet.
    async fn port_for(&self, key: &str) -> Result<Option<i64>, Error> {
        let Some((switch, number)) = key.split_once('#') else { return Ok(None) };
        let (Some(gid), Ok(number)) = (self.gear_for(switch).await?, number.parse::<u32>()) else { return Ok(None) };
        let number = number.to_string();
        Ok(Some(match self.n.gear.port_by_key(gid, &number).await? {
            Some(p) => p.id,
            None => self.n.gear.port_adopt(gid, &number, "", "", "", false).await?.id,
        }))
    }

    /// A closet is a rack in a core place of the same name; gear goes in it top to bottom. Only what is named changes: gear in
    /// `unplaced` leaves its rack, and a rack in `removed` goes when nothing is left in it.
    async fn write_racks(&self, places: &[netmap::Place], unplaced: &[String], removed: &[String]) -> Result<(), Error> {
        let mut closets = Vec::new();
        for p in places {
            let place = match self.n.gear.rack_by_name(&p.name).await? {
                Some(_) => None,
                None => self.n.places.place_add(&p.name).await?["id"].as_i64(),
            };
            let mut gear = Vec::new();
            for id in &p.gear {
                gear.extend(self.gear_for(id).await?);
            }
            closets.push(gear::Closet { name: p.name.clone(), place, gear });
        }
        let mut out = Vec::new();
        for id in unplaced {
            out.extend(self.gear_for(id).await?);
        }
        self.n.gear.save_closets(&closets, &out, removed).await
    }

    /// Names, notes and closets saved in config before gear and ports move onto them, once.
    async fn import_legacy(&self) -> Result<(), Error> {
        let old = self.n.settings.get().ok().map_or_default(|v| v["network_map"].clone());
        let names = netmap::clean_labels(&old["names"], netmap::NAME_MAX, true);
        let notes = netmap::clean_labels(&old["notes"], netmap::NOTE_MAX, false);
        let places = netmap::clean_places(&old["places"]);
        if names.is_empty() && notes.is_empty() && places.is_empty() {
            return Ok(());
        }
        let done: Result<(), Error> = async {
            for (k, v) in &names {
                if let Some(g) = self.gear_for(k).await? {
                    self.n.gear.rename(g, v).await?;
                }
            }
            for (k, v) in &notes {
                if k.contains('#') {
                    if let Some(p) = self.port_for(k).await? {
                        self.n.gear.port_set_note(p, v).await?;
                    }
                } else if let Some(g) = self.gear_for(k).await? {
                    self.n.gear.set_notes(g, v).await?;
                }
            }
            self.write_racks(&places, &[], &[]).await
        }
        .await;
        match done {
            Err(Error::Unavailable(why)) => return Err(Error::Unavailable(why)),
            Err(e) => tracing::warn!("network map: could not move every saved name, note and closet onto gear: {e:?}"),
            Ok(()) => {}
        }
        let settings = Arc::clone(&self.n.settings);
        let empty = json!({"network_map": {"names": {}, "notes": {}, "places": []}});
        if !matches!(tokio::task::spawn_blocking(move || settings.save(&empty, &["network_map"]).is_ok()).await, Ok(true)) {
            tracing::warn!("network map: the old names could not be cleared from config");
        }
        Ok(())
    }

    /// Every gear record with its keys, and every port: read once and shared by all that one answer needs.
    async fn gear_tables(&self) -> Result<GearTables, Error> {
        Ok((self.n.gear.listing().await?, self.n.gear.all_ports().await?))
    }

    /// The names an operator typed, notes on gear and ports, and the racks with the gear in each.
    async fn stored(&self, (listing, ports): &GearTables) -> Result<(Map<String, Value>, Map<String, Value>, Vec<Value>), Error> {
        let (mut names, mut notes) = (Map::new(), Map::new());
        let mut ids: HashMap<i64, String> = HashMap::new();
        // The listing is in rack order already, so each rack's gear is top to bottom.
        let mut racked: HashMap<i64, Vec<i64>> = HashMap::new();
        for (g, keys) in listing {
            if let Some(rack) = g.rack_id {
                racked.entry(rack).or_default().push(g.id);
            }
            let id = netmap::map_id(keys);
            if id.is_empty() {
                continue;
            }
            ids.insert(g.id, id.clone());
            if g.named {
                names.insert(id.clone(), json!(g.name));
            }
            if !g.notes.is_empty() {
                notes.insert(id.clone(), json!(g.notes));
            }
            for p in ports.get(&g.id).into_iter().flatten() {
                if !p.note.is_empty() && !p.key.is_empty() && p.key.bytes().all(|b| b.is_ascii_digit()) {
                    notes.insert(format!("{id}#{}", p.key), json!(p.note));
                }
            }
        }
        let mut places = Vec::new();
        let mut seen = Vec::new();
        for (rack, name) in self.n.gear.racks().await? {
            if seen.contains(&name.to_lowercase()) {
                continue;
            }
            seen.push(name.to_lowercase());
            let gear: Vec<String> = racked.get(&rack).into_iter().flatten().filter_map(|g| ids.get(g).cloned()).collect();
            places.push(json!({"name": name, "gear": gear}));
        }
        Ok((names, notes, places))
    }

    async fn stored_json(&self) -> Result<Value, Error> {
        self.import_legacy().await?;
        let (names, notes, places) = self.stored(&self.gear_tables().await?).await?;
        Ok(json!({"names": names, "notes": notes, "places": places}))
    }

    /// Every core cable as the page draws it.
    async fn cable_rows(&self, listing: &[(gear::Gear, Vec<String>)]) -> Result<Vec<Value>, Error> {
        let gear: HashMap<i64, (&str, String)> = listing.iter().map(|(g, keys)| (g.id, (g.name.as_str(), netmap::map_id(keys)))).collect();
        let end = |p: &gear::Port| {
            let (name, device) = gear.get(&p.gear_id).cloned().unwrap_or_default();
            json!({"ref": gear::port_ref(p.id), "key": p.key, "shown": p.shown(), "gear": name, "gear_ref": gear::gear_ref(p.gear_id), "device": device})
        };
        Ok(self
            .n
            .gear
            .cables()
            .await?
            .iter()
            .map(|c| json!({"id": c.id, "ref": gear::cable_ref(c.id), "by": c.by, "reported": c.reported(), "note": c.note, "missing": c.missing, "a": end(&c.a), "b": end(&c.b)}))
            .collect())
    }

    /// Every cable, read afresh.
    async fn cables_now(&self) -> Result<Vec<Value>, Error> {
        self.cable_rows(&self.n.gear.listing().await?).await
    }

    /// The gear that has ports, each with its ports: what an operator picks from to record a cable.
    fn cabling_gear((listing, ports): &GearTables) -> Vec<Value> {
        listing
            .iter()
            .filter_map(|(g, _)| {
                let list = ports.get(&g.id)?;
                let list: Vec<Value> = list.iter().map(|p| json!({"ref": gear::port_ref(p.id), "key": p.key, "shown": p.shown(), "kind": p.kind, "missing": p.missing})).collect();
                Some(json!({"ref": gear::gear_ref(g.id), "name": g.name, "kind": g.kind, "ports": list}))
            })
            .collect()
    }

    /// The map with the operator's names applied (the device's own name kept in `own_name`), the notes and closets, and what
    /// needs a look. A copy: the cached map is left as the sources gave it.
    async fn labelled(&self, mut map: Value) -> Result<Value, Error> {
        self.import_legacy().await?;
        let tables = self.gear_tables().await?;
        let (names, notes, places) = self.stored(&tables).await?;
        let (listing, kept) = &tables;
        let every: HashMap<&str, &gear::Gear> = listing.iter().flat_map(|(g, keys)| keys.iter().map(move |k| (k.as_str(), g))).collect();
        let mut devices = map["devices"].as_array().cloned().unwrap_or_default();
        for d in &mut devices {
            let keys = netmap::device_keys(d);
            let switch = netmap::SWITCHES.contains(&d["kind"].as_str().unwrap_or(""));
            d["own_name"] = d["name"].clone();
            if let Some(named) = keys.iter().find_map(|k| every.get(k.as_str()).filter(|g| g.named)) {
                d["name"] = json!(named.name);
            }
            let rows = keys.iter().find_map(|k| every.get(k.as_str())).and_then(|g| kept.get(&g.id)).filter(|_| switch);
            if let Some(rows) = rows.filter(|r| !r.is_empty()) {
                d["ports"] = Value::Array(netmap::drawn_ports(&d["ports"], rows));
            }
        }
        let issues = netmap::issues(&devices, map["sources"].as_array().map_or(&[], Vec::as_slice));
        map["devices"] = Value::Array(devices);
        map["names"] = Value::Object(names);
        map["notes"] = Value::Object(notes);
        map["places"] = Value::Array(places);
        map["issues"] = Value::Array(issues);
        map["cables"] = Value::Array(self.cable_rows(listing).await?);
        Ok(map)
    }

    // -- the signal path (#821) -------------------------------------------------------------------------------
    /// Core's connectors, cables, channels and routes, and the hops of each module that is on and the caller may see, as one graph.
    async fn signal_graph(&self, who: &Caller) -> Result<Graph, Error> {
        /// Cables of these kinds carry the network or power, not one signal: what runs over a network is a route or a module's hop.
        const NOT_SIGNAL: [&str; 4] = ["eth", "sfp", "iec", "dc"];
        let mut graph = Graph::default();
        let listing = self.n.gear.listing().await?;
        let names: HashMap<i64, String> = listing.iter().map(|(g, _)| (g.id, g.name.clone())).collect();
        let by_key: HashMap<&str, i64> = listing.iter().flat_map(|(g, keys)| keys.iter().map(move |k| (k.as_str(), g.id))).collect();
        let on = |gear: i64| names.get(&gear).cloned().unwrap_or_default();

        let mut connectors: HashMap<(i64, String), String> = HashMap::new();
        // This computer's own ports are network adapters (`remember_ports`), whatever kind each says.
        let this_computer = self.relay_gear().await?;
        for (gear, ports) in self.n.gear.all_ports().await?.into_iter().filter(|(g, _)| *g != this_computer) {
            for p in ports.iter().filter(|p| !NOT_SIGNAL.contains(&p.kind.as_str())) {
                let id = gear::port_ref(p.id);
                let side = match p.direction.as_str() {
                    "in" => Side::Takes,
                    "out" => Side::Gives,
                    _ => Side::Unknown,
                };
                graph.node(&id, Node { name: p.shown().to_owned(), device: on(gear), side, connector: true });
                connectors.insert((gear, p.key.clone()), id);
            }
        }
        let cables = self.n.gear.cables().await?;
        let cables: Vec<_> = cables.iter().filter(|c| !self.n.modules.ids().contains(&c.by.as_str()) || self.n.modules.enabled(&c.by)).collect();
        for c in &cables {
            let (a, b) = (&c.a, &c.b);
            let forward = a.direction == "out" || b.direction == "in";
            let back = b.direction == "out" || a.direction == "in";
            let (from, to) = if back && !forward { (b, a) } else { (a, b) };
            // A cable somebody typed and one the gear reports, into the same input, cannot both be right.
            let clash = to.direction == "in" && cables.iter().any(|o| o.id != c.id && o.reported() != c.reported() && (o.a.id == to.id || o.b.id == to.id));
            let by = if c.reported() { format!("cable reported by {}", c.by) } else { "cable recorded by operator".to_owned() };
            let (state, why) = if c.missing {
                ("differs", "The gear no longer reports this cable.")
            } else if clash {
                ("differs", "The operator and the gear name different cables into this input.")
            } else {
                ("ok", "")
            };
            graph.edge(Edge { from: gear::port_ref(from.id), to: gear::port_ref(to.id), by, state: state.to_owned(), why: why.to_owned(), either: forward == back });
        }

        let mut ends: HashMap<(String, String), String> = HashMap::new();
        if let Some(channels) = &self.n.channels {
            // Without its table the list is what is left out, not the whole path.
            for c in channels.listing("").await.unwrap_or_default().into_iter().filter(|c| c.kind != "talk") {
                let id = c.reference();
                let device = c.ends.iter().find_map(|e| e.gear).map_or_else(|| c.providers.join(", "), on);
                let side = match c.direction.as_str() {
                    "destination" => Side::Takes,
                    "source" => Side::Gives,
                    _ => Side::Unknown,
                };
                graph.node(&id, Node { name: c.shown.clone(), device, side, connector: false });
                ends.extend(c.ends.iter().map(|e| ((e.provider.clone(), e.key.clone()), id.clone())));
            }
        }
        if let Some(routing) = &self.n.routing {
            for view in routing.listing("", None).await.unwrap_or_default() {
                route_edges(&mut graph, &view);
            }
        }

        for (_, source) in self.n.host.using_all::<TraceSource>(TRACE_PREFIX) {
            if !who.user.can(source.permission) {
                continue;
            }
            for hop in (source.hops)().await {
                let mut point = |p: &Value| -> Option<String> {
                    let pair = |k: &str| Some((p[k][0].as_str()?, p[k][1].as_str()?));
                    if let Some(id) = pair("end").and_then(|(provider, key)| ends.get(&(provider.to_owned(), key.to_owned()))) {
                        return Some(id.clone());
                    }
                    if let Some(id) = pair("port").and_then(|(gear, key)| connectors.get(&(*by_key.get(gear)?, key.to_owned()))) {
                        return Some(id.clone());
                    }
                    let id = format!("x:{}", p["id"].as_str()?);
                    let text = |k: &str| p[k].as_str().unwrap_or("").to_owned();
                    graph.node(&id, Node { name: text("name"), device: text("device"), ..Node::default() });
                    Some(id)
                };
                let (from, to) = (point(&hop["from"]), point(&hop["to"]));
                let text = |k: &str| hop[k].as_str().unwrap_or("").to_owned();
                if let (Some(from), Some(to)) = (from, to) {
                    graph.edge(Edge { from, to, by: text("by"), state: text("state"), why: text("why"), either: false });
                }
            }
        }
        Ok(graph)
    }

    // -- the traffic routes -----------------------------------------------------------------------------------
    /// Everything the Network page shows: every port seen, every class of core and of the modules that are on with its route,
    /// policy and status, and warnings.
    async fn overview(&self) -> Value {
        let network = self.network_cfg();
        let routes = network["routes"].as_object().cloned().unwrap_or_default();
        let ports = netinfo::listed().await;
        let on: Vec<Class> = self.classes().into_iter().filter(|c| c.owner.is_none_or(|o| self.n.modules.enabled(o))).collect();
        let stored: Vec<gear::Port> = match self.relay_gear().await {
            Ok(gid) => {
                if let Err(e) = self.remember_ports(&ports).await {
                    tracing::warn!("this computer's network ports were not recorded: {e:?}");
                }
                self.n.gear.ports_of(gid).await.unwrap_or_default()
            }
            Err(_) => Vec::new(),
        };
        let mut keys: Vec<String> = stored.iter().map(|r| r.key.clone()).collect();
        keys.extend(ports.iter().map(|p| p.id.clone()).filter(|id| !stored.iter().any(|r| &r.key == id)));
        let key_of = |class: &str| routes.get(class).and_then(netroute::route_key);
        let known = speeds().await;
        let mut port_rows = Vec::new();
        let mut by_key: HashMap<String, String> = HashMap::new();
        for key in keys {
            let now = ports.iter().find(|p| p.id == key);
            let row = stored.iter().find(|r| r.key == key);
            let mut base = now.map_or_else(|| json!({"id": key, "name": "", "friendly_name": row.map_or("", |r| r.gear_name.as_str()), "kind": "other", "ipv4": [], "up": null, "mac": null}), |p| port_json(p, &known));
            let id = row.map_or_else(|| key.clone(), |r| gear::port_ref(r.id));
            by_key.insert(key.clone(), id.clone());
            base["id"] = json!(id);
            base["present"] = json!(now.is_some());
            base["known"] = json!(row.is_some());
            base["note"] = json!(row.map_or("", |r| r.note.as_str()));
            base["relay_name"] = json!(row.map_or("", |r| r.name.as_str()));
            base["classes"] = json!(on.iter().filter(|c| key_of(c.id).as_deref() == Some(key.as_str())).map(|c| c.id).collect::<Vec<_>>());
            base["key"] = json!(key);
            port_rows.push(base);
        }
        let mut class_rows = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        for c in &on {
            let r = self.resolve(c, &network, &ports);
            let port = ports.iter().find(|p| Some(&p.id) == r.port_id.as_ref());
            let (chip, sentence) = if !r.routed() {
                ("default", "Uses the system's default network.".to_owned())
            } else if r.fallback {
                ("fallback", r.reason.clone())
            } else if !r.available {
                (if port.is_none() { "missing" } else { "down" }, r.reason.clone())
            } else {
                let moving = r.address.as_deref().and_then(|a| changed(&self.n.serving, c.id, c.owner, a));
                moving.map_or(("ok", String::new()), |why| ("changed", why))
            };
            let chosen = routes.get(c.id).and_then(|v| v["port"].as_str()).filter(|p| gear::port_id(p).is_some()).map(str::to_owned).or_else(|| key_of(c.id).and_then(|k| by_key.get(&k).cloned()));
            let has_test = c.owner.is_some_and(|o| self.n.modules.modules().iter().any(|m| m.manifest().id == o && m.has_test()));
            class_rows.push(json!({"id": c.id, "label": c.label, "owner": c.owner_name, "module": c.owner, "media": c.media, "exclusive": c.exclusive,
                "port_id": chosen, "policy": policy_name(r.policy), "default_policy": policy_name(c.default_policy()), "policies": c.policies(), "status": chip, "detail": sentence,
                "address": r.address, "has_module_test": has_test}));
            if r.routed() && port.is_some_and(|p| p.link_local_only) {
                let name = port.map_or("", |p| if p.friendly_name.is_empty() { &p.name } else { &p.friendly_name });
                warnings.push(format!("{} is on {name}, which has only a self-assigned (169.254) address: only devices on that same network without DHCP can reach it.", c.label));
            }
            if r.routed() && !r.fallback {
                warnings.extend(crate::netsock::notes(&r, &ports));
            }
        }
        let called = |p: &Port| if p.friendly_name.is_empty() { p.name.clone() } else { p.friendly_name.clone() };
        for (a, b, net) in netroute::overlapping(&ports) {
            warnings.push(format!("{} and {} are both on {net}: this computer cannot reliably choose between them. Put them on different networks.", called(&ports[a]), called(&ports[b])));
        }
        for p in ports.iter().filter(|p| p.ipv4.is_empty() && p.up != Some(false) && !p.virtual_) {
            warnings.push(format!("{} is connected but has no address.", called(p)));
        }
        let mut seen = std::collections::HashSet::new();
        warnings.retain(|w| seen.insert(w.clone()));
        let notices: Vec<String> = netroute::route_problems(&routes, &self.classes()).into_values().collect();
        json!({"ports": port_rows, "classes": class_rows, "warnings": warnings, "notices": notices, "policies": ["strict", "fallback"]})
    }

    /// The route to a port the page picked: a core port ref of this computer, or the id of an adapter connected now.
    async fn chosen(&self, port: &str, ports: &[Port]) -> Result<Value, Response> {
        let down = |e: Error| {
            tracing::error!("a route was not changed: {e:?}");
            said(409, "The database is down, so routes cannot be changed right now.")
        };
        let gid = self.relay_gear().await.map_err(down)?;
        let row = match gear::port_id(port) {
            Some(id) => self.n.gear.port(id).await.map_err(down)?,
            None => match self.n.gear.port_by_key(gid, port).await.map_err(down)? {
                Some(row) => Some(row),
                None if ports.iter().any(|p| p.id == port) => {
                    self.remember_ports(ports).await.map_err(down)?;
                    let found = self.n.gear.port_by_key(gid, port).await.map_err(down)?;
                    match found {
                        Some(row) => Some(row),
                        None => Some(self.n.gear.port_adopt(gid, port, "other", "both", "", true).await.map_err(down)?),
                    }
                }
                None => None,
            },
        };
        match row.filter(|r| r.gear_id == gid) {
            Some(row) => Ok(json!({"port": gear::port_ref(row.id), "key": row.key})),
            None => Err(said(409, "Choose one of the network ports listed on this page.")),
        }
    }

    /// Route a class to a port (`None`: the system default) and set its policy. The listeners move and the modules are told on
    /// the server's next look.
    async fn change(&self, class: &str, port: Option<&str>, policy: Option<&str>, browsing_from: Option<&str>) -> Result<(Class, netroute::Resolved), Response> {
        let classes = self.classes();
        let found = classes.iter().find(|c| c.id == class).cloned().ok_or_else(|| said(409, "There is no such traffic."))?;
        let _one = self.write.lock().await;
        let network = self.network_cfg();
        let mut routes = network["routes"].as_object().cloned().unwrap_or_default();
        let mut policies = network["policy"].as_object().cloned().unwrap_or_default();
        let ports = netinfo::listed().await;
        match port.filter(|p| !p.is_empty()) {
            Some(p) => {
                routes.insert(class.to_owned(), self.chosen(p, &ports).await?);
            }
            None => {
                routes.remove(class);
            }
        }
        if let Some(policy) = policy {
            if Policy::parse(policy).is_none() {
                return Err(said(409, "Choose strict or use the default network."));
            }
            if !found.policies().contains(&policy) {
                return Err(said(409, "The link to the spare server always uses the default network when its port is missing. Otherwise both computers could be in charge."));
            }
            policies.insert(class.to_owned(), json!(policy));
        }
        if let Some(why) = netroute::route_problems(&routes, &classes).get(class) {
            return Err(said(409, why));
        }
        if let Some(from) = browsing_from.filter(|f| class == "crew" && !f.starts_with("127.")) {
            let policy = policies.get("crew").and_then(Value::as_str).and_then(Policy::parse).unwrap_or(found.default_policy());
            if let Some(hosts) = panel_hosts(routes.get("crew").and_then(netroute::route_key), policy, &ports) {
                if !hosts.iter().any(|h| h == from) {
                    return Err(said(409, &format!("This would take the operator panel off {from}, the address you are using. Make this change on this computer (https://127.0.0.1/admin) or from a browser on the new network.")));
                }
            }
        }
        let wanted = json!({"routes": routes, "policy": policies});
        if self.n.modules.config().update(|m| {
            m.insert("network".into(), wanted.clone());
        }).is_err() {
            return Err(detail(500, "The settings could not be saved."));
        }
        let resolved = self.resolve(&found, &wanted, &ports);
        Ok((found, resolved))
    }

    /// Forget a port of this computer that is not connected and carries no route.
    async fn forget(&self, port: &str) -> Result<(), Response> {
        let down = |e: Error| {
            tracing::error!("a port was not forgotten: {e:?}");
            said(409, "The database is down, so ports cannot be forgotten right now.")
        };
        let gid = self.relay_gear().await.map_err(down)?;
        let row = match gear::port_id(port) {
            Some(id) => self.n.gear.port(id).await.map_err(down)?,
            None => None,
        };
        let Some(row) = row.filter(|r| r.gear_id == gid) else { return Err(said(409, "Relay does not know that network port.")) };
        if netinfo::listed().await.iter().any(|p| p.id == row.key) {
            return Err(said(409, "That network port is connected; only one that is gone can be forgotten."));
        }
        if self.network_cfg()["routes"].as_object().into_iter().flatten().any(|(_, r)| netroute::route_key(r).as_deref() == Some(row.key.as_str())) {
            return Err(said(409, "Move the traffic on that network port elsewhere first."));
        }
        self.n.gear.port_delete(row.id).await.map_err(down)
    }
}

/// Why a routed class is not there yet: a listener of it still answers on the old address, or its module has not been told.
pub fn changed(serving: &SharedServing, class: &str, owner: Option<&str>, address: &str) -> Option<String> {
    let s = serving.read().unwrap_or_else(PoisonError::into_inner);
    if s.bound.iter().any(|(traffic, hosts)| traffic == class && !hosts.iter().any(|h| h == address)) {
        return Some(format!("{address} is new; Relay is moving its listener there."));
    }
    let told = s.told.get(owner.filter(|o| *o == class)?)?;
    (told.as_deref() != Some(address)).then(|| format!("{address} is new; the module is being told."))
}

fn policy_name(p: Policy) -> &'static str {
    match p {
        Policy::Strict => "strict",
        Policy::Fallback => "fallback",
    }
}

/// The addresses the operator panel would answer on with this crew route, or `None` for "as configured".
fn panel_hosts(port: Option<String>, policy: Policy, ports: &[Port]) -> Option<Vec<String>> {
    let id = port?;
    if let Some(p) = ports.iter().find(|p| p.id == id && p.up != Some(false) && !p.ipv4.is_empty()) {
        let mut hosts = p.addresses();
        hosts.push("127.0.0.1".into());
        return Some(hosts);
    }
    (policy == Policy::Strict).then(|| vec!["127.0.0.1".into()])
}

/// Every address of this computer's hardware ports.
fn addresses(ports: &[Port]) -> Vec<String> {
    ports.iter().filter(|p| !p.virtual_).flat_map(Port::addresses).collect()
}

async fn speeds() -> HashMap<String, u64> {
    tokio::task::spawn_blocking(netinfo::speeds).await.unwrap_or_default()
}

fn port_json(p: &Port, speeds: &HashMap<String, u64>) -> Value {
    json!({"id": p.id, "name": p.name, "friendly_name": p.friendly_name, "mac": p.mac, "ipv4": p.ipv4, "default_route": p.default_route,
           "up": p.up, "speed_mbps": speeds.get(&p.name), "kind": p.kind(), "virtual": p.virtual_, "vpn": p.vpn, "loopback": p.loopback,
           "link_local_only": p.link_local_only, "index": null})
}

/// The channel rename that goes to the gear itself, through the module that offers it.
struct ModuleGear(Host);

impl relay_audio::channels::Gear for ModuleGear {
    fn can_rename(&self, provider: &str, key: &str) -> bool {
        self.0.using::<GearRename>(&format!("{GEAR_RENAME_PREFIX}{provider}")).is_some_and(|g| (g.can)(key))
    }

    fn rename<'a>(&'a self, provider: &'a str, key: &'a str, name: &'a str) -> relay_audio::channels::Fut<'a, std::result::Result<(), ()>> {
        Box::pin(async move {
            let Some(g) = self.0.using::<GearRename>(&format!("{GEAR_RENAME_PREFIX}{provider}")) else { return Err(()) };
            let (key, name) = (key.to_owned(), name.to_owned());
            match tokio::task::spawn_blocking(move || (g.rename)(&key, &name)).await {
                Ok(Ok(())) => Ok(()),
                _ => Err(()),
            }
        })
    }
}

// ------------------------------------------------------------------------------------------------------------------ handlers
async fn overview(State(ctx): St, conn: Peer, here: Option<axum::Extension<LocalIp>>, req: Request) -> Response {
    if let Err(r) = guard(&ctx, conn, req.headers(), "network.view").await {
        return r;
    }
    let mut out = ctx.overview().await;
    out["browsing_from"] = json!(here.map(|h| h.0 .0.to_string()));
    Json(out).into_response()
}

async fn map(State(ctx): St, conn: Peer, RawQuery(query): RawQuery, req: Request) -> Response {
    if let Err(r) = guard(&ctx, conn, req.headers(), "network.view").await {
        return r;
    }
    let force = query.as_deref().unwrap_or("").split('&').any(|p| p.strip_prefix("refresh=").is_some_and(|v| v.parse::<i64>().is_ok_and(|n| n != 0)));
    match if force { ctx.snapshot(true).await } else { ctx.page_map().await } {
        Ok(v) => Json(v).into_response(),
        Err(e) => failed(e, 400, "the network map cannot be read"),
    }
}

/// A route as hops from each source to its destination, saying whether the gear agrees with what was asked for.
fn route_edges(graph: &mut Graph, view: &Value) {
    let Some(to) = view["destination"].as_str() else { return };
    let refs = |k: &str| -> Vec<String> { view[k].as_array().into_iter().flatten().filter_map(|s| s["ref"].as_str().map(str::to_owned)).collect() };
    let (wanted, actual) = (refs("wanted"), refs("actual"));
    let state = view["state"].as_str().unwrap_or("");
    let mut add = |from: &str, by: &str, state: &str, why: &str| {
        graph.edge(Edge { from: from.to_owned(), to: to.to_owned(), by: by.to_owned(), state: state.to_owned(), why: why.to_owned(), either: false });
    };
    match state {
        "wanted" => wanted.iter().for_each(|s| add(s, "route set in Relay", "unknown", "Nothing can ask the gear whether it is so.")),
        "differs" => {
            for s in &actual {
                let why = if wanted.contains(s) { "" } else { "Relay did not ask for this." };
                add(s, "route reported by gear", if why.is_empty() { "ok" } else { "differs" }, why);
            }
            for s in wanted.iter().filter(|s| !actual.contains(s)) {
                add(s, "route set in Relay", "differs", "Relay asked for this and the gear is not doing it.");
            }
        }
        _ => actual.iter().for_each(|s| add(s, "route reported by gear", "ok", "")),
    }
}

/// `?from=<id>` walks both ways from that point; without it, the points there are to pick.
async fn trace(State(ctx): St, conn: Peer, RawQuery(query): RawQuery, req: Request) -> Response {
    let who = match guard(&ctx, conn, req.headers(), "network.view").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let from = query.as_deref().unwrap_or("").split('&').find_map(|p| p.strip_prefix("from=")).map(percent_decoded);
    let graph = match ctx.signal_graph(&who).await {
        Ok(g) => g,
        Err(e) => return failed(e, 400, "the signal path cannot be read"),
    };
    let Some(from) = from else { return Json(json!({"points": graph.points()})).into_response() };
    match (graph.walk(&from, true), graph.walk(&from, false)) {
        (Some(upstream), Some(downstream)) => Json(json!({"upstream": upstream, "downstream": downstream})).into_response(),
        _ => said(404, "That point is no longer there. Pick it again."),
    }
}

/// `%XX` escapes as the bytes they stand for; anything else is kept as written.
fn percent_decoded(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = (bytes[i] == b'%').then(|| raw.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(escaped.unwrap_or(bytes[i]));
        i += if escaped.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn labels(State(ctx): St, conn: Peer, req: Request) -> Response {
    let who = match manage(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let body = match body_of(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let object = |v: &Value| match v {
        Value::Null => Ok(Map::new()),
        Value::Object(m) => Ok(m.clone()),
        _ => Err(()),
    };
    let (Ok(names), Ok(notes)) = (object(&body["names"]), object(&body["notes"])) else { return said(400, "names and notes must be objects") };
    let _one = ctx.write.lock().await;
    let saved: Result<Value, Error> = async {
        ctx.import_legacy().await?;
        for (k, v) in &names {
            if netmap::valid_id(k) && !k.contains('#') {
                if let Some(g) = ctx.gear_for(k).await? {
                    ctx.n.gear.rename(g, v.as_str().unwrap_or("")).await?;
                }
            }
        }
        for (k, v) in notes.iter().filter(|(k, _)| netmap::valid_id(k)) {
            let text: String = v.as_str().map_or_default(|s| s.trim().chars().take(netmap::NOTE_MAX).collect());
            if k.contains('#') {
                if let Some(p) = ctx.port_for(k).await? {
                    ctx.n.gear.port_set_note(p, &text).await?;
                }
            } else if let Some(g) = ctx.gear_for(k).await? {
                ctx.n.gear.set_notes(g, &text).await?;
            }
        }
        ctx.stored_json().await
    }
    .await;
    let saved = match saved {
        Ok(v) => v,
        Err(e) => return failed(e, 400, "names cannot be saved"),
    };
    let listed = |m: &Map<String, Value>| {
        let mut keys: Vec<&String> = m.keys().collect();
        keys.sort();
        keys.into_iter().take(20).cloned().collect::<Vec<_>>()
    };
    let summary = format!("Changed {} device names and {} notes on the network map", names.len(), notes.len());
    ctx.n.acc.record(&who, "network.labels", &summary, "", Some(json!({"names": listed(&names), "notes": listed(&notes)}))).await;
    Json(saved).into_response()
}

async fn places(State(ctx): St, conn: Peer, req: Request) -> Response {
    let who = match manage(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let body = match body_of(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    if !body["places"].is_array() {
        return said(400, "places must be a list");
    }
    let _one = ctx.write.lock().await;
    let saved: Result<Value, Error> = async {
        ctx.import_legacy().await?;
        // Removals are named: gear leaving its rack, and racks to drop. Nothing is inferred from what is not listed.
        let listed = |key: &str| body[key].as_array().into_iter().flatten().filter_map(Value::as_str).take(netmap::MAX_PLACED).map(str::to_owned).collect::<Vec<_>>();
        let unplaced: Vec<String> = listed("unplaced").into_iter().filter(|id| netmap::valid_id(id) && !id.contains('#')).collect();
        ctx.write_racks(&netmap::clean_places(&body["places"]), &unplaced, &listed("removed")).await?;
        ctx.stored_json().await
    }
    .await;
    let saved = match saved {
        Ok(v) => v,
        Err(e) => return failed(e, 400, "places cannot be saved"),
    };
    let names: Vec<Value> = saved["places"].as_array().into_iter().flatten().map(|p| p["name"].clone()).collect();
    ctx.n.acc.record(&who, "network.places", &format!("Set {} places for the network gear", names.len()), "", Some(json!({ "places": names }))).await;
    Json(saved).into_response()
}

async fn cables(State(ctx): St, conn: Peer, req: Request) -> Response {
    if let Err(r) = guard(&ctx, conn, req.headers(), "network.view").await {
        return r;
    }
    let read: Result<Value, Error> = async {
        let tables = ctx.gear_tables().await?;
        Ok(json!({"cables": ctx.cable_rows(&tables.0).await?, "gear": Ctx::cabling_gear(&tables)}))
    }
    .await;
    match read {
        Ok(v) => Json(v).into_response(),
        Err(e) => failed(e, 400, "cables cannot be read"),
    }
}

async fn cable_add(State(ctx): St, conn: Peer, req: Request) -> Response {
    let who = match manage(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let body = match body_of(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let end = |k: &str| body[k].as_str().and_then(gear::port_id);
    let (Some(a), Some(b)) = (end("a"), end("b")) else { return said(400, gear::sentence("no_port")) };
    let note = body["note"].as_str().unwrap_or("");
    let id = match ctx.n.gear.cable_add(a, b, note).await {
        Ok(id) => id,
        Err(e) => {
            let status = if e == Error::Refused("exists") { 409 } else { 400 };
            return failed(e, status, "cables cannot be saved");
        }
    };
    ctx.n.acc.record(&who, "network.cable_add", "Recorded a cable between two ports", "", Some(json!({"a": gear::port_ref(a), "b": gear::port_ref(b)}))).await;
    match ctx.cables_now().await {
        Ok(rows) => Json(json!({"cable": gear::cable_ref(id), "cables": rows})).into_response(),
        Err(e) => failed(e, 400, "cables cannot be read"),
    }
}

async fn cables_after(ctx: &Ctx) -> Response {
    match ctx.cables_now().await {
        Ok(rows) => Json(json!({ "cables": rows })).into_response(),
        Err(e) => failed(e, 400, "cables cannot be read"),
    }
}

async fn cable_note(State(ctx): St, Path(cid): Path<String>, conn: Peer, req: Request) -> Response {
    let who = match manage(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let Ok(cid) = cid.parse::<i64>() else { return detail(422, NOT_VALID) };
    let body = match body_of(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let text = match &body["text"] {
        Value::Null if body.get("text").is_none() => "",
        Value::String(s) if s.chars().count() <= gear::NOTE_MAX => s.as_str(),
        _ => return said(400, &format!("A note is up to {} characters.", gear::NOTE_MAX)),
    };
    if let Err(e) = ctx.n.gear.cable_set_note(cid, text).await {
        return failed(e, 404, "notes cannot be saved");
    }
    ctx.n.acc.record(&who, "network.cable_note", "Changed a note on a cable", &gear::cable_ref(cid), None).await;
    cables_after(&ctx).await
}

async fn cable_remove(State(ctx): St, Path(cid): Path<String>, conn: Peer, req: Request) -> Response {
    let who = match manage(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let Ok(cid) = cid.parse::<i64>() else { return detail(422, NOT_VALID) };
    if let Err(e) = ctx.n.gear.cable_remove(cid).await {
        let status = if e == Error::Refused("no_cable") { 404 } else { 409 };
        return failed(e, status, "cables cannot be removed");
    }
    ctx.n.acc.record(&who, "network.cable_remove", "Removed a cable between two ports", &gear::cable_ref(cid), None).await;
    cables_after(&ctx).await
}

async fn port_rename(State(ctx): St, Path(pid): Path<String>, conn: Peer, req: Request) -> Response {
    let who = match manage(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let Ok(pid) = pid.parse::<i64>() else { return detail(422, NOT_VALID) };
    let body = match body_of(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let name = match body.get("name") {
        None => "",
        Some(Value::String(s)) if s.chars().count() <= gear::NAME_MAX => s.as_str(),
        _ => return said(400, &format!("A name is up to {} characters.", gear::NAME_MAX)),
    };
    let row = match ctx.n.gear.port_rename(pid, name).await {
        Ok(()) => ctx.n.gear.port(pid).await,
        Err(e) => Err(e),
    };
    let row = match row {
        Ok(row) => row,
        Err(Error::Refused(_)) => return said(404, "That port does not exist."),
        Err(e) => return failed(e, 404, "ports cannot be changed"),
    };
    ctx.n.acc.record(&who, "network.port_rename", "Renamed a port in Relay only", &gear::port_ref(pid), Some(json!({ "name": name }))).await;
    Json(json!({"port": row.map(|r| r.json()), "device_updated": false})).into_response()
}

async fn route_change(State(ctx): St, Path(class): Path<String>, conn: Peer, here: Option<axum::Extension<LocalIp>>, req: Request) -> Response {
    let who = match manage(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let body = match body_of(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let text = |v: &Value| match v {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.clone())),
        _ => Err(()),
    };
    let (Ok(port), Ok(policy)) = (text(&body["port_id"]), text(&body["policy"])) else { return said(400, "port_id and policy must be text or null") };
    let from = here.map(|h| h.0 .0.to_string());
    let (found, r) = match ctx.change(&class, port.as_deref(), policy.as_deref(), from.as_deref()).await {
        Ok(done) => done,
        Err(refused) => return refused,
    };
    let ports = netinfo::listed().await;
    let place = match ports.iter().find(|p| Some(&p.id) == r.port_id.as_ref()) {
        Some(p) if !p.friendly_name.is_empty() => p.friendly_name.clone(),
        Some(p) => p.name.clone(),
        None if r.routed() => "the chosen network port".to_owned(),
        None => "the system's default network".to_owned(),
    };
    let summary = format!("Put {} on {place} ({})", found.label, policy_name(r.policy));
    ctx.n.acc.record(&who, "network.route", &summary, &class, Some(json!({"port_id": r.port_id, "policy": policy_name(r.policy)}))).await;
    Json(ctx.overview().await).into_response()
}

async fn route_test(State(ctx): St, Path(class): Path<String>, conn: Peer, req: Request) -> Response {
    if let Err(r) = manage(&ctx, conn, req.headers()).await {
        return r;
    }
    let Some(found) = ctx.classes().into_iter().find(|c| c.id == class) else { return detail(404, "no such traffic") };
    let ports = netinfo::listed().await;
    let r = ctx.resolve(&found, &ctx.network_cfg(), &ports);
    let mut out = crate::netsock::probe(ctx.n.host.net(), &r, &ports).await;
    if let Some(owner) = found.owner {
        if let Some(got) = ctx.n.modules.test_of(owner).await {
            out["module"] = json!({"ok": got["ok"] == json!(true), "detail": got["detail"].as_str().unwrap_or("")});
        }
    }
    Json(out).into_response()
}

async fn port_forget(State(ctx): St, Path(pid): Path<String>, conn: Peer, req: Request) -> Response {
    let who = match manage(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    if let Err(refused) = ctx.forget(&pid).await {
        return refused;
    }
    ctx.n.acc.record(&who, "network.forget", "Forgot a network port", &pid, None).await;
    Json(ctx.overview().await).into_response()
}

/// The routes, and the state behind them for the task that keeps writing down what the modules say.
pub fn routes(n: Network) -> (Router, Arc<Ctx>) {
    if let Some(channels) = &n.channels {
        channels.set_gear(Some(Arc::new(ModuleGear(n.host.clone()))));
    }
    let ctx = Arc::new(Ctx {
        n,
        cache: Mutex::default(),
        write: tokio::sync::Mutex::default(),
        scanning: tokio::sync::Mutex::default(),
        reading: tokio::sync::Mutex::default(),
        refreshing: Arc::default(),
        read: tokio::sync::watch::Sender::new(()),
    });
    let router = Router::new()
        .route("/api/admin/network", get(overview))
        .route("/api/admin/network/map", get(map))
        .route("/api/admin/network/map/labels", post(labels))
        .route("/api/admin/network/map/places", post(places))
        .route("/api/admin/network/trace", get(trace))
        .route("/api/admin/network/cables", get(cables).post(cable_add))
        .route("/api/admin/network/cables/{cid}/note", post(cable_note))
        .route("/api/admin/network/cables/{cid}", delete(cable_remove))
        .route("/api/admin/network/ports/relay/{pid}/rename", post(port_rename))
        .route("/api/admin/network/classes/{cid}", post(route_change))
        .route("/api/admin/network/classes/{cid}/test", post(route_test))
        .route("/api/admin/network/ports/{pid}/forget", post(port_forget))
        .with_state(Arc::clone(&ctx));
    (router, ctx)
}

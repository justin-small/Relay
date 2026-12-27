//! Find devices: one press looks at every address on the networks this computer is on, and any other range the operator added,
//! works out what each device is, and adds the ones the operator picks to the module that works with them.
//!
//! Three passes. First Relay listens to what announces itself, asks every address who it is over SNMP, and reads which hardware
//! address the system saw at each, which is how a device that answers nothing is still found. Then it tries the few TCP ports
//! the modules' signs name. Last it asks each device the modules' own read-only questions. [`relay_core::guess`] weighs the result.

use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use relay_core::access::Caller;
use relay_core::commands::{self, Dispatch, Sent, DISPATCH};
use relay_core::finds::{Clue, Facts, FindsCap, Found, Known, LookCap, Network, Probe, Service as Announced, Setup, Sign, Way, FINDS, LOOK};
use relay_core::guess::{self, Heard, Match};
use relay_core::Host;
use serde_json::{json, Value};
use tokio::task::JoinHandle;

use crate::{ask, makers, scope, settings, KEY};

/// How long announcements are listened for.
const LISTEN: Duration = Duration::from_secs(6);
/// The longest one search runs. The widest, with every address behind a router, takes most of it.
const LONGEST: Duration = Duration::from_secs(420);
/// Ports whose front page is read.
const WEB: [u16; 5] = [80, 8000, 8080, 8443, 8888];
/// Most devices listed.
const MOST_DEVICES: usize = 1024;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[derive(Clone, Default)]
pub struct Device {
    pub facts: Facts,
    pub heard: Vec<Heard>,
    /// This computer.
    pub here: bool,
}

#[derive(Default)]
struct State {
    running: bool,
    stage: &'static str,
    ended: Option<u64>,
    looked: Vec<String>,
    asked: usize,
    left_out: usize,
    problem: &'static str,
    devices: Vec<Device>,
}

pub struct Finder {
    host: Host,
    state: Mutex<State>,
    task: Mutex<Option<JoinHandle<()>>>,
    /// One device is added at a time: a module's list is read, added to and saved whole.
    adding: tokio::sync::Mutex<()>,
}

/// Every sign, with the module it is from.
fn signs(known: &[Known]) -> impl Iterator<Item = (&Known, &'static Sign)> {
    known.iter().flat_map(|k| k.signs.iter().map(move |s| (k, s)))
}

fn clues(known: &[Known]) -> impl Iterator<Item = &'static Clue> + '_ {
    signs(known).flat_map(|(_, s)| s.clues.iter().map(|(c, _)| c))
}

/// The TCP ports worth trying.
fn doors(known: &[Known]) -> BTreeSet<u16> {
    let named = clues(known).filter_map(|c| if let Clue::Port(p) = c { Some(*p) } else { None });
    let asked = signs(known).flat_map(|(_, s)| s.probes).filter_map(|p| if let Way::Tcp(port) = p.way { Some(port) } else { None });
    named.chain(asked).chain(WEB).collect()
}

fn on_link(networks: &[Network], ip: Ipv4Addr) -> bool {
    networks.iter().any(|n| {
        let mask = u32::MAX.checked_shl(32 - u32::from(n.prefix.min(32))).unwrap_or(0);
        u32::from(n.address) & mask == u32::from(ip) & mask
    })
}

type Asked = (Ipv4Addr, Heard);

/// The modules' questions over UDP. One kind at a time to each device, all kinds side by side.
async fn ask_udp(host: &Host, known: &[Known], targets: &Arc<Vec<Ipv4Addr>>) -> Vec<Asked> {
    let questions: Vec<(&'static str, &'static str, &'static Probe)> = signs(known)
        .flat_map(|(k, s)| s.probes.iter().map(move |p| (k, s, p)))
        // A module that is on is itself listening on that port.
        .filter(|(k, _, p)| matches!(p.way, Way::Udp(_) | Way::Group(..)) || matches!(p.way, Way::Same(_)) && !k.enabled)
        .map(|(k, s, p)| (k.module, s.id, p))
        .collect();
    let all = ask::each(questions, 8, |(module, sign, probe)| {
        let (net, targets) = (host.net().clone(), Arc::clone(targets));
        async move { ask::udp(&net, &targets, probe).await.into_iter().map(|(ip, answer)| (ip, Heard { module, sign, answer })).collect::<Vec<_>>() }
    })
    .await;
    all.into_iter().flatten().collect()
}

async fn ask_tcp(host: &Host, known: &[Known], open: &BTreeSet<(Ipv4Addr, u16)>) -> Vec<Asked> {
    let mut questions: Vec<(Ipv4Addr, u16, &'static str, &'static str, &'static Probe)> = Vec::new();
    for (k, s) in signs(known) {
        for probe in s.probes {
            if let Way::Tcp(port) = probe.way {
                questions.extend(open.iter().filter(|(_, p)| *p == port).map(|(ip, _)| (*ip, port, k.module, s.id, probe)));
            }
        }
    }
    ask::each(questions, 48, |(ip, port, module, sign, probe)| {
        let net = host.net().clone();
        async move { ask::tcp(&net, ip, port, probe).await.map(|answer| (ip, Heard { module, sign, answer })) }
    })
    .await
    .into_iter()
    .flatten()
    .collect()
}

/// The modules' SNMP questions, for the devices that answer SNMP at all.
async fn ask_snmp(host: &Host, known: &[Known], talk: &[Ipv4Addr], community: &str) -> Vec<Asked> {
    let mut questions: Vec<(Ipv4Addr, &'static [u32], &'static str, &'static str, &'static Probe)> = Vec::new();
    for (k, s) in signs(known) {
        for probe in s.probes {
            if let Way::Snmp(oid) = probe.way {
                questions.extend(talk.iter().map(|ip| (*ip, oid, k.module, s.id, probe)));
            }
        }
    }
    ask::each(questions, 32, |(ip, oid, module, sign, probe)| {
        let (net, community) = (host.net().clone(), community.to_owned());
        async move {
            let text = ask::snmp_text(&net, ip, &community, oid).await?;
            (probe.reads)(text.as_bytes()).map(|answer| (ip, Heard { module, sign, answer }))
        }
    })
    .await
    .into_iter()
    .flatten()
    .collect()
}

impl Finder {
    pub fn new(host: Host) -> Arc<Self> {
        Arc::new(Self { host, state: Mutex::default(), task: Mutex::default(), adding: tokio::sync::Mutex::new(()) })
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    fn known(&self) -> Vec<Known> {
        self.host.using::<FindsCap>(FINDS).map_or_default(|f| f.0.known())
    }

    fn settings(&self) -> Value {
        settings::clean(&self.host.settings(KEY).unwrap_or(Value::Null))
    }

    /// Begin a search, unless one is running.
    pub fn start(self: &Arc<Self>) -> bool {
        {
            let mut state = lock(&self.state);
            if state.running {
                return false;
            }
            *state = State { running: true, stage: "Looking at your networks", ..State::default() };
        }
        let finder = Arc::clone(self);
        *lock(&self.task) = Some(tokio::spawn(async move {
            let whole = ask::within(LONGEST, finder.run()).await;
            let mut state = lock(&finder.state);
            state.running = false;
            state.ended = Some(now());
            if !whole {
                state.problem = "The search took too long and was stopped. Look at fewer addresses at a time.";
            }
        }));
        true
    }

    pub async fn stop(&self) {
        let task = lock(&self.task).take();
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
        lock(&self.state).running = false;
    }

    fn stage(&self, stage: &'static str) {
        lock(&self.state).stage = stage;
    }

    async fn run(&self) {
        let look = self.host.using::<LookCap>(LOOK);
        let networks = match &look {
            Some(l) => l.0.networks(KEY).await,
            None => Vec::new(),
        };
        let settings = self.settings();
        let mut looked: Vec<String> = networks.iter().map(|n| scope::around(n.address, n.prefix)).filter(|r| scope::range(r).is_some()).collect();
        looked.extend(settings["scan_ranges"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned));
        let mut once = BTreeSet::new();
        looked.retain(|r| once.insert(r.clone()));
        let (addresses, left_out) = scope::pick(&looked, scope::MOST_FIND);
        {
            let mut state = lock(&self.state);
            (state.looked, state.asked, state.left_out) = (looked, addresses.len(), left_out);
            if addresses.is_empty() {
                state.problem = "This computer is not on a private network. Add a range of addresses to look at.";
                return;
            }
        }
        let known = self.known();
        let community = settings["community"].as_str().filter(|c| !c.is_empty()).unwrap_or("public").to_owned();

        self.stage("Listening for devices");
        let kinds: BTreeSet<&'static str> = clues(&known).filter_map(|c| if let Clue::Announces(k) | Clue::AnnouncesWord(k, _) = c { Some(*k) } else { None }).collect();
        let net = self.host.net().clone();
        let announced = async {
            match &look {
                Some(l) => l.0.announced(KEY, kinds.into_iter().collect(), LISTEN).await,
                None => Vec::new(),
            }
        };
        let (announced, named) = tokio::join!(announced, ask::snmp_names(&net, &addresses, &community));
        let table = match &look {
            Some(l) => l.0.neighbours().await,
            None => Vec::new(),
        };
        let mut devices: BTreeMap<Ipv4Addr, Device> = BTreeMap::new();
        let wanted: BTreeSet<Ipv4Addr> = addresses.iter().copied().collect();
        for n in &networks {
            if wanted.contains(&n.address) {
                devices.entry(n.address).or_default().here = true;
            }
        }
        for n in &table {
            if let Some(ip) = n.ip.parse().ok().filter(|ip| wanted.contains(ip)) {
                devices.entry(ip).or_default().facts.mac.clone_from(&n.mac);
            }
        }
        for s in &announced {
            for ip in s.ips.iter().filter_map(|ip| ip.parse::<Ipv4Addr>().ok()).filter(|ip| wanted.contains(ip) || on_link(&networks, *ip)) {
                note_service(devices.entry(ip).or_default(), s);
            }
        }
        for (ip, [descr, id, name]) in &named {
            let facts = &mut devices.entry(*ip).or_default().facts;
            (facts.snmp_descr, facts.snmp_id) = (descr.clone(), id.clone());
            if facts.hostname.is_empty() {
                facts.hostname.clone_from(name);
            }
        }
        // On a network this computer is on, an address with no hardware behind it has no device. Past a router, or when the
        // system's table could not be read, each address has to be tried.
        let blind = table.is_empty();
        let targets: Arc<Vec<Ipv4Addr>> = Arc::new(wanted.iter().copied().filter(|ip| blind || !on_link(&networks, *ip)).chain(devices.keys().copied()).collect::<BTreeSet<_>>().into_iter().collect());

        self.stage("Trying what each one offers");
        let open: BTreeSet<(Ipv4Addr, u16)> = ask::knock(&net, &targets, &doors(&known)).await.into_iter().collect();

        self.stage("Asking each device what it is");
        let talk: Vec<Ipv4Addr> = named.iter().map(|(ip, _)| *ip).collect();
        let pages = ask::each(open.iter().copied().filter(|(_, p)| WEB.contains(p)).collect::<Vec<_>>(), 32, |(ip, port)| {
            let net = net.clone();
            async move { (ip, ask::page(&net, ip, port).await) }
        });
        // Over TCP last: a program that takes one connection at a time is not asked two things at once.
        let (udp, snmp, pages) = tokio::join!(ask_udp(&self.host, &known, &targets), ask_snmp(&self.host, &known, &talk, &community), pages);
        let tcp = ask_tcp(&self.host, &known, &open).await;

        for (ip, port) in open {
            devices.entry(ip).or_default().facts.ports.push(port);
        }
        for (ip, words) in pages {
            let web = &mut devices.entry(ip).or_default().facts.web;
            if !words.is_empty() {
                web.push_str(&words);
                web.push(' ');
            }
        }
        for (ip, heard) in udp.into_iter().chain(snmp).chain(tcp) {
            devices.entry(ip).or_default().heard.push(heard);
        }
        let mut list: Vec<Device> = Vec::new();
        for (ip, mut device) in devices.into_iter().take(MOST_DEVICES) {
            device.facts.ip = ip.to_string();
            makers::maker(&device.facts.mac).clone_into(&mut device.facts.maker);
            device.facts.gateway = networks.iter().any(|n| n.gateway == Some(ip));
            list.push(device);
        }
        lock(&self.state).devices = list;
    }

    pub fn view(&self) -> Value {
        let known = self.known();
        let ranges = self.settings()["scan_ranges"].clone();
        let (mut out, devices) = {
            let s = lock(&self.state);
            (
                json!({"running": s.running, "stage": s.stage, "ended": s.ended, "looked": s.looked, "asked": s.asked, "left_out": s.left_out, "problem": s.problem}),
                s.devices.clone(),
            )
        };
        let network = self.host.net().problem(KEY);
        if out["problem"] == "" && !network.is_empty() {
            out["problem"] = json!(network);
        }
        out["ranges"] = ranges;
        out["devices"] = devices.iter().map(|d| self.shown(d, &known)).collect();
        // Everything that can be added, for "it is something else".
        out["kinds"] = signs(&known).filter(|(_, s)| s.setup == Setup::Add).map(|(k, s)| offer(k, s, None)).collect();
        out
    }

    fn holds(&self, module: &str, facts: &Facts) -> bool {
        let host = facts.hostname.trim_end_matches(".local").to_owned();
        let mut names = vec![facts.ip.clone()];
        if !host.is_empty() {
            names.extend([format!("{host}.local"), host]);
        }
        self.host.using::<FindsCap>(FINDS).is_some_and(|f| f.0.holds(module, &names))
    }

    fn shown(&self, d: &Device, known: &[Known]) -> Value {
        let matches = guess::matches(&d.facts, &d.heard, known);
        let best = matches.first();
        let list: Vec<Value> = matches
            .iter()
            .map(|m| {
                // The general signs are this module's own: no module works with those.
                let Some(k) = known.iter().find(|k| k.module == m.module && k.module != KEY) else {
                    return json!({"module": "", "what": m.sign.what, "sure": m.sure, "level": guess::level(m.sure), "why": m.why, "setup": "listed", "note": "", "added": false});
                };
                let mut out = offer(k, m.sign, Some(m));
                out["added"] = json!(match m.sign.setup {
                    Setup::Add => k.enabled && self.holds(m.module, &d.facts),
                    Setup::SwitchOn => k.enabled,
                    Setup::Listed(_) | Setup::Computer => false,
                });
                out
            })
            .collect();
        json!({
            "ip": d.facts.ip, "mac": d.facts.mac, "maker": d.facts.maker, "here": d.here, "name": guess::name(&d.facts, best),
            "what": best.map_or("Unknown device", |m| m.sign.what), "sure": best.map_or(0, |m| m.sure), "level": guess::level(best.map_or(0, |m| m.sure)), "matches": list,
        })
    }

    /// Add one device to a module, switching the module on first if it is off.
    ///
    /// # Errors
    /// A sentence saying why it was not added.
    pub async fn add(&self, asked: &Value, who: Caller) -> Result<String, String> {
        let _one = self.adding.lock().await;
        let ip = asked["ip"].as_str().unwrap_or("");
        let Some(device) = lock(&self.state).devices.iter().find(|d| d.facts.ip == ip).cloned() else {
            return Err("That device is no longer in the list. Find devices again.".to_owned());
        };
        let (module, sign) = (asked["module"].as_str().unwrap_or(""), asked["sign"].as_str().unwrap_or(""));
        let known = self.known();
        let Some((k, sign)) = signs(&known).find(|(k, s)| k.module == module && s.id == sign) else {
            return Err("Choose what the device is from the list.".to_owned());
        };
        match sign.setup {
            Setup::Add | Setup::SwitchOn => {}
            Setup::Listed("") | Setup::Computer => return Err("Relay does not work with that device.".to_owned()),
            Setup::Listed(why) => return Err(why.to_owned()),
        }
        let (Some(finds), Some(dispatch)) = (self.host.using::<FindsCap>(FINDS), self.host.using::<Dispatch>(DISPATCH)) else {
            return Err("Devices cannot be added just now.".to_owned());
        };
        let plan = if sign.setup == Setup::SwitchOn || self.holds(k.module, &device.facts) {
            if k.enabled {
                return Err(format!("{} already has this device.", k.name));
            }
            None
        } else {
            let answer = device.heard.iter().filter(|h| h.module == k.module && h.sign == sign.id).max_by_key(|h| h.answer.sure).map(|h| h.answer.clone());
            let needs = answer.as_ref().map_or(&[][..], |a| a.needs);
            let mut fields = BTreeMap::new();
            for field in sign.fields {
                let value: String = asked["fields"][field.id].as_str().unwrap_or("").trim().chars().filter(|c| !c.is_control()).take(300).collect();
                if value.is_empty() && (field.required || needs.contains(&field.id)) {
                    return Err(format!("Fill in: {}.", field.label));
                }
                if !value.is_empty() && !field.choices.is_empty() && !field.choices.iter().any(|(v, _)| *v == value) {
                    return Err(format!("Choose one from the list: {}.", field.label));
                }
                fields.insert(field.id.to_owned(), value);
            }
            let name: String = asked["name"].as_str().unwrap_or("").trim().chars().filter(|c| !c.is_control()).take(40).collect();
            let name = if name.is_empty() { sign.what.to_owned() } else { name };
            Some(finds.0.adopt(k.module, &Found { sign: sign.id.to_owned(), facts: device.facts, answer, name, fields })?)
        };
        let send = |method, path: String, body: Value| (dispatch.0)(Sent { method, path, body }, who.clone());
        if !k.enabled {
            let (status, body) = send("POST", format!("/api/admin/modules/{}", k.module), json!({"enabled": true})).await;
            commands::outcome(status, &body).map_err(|why| format!("{} could not be switched on: {why}", k.name))?;
        }
        if let Some(plan) = plan {
            let (status, body) = send(plan.method, plan.path.to_owned(), plan.body).await;
            commands::outcome(status, &body).map_err(|why| if k.enabled { why } else { format!("{} is now on, but the device was not added: {why}", k.name) })?;
            return Ok(format!("Added to {}. {}", k.name, plan.then).trim_end().to_owned());
        }
        Ok(format!("{} is now on.", k.name))
    }
}

fn note_service(device: &mut Device, s: &Announced) {
    if device.facts.services.len() < 64 && !device.facts.services.contains(s) {
        device.facts.services.push(s.clone());
    }
    if device.facts.hostname.is_empty() {
        s.host.trim_end_matches(".local").clone_into(&mut device.facts.hostname);
    }
}

/// One way a device can be added, for the page.
fn offer(k: &Known, sign: &'static Sign, m: Option<&Match>) -> Value {
    let answer = m.and_then(|m| m.answer.as_ref());
    let fields: Vec<Value> = sign
        .fields
        .iter()
        .map(|f| {
            let choices: Vec<Value> = f.choices.iter().map(|(value, label)| json!({"value": value, "label": label})).collect();
            // What the device said about itself is chosen already.
            let given = answer.map(|a| a.key.as_str()).filter(|key| f.choices.iter().any(|(v, _)| v == key)).unwrap_or("");
            json!({"id": f.id, "label": f.label, "secret": f.secret, "required": f.required || answer.is_some_and(|a| a.needs.contains(&f.id)), "choices": choices, "value": given})
        })
        .collect();
    let (setup, note) = match sign.setup {
        Setup::Add => ("add", ""),
        Setup::SwitchOn => ("switch_on", ""),
        Setup::Listed(why) => ("listed", why),
        Setup::Computer => ("listed", ""),
    };
    json!({
        "module": k.module, "module_name": k.name, "module_on": k.enabled, "sign": sign.id, "what": sign.what, "model": answer.map_or("", |a| a.model.as_str()),
        "sure": m.map_or(0, |m| m.sure), "level": guess::level(m.map_or(0, |m| m.sure)), "why": m.map_or(&[][..], |m| &m.why), "setup": setup, "note": note, "fields": fields, "added": false,
    })
}

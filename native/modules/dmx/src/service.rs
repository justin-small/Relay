//! What runs while the module is on: a socket for Art-Net, one for each sACN universe (and one for sACN sent straight to this computer), the look
//! being sent, and the once-a-second check that raises the console-silent alert.

use std::collections::BTreeMap;
use std::hash::{BuildHasher, RandomState};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use relay_core::caps::{AlertButtonsCap, ScheduleOpenCap, ALERT_BUTTONS, SCHEDULE_OPEN};
use relay_core::net::UdpOptions;
use relay_core::{Health, HealthState, Host};
use serde_json::{json, Value};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::monitor::{source_label, Watch};
use crate::output::{self, Look, Order, TRAFFIC};
use crate::packet::{art_poll, parse_artnet, parse_poll_reply, parse_sacn, Frame, Node, ARTNET_PORT, MAX_PACKET, SACN_PORT, SLOTS};
use crate::settings::{clean_settings, from_hex, poll_target, to_hex, universe_id, universe_of, Protocol, Universe, MAX_SNAPSHOTS};
use crate::KEY;

const ERROR_PAUSE: Duration = Duration::from_millis(50);
/// How long Relay listens for replies after it polls.
const POLL_WAIT: Duration = Duration::from_secs(2);
/// The most nodes kept; a reply from a new one past this is ignored.
const MAX_NODES: usize = 64;
const ALERT_SENDER: &str = "Lighting DMX";

/// One universe of a look and what it is set to.
type Levels = (Universe, Box<[u8; SLOTS]>);

struct Sending {
    look: Arc<Look>,
    orders: watch::Sender<Option<Order>>,
    task: JoinHandle<()>,
}

#[derive(Default)]
struct State {
    running: bool,
    watches: BTreeMap<Universe, Watch>,
    tasks: Vec<JoinHandle<()>>,
    error: String,
    send_error: String,
    sending: Option<Sending>,
    /// The port the look is sent from: packets from it are Relay's own.
    own_port: u16,
    /// The alert button pressed for silence, until the universe is heard again.
    alerted: Option<String>,
    /// Art-Net nodes that have answered a poll, by the address they gave, and when they last did.
    nodes: BTreeMap<Ipv4Addr, (Node, Instant)>,
    /// A poll is going out, so another waits.
    polling: bool,
}

/// Clears `polling` when the request that set it ends, even if the client leaves mid-poll.
struct Polling<'a>(&'a Service);

impl Drop for Polling<'_> {
    fn drop(&mut self) {
        self.0.lock().polling = false;
    }
}

fn mac_text(mac: [u8; 6]) -> String {
    mac.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

pub struct Service {
    host: Host,
    /// Relay's sACN component id, new each start.
    cid: [u8; 16],
    state: Mutex<State>,
    /// Held while the listeners are opened or closed, so two restarts never leave a set nothing stops.
    life: Mutex<()>,
    /// Held across a recall and a release, so a release that is still ending is not overtaken.
    turn: tokio::sync::Mutex<()>,
}

/// A number that differs between runs and computers, from the standard library's seeded hasher.
fn random() -> u64 {
    RandomState::new().hash_one(0u8)
}

fn new_cid() -> [u8; 16] {
    let mut out = [0u8; 16];
    for half in out.chunks_mut(8) {
        for (to, from) in half.iter_mut().zip(random().to_le_bytes()) {
            *to = from;
        }
    }
    out
}

fn priority_of(settings: &Value) -> u8 {
    settings["priority"].as_u64().and_then(|p| u8::try_from(p).ok()).unwrap_or(150)
}

fn send_to_of(settings: &Value) -> String {
    settings["send_to"].as_str().unwrap_or("").to_owned()
}

fn chosen(settings: &Value) -> Vec<Universe> {
    settings["universes"].as_array().into_iter().flatten().filter_map(universe_of).collect()
}

impl Service {
    pub fn new(host: Host) -> Arc<Self> {
        Arc::new(Self { host, cid: new_cid(), state: Mutex::new(State::default()), life: Mutex::new(()), turn: tokio::sync::Mutex::new(()) })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn settings(&self) -> Value {
        clean_settings(&self.host.settings(KEY).unwrap_or_default())
    }

    pub fn start(self: &Arc<Self>) {
        self.lock().running = true;
        self.open();
    }

    /// Listen again, and send a look that is being sent from a new socket with the settings as they are now: the universes or the network port
    /// changed. Nothing while the module is off.
    pub fn restart(self: &Arc<Self>) {
        self.open();
        let settings = self.settings();
        let socket = output::open(self.host.net()).ok();
        let mut st = self.lock();
        let Some(sending) = st.sending.as_mut() else { return };
        let old = &sending.look;
        let look = Arc::new(Look { what: old.what.clone(), name: old.name.clone(), frames: old.frames.clone(), priority: priority_of(&settings), send_to: send_to_of(&settings) });
        sending.look = Arc::clone(&look);
        sending.orders.send_replace(Some(Order { look, socket }));
    }

    fn listen(self: &Arc<Self>, options: &UdpOptions, protocol: Protocol) -> Result<JoinHandle<()>, String> {
        let socket = self.host.net().udp(TRAFFIC, options).map_err(|e| e.message)?;
        let me = Arc::downgrade(self);
        Ok(tokio::spawn(async move {
            let mut buf = vec![0u8; MAX_PACKET];
            loop {
                match socket.recv_from(&mut buf).await {
                    Ok((n, from)) => {
                        let Some(s) = me.upgrade() else { return };
                        let data = buf.get(..n).unwrap_or_default();
                        let frame = match protocol {
                            Protocol::ArtNet => parse_artnet(data),
                            Protocol::Sacn => parse_sacn(data),
                        };
                        if let Some(frame) = frame {
                            s.heard(protocol, from.ip(), from.port(), frame);
                        } else if protocol == Protocol::ArtNet {
                            if let Some(node) = parse_poll_reply(data) {
                                s.node_heard(node);
                            }
                        }
                    }
                    // A UDP error says nothing about the next packet: keep listening, without spinning.
                    Err(_) => tokio::time::sleep(ERROR_PAUSE).await,
                }
            }
        }))
    }

    fn checker(self: &Arc<Self>) -> JoinHandle<()> {
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut every = tokio::time::interval(Duration::from_secs(1));
            loop {
                every.tick().await;
                match me.upgrade() {
                    Some(s) => s.check(Instant::now()),
                    None => return,
                }
            }
        })
    }

    /// Open the sockets for the universes chosen now. A universe that stays keeps what was heard on it.
    fn open(self: &Arc<Self>) {
        let _turn = self.life.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.lock().running {
            return;
        }
        let chosen = chosen(&self.settings());
        let old = {
            let mut st = self.lock();
            st.watches.retain(|k, _| chosen.contains(k));
            for k in &chosen {
                st.watches.entry(*k).or_default();
            }
            std::mem::take(&mut st.tasks)
        };
        for t in old {
            t.abort();
        }
        let base = UdpOptions { reuse: true, ..UdpOptions::default() };
        let mut wanted = Vec::new();
        if chosen.iter().any(|(p, _)| *p == Protocol::ArtNet) {
            wanted.push((UdpOptions { port: ARTNET_PORT, broadcast: true, ..base }, Protocol::ArtNet));
        }
        let sacn: Vec<u16> = chosen.iter().filter(|(p, _)| *p == Protocol::Sacn).map(|(_, n)| *n).collect();
        if !sacn.is_empty() {
            wanted.push((UdpOptions { port: SACN_PORT, ..base }, Protocol::Sacn));
        }
        for number in sacn {
            let [hi, lo] = number.to_be_bytes();
            wanted.push((UdpOptions { port: SACN_PORT, group: Some(Ipv4Addr::new(239, 255, hi, lo)), ..base }, Protocol::Sacn));
        }
        let mut tasks = vec![self.checker()];
        let mut error = String::new();
        for (options, protocol) in wanted {
            match self.listen(&options, protocol) {
                Ok(t) => tasks.push(t),
                Err(e) => error = e,
            }
        }
        let mut st = self.lock();
        st.tasks = tasks;
        st.error = error;
    }

    /// One frame from the network. Relay's own are left out, so a recalled look never counts as the console.
    pub fn heard(&self, protocol: Protocol, address: IpAddr, port: u16, frame: Frame) {
        let mut st = self.lock();
        if (protocol == Protocol::Sacn && frame.cid == self.cid) || (st.sending.is_some() && port == st.own_port) {
            return;
        }
        if let Some(w) = st.watches.get_mut(&(protocol, frame.universe)) {
            w.packet(address, frame, Instant::now());
        }
    }

    /// One node's answer to a poll, from the listener or from a poll Relay sent.
    pub fn node_heard(&self, node: Node) {
        let mut st = self.lock();
        if st.nodes.len() < MAX_NODES || st.nodes.contains_key(&node.ip) {
            st.nodes.insert(node.ip, (node, Instant::now()));
        }
    }

    /// Ask the Art-Net nodes to describe themselves: one broadcast, and one poll to each address chosen for networks the broadcast does not
    /// reach. Waits a couple of seconds for the replies, which the page then shows.
    pub async fn discover(&self) -> Result<(), &'static str> {
        {
            let mut st = self.lock();
            if !st.running {
                return Err("The module is not running.");
            }
            if st.polling {
                return Err("Relay is already looking for nodes.");
            }
            st.polling = true;
            st.nodes.clear();
        }
        let _polling = Polling(self);
        let options = UdpOptions { port: ARTNET_PORT, broadcast: true, reuse: true, ..UdpOptions::default() };
        let socket = self.host.net().udp(TRAFFIC, &options).map_err(|_| "Relay could not open the Art-Net port to look for nodes.")?;
        let targets = self.settings()["poll_targets"].as_array().into_iter().flatten().filter_map(|t| poll_target(t.as_str()?)).collect::<Vec<_>>();
        let poll = art_poll();
        let mut sent = false;
        for to in std::iter::once(Ipv4Addr::BROADCAST).chain(targets) {
            sent |= socket.send_to(&poll, (to, ARTNET_PORT)).await.is_ok();
        }
        if !sent {
            return Err("Relay could not send the poll. Check the network port.");
        }
        let end = tokio::time::Instant::now() + POLL_WAIT;
        let mut buf = vec![0u8; MAX_PACKET];
        while let Ok(got) = tokio::time::timeout_at(end, socket.recv_from(&mut buf)).await {
            if let Some(node) = got.ok().and_then(|(n, _)| parse_poll_reply(buf.get(..n)?)) {
                self.node_heard(node);
            }
        }
        Ok(())
    }

    /// Raise the alert when a universe marked for it has gone silent during a scheduled service, and end it when it is heard again.
    pub fn check(&self, now: Instant) {
        let settings = self.settings();
        let button = settings["alert_button"].as_str().unwrap_or("");
        let marked: Vec<Universe> = settings["universes"].as_array().into_iter().flatten().filter(|u| u["alert"] == true).filter_map(universe_of).collect();
        let Some(alerts) = self.host.using::<AlertButtonsCap>(ALERT_BUTTONS) else { return };
        let open = self.host.using::<ScheduleOpenCap>(SCHEDULE_OPEN).is_some_and(|c| (c.0)());
        let (press, cancel) = {
            let mut st = self.lock();
            let silent = marked.iter().any(|k| st.watches.get(k).is_some_and(|w| w.gone(now)));
            match &st.alerted {
                None if silent && open && !button.is_empty() => {
                    st.alerted = Some(button.to_owned());
                    (st.alerted.clone(), None)
                }
                Some(_) if !silent => (None, st.alerted.take()),
                _ => (None, None),
            }
        };
        if let Some(id) = press {
            if !alerts.0.press(&id, ALERT_SENDER) {
                self.lock().alerted = None;
            }
        }
        if let Some(id) = cancel {
            alerts.0.cancel(&id);
        }
    }

    /// The buildings of the universes that recalling `what` (`None`: releasing) touches: the new look's and whatever is being
    /// sent now, which it replaces. `None` when any of them belongs to the whole church, or nothing is touched.
    pub fn buildings_of(&self, what: Option<&str>) -> Option<Vec<String>> {
        let settings = self.settings();
        let mut touched: Vec<Universe> = self.lock().sending.as_ref().map_or_else(Vec::new, |s| s.look.frames.iter().map(|f| f.0).collect());
        match what {
            Some("blackout") => touched.extend(chosen(&settings)),
            Some(what) => {
                let id = if what == "house" { settings["house"].as_str().unwrap_or("") } else { what };
                let look = settings["snapshots"].as_array()?.iter().find(|s| s["id"] == id)?;
                touched.extend(look["frames"].as_array()?.iter().filter_map(universe_of));
            }
            None => {}
        }
        let block = self.host.settings(KEY);
        touched.into_iter().map(|u| relay_core::gate::building_of_item(block.as_ref(), "universes", &universe_id(u))).collect()
    }

    /// Start sending a look, in place of any other: `blackout`, `house` or a snapshot's id. Answers the look's name.
    pub async fn recall(self: &Arc<Self>, what: &str) -> Result<String, &'static str> {
        let settings = self.settings();
        let (name, frames): (String, Vec<Levels>) = if what == "blackout" {
            ("Blackout".to_owned(), chosen(&settings).into_iter().map(|u| (u, Box::new([0u8; SLOTS]))).collect())
        } else {
            let house = what == "house";
            let id = if house { settings["house"].as_str().unwrap_or("") } else { what };
            let found = settings["snapshots"].as_array().into_iter().flatten().find(|s| s["id"] == id);
            let Some(s) = found else {
                return Err(if house { "No snapshot is chosen as house lights. Choose one on the DMX page." } else { "That snapshot no longer exists." });
            };
            let frames = s["frames"].as_array().into_iter().flatten().filter_map(|f| Some((universe_of(f)?, from_hex(f["levels"].as_str()?)?))).collect();
            (if house { "House lights".to_owned() } else { s["name"].as_str().unwrap_or("").to_owned() }, frames)
        };
        if frames.is_empty() {
            return Err("Add a universe on the DMX page first.");
        }
        if !self.lock().running {
            return Err("The module is not running.");
        }
        let look = Arc::new(Look { what: what.to_owned(), name: name.clone(), frames, priority: priority_of(&settings), send_to: send_to_of(&settings) });
        let _turn = self.turn.lock().await;
        let socket = output::open(self.host.net()).map_err(|_| "Relay could not open the network port to send the look. Check the Network page.")?;
        let mut st = self.lock();
        // Checked where the look is stored, so a switch-off in between leaves nothing sending.
        if !st.running {
            return Err("The module is not running.");
        }
        let order = Some(Order { look: Arc::clone(&look), socket: Some(socket) });
        if let Some(sending) = st.sending.as_mut() {
            sending.look = look;
            sending.orders.send_replace(order);
            return Ok(name);
        }
        let (orders, receiver) = watch::channel(order);
        let (port_to, error_to) = (Arc::downgrade(self), Arc::downgrade(self));
        let task = tokio::spawn(output::run(
            self.host.net().clone(),
            self.cid,
            receiver,
            move |port| {
                if let Some(s) = port_to.upgrade() {
                    s.lock().own_port = port;
                }
            },
            move |text| {
                if let Some(s) = error_to.upgrade() {
                    let mut st = s.lock();
                    if st.send_error != text {
                        text.clone_into(&mut st.send_error);
                    }
                }
            },
        ));
        // The task cannot report before this: it needs the lock held here.
        st.sending = Some(Sending { look, orders, task });
        Ok(name)
    }

    /// Stop sending; true when something was being sent.
    pub async fn release(&self) -> bool {
        let _turn = self.turn.lock().await;
        let sending = self.lock().sending.take();
        let Some(s) = sending else { return false };
        let _ = s.orders.send(None);
        let _ = s.task.await;
        self.lock().send_error.clear();
        true
    }

    pub async fn stop(&self) {
        self.lock().running = false;
        self.release().await;
        let (tasks, alerted) = {
            let _turn = self.life.lock().unwrap_or_else(PoisonError::into_inner);
            let mut st = self.lock();
            st.watches.clear();
            st.nodes.clear();
            st.error.clear();
            (std::mem::take(&mut st.tasks), st.alerted.take())
        };
        for t in tasks {
            t.abort();
            let _ = t.await;
        }
        if let (Some(id), Some(a)) = (alerted, self.host.using::<AlertButtonsCap>(ALERT_BUTTONS)) {
            a.0.cancel(&id);
        }
    }

    /// Capture what every watched universe shows now as a snapshot.
    pub fn capture(&self, name: &str) -> Result<Value, &'static str> {
        let now = Instant::now();
        let frames: Vec<Value> = self
            .lock()
            .watches
            .iter()
            .filter_map(|((proto, number), w)| w.merged(now).map(|levels| json!({"proto": proto.key(), "universe": number, "levels": to_hex(&levels)})))
            .collect();
        if frames.is_empty() {
            return Err("No universe is being received, so there is nothing to capture.");
        }
        let id = format!("s{:x}", random());
        let universes = frames.len();
        self.change(|settings| {
            let Some(list) = settings["snapshots"].as_array_mut() else { return Err("The snapshot could not be saved.") };
            if list.len() >= MAX_SNAPSHOTS {
                return Err("There is room for 24 snapshots. Delete one first.");
            }
            list.push(json!({"id": id, "name": name, "frames": frames}));
            Ok(())
        })?;
        Ok(json!({"id": id, "universes": universes}))
    }

    /// Change the settings and save them, with no other change in between.
    pub fn change(&self, change: impl FnOnce(&mut Value) -> Result<(), &'static str>) -> Result<(), &'static str> {
        self.host
            .update_settings(KEY, |stored| {
                let mut settings = clean_settings(stored);
                change(&mut settings)?;
                *stored = clean_settings(&settings);
                Ok(())
            })
            .map_err(|_| "The settings could not be saved.")?
    }

    /// What the admin page shows. Snapshot levels stay on the server.
    pub fn snapshot(&self) -> Value {
        let mut out = self.settings();
        let now = Instant::now();
        let buttons = self.host.using::<AlertButtonsCap>(ALERT_BUTTONS).map_or_else(Vec::new, |a| a.0.buttons());
        let st = self.lock();
        for u in out["universes"].as_array_mut().into_iter().flatten() {
            let Some(key) = universe_of(u) else { continue };
            let watch = st.watches.get(&key);
            let levels = watch.and_then(|w| w.merged(now));
            u["id"] = json!(universe_id(key));
            u["state"] = json!(watch.map_or("waiting", |w| w.state(now)));
            u["sources"] = json!(watch.into_iter().flat_map(|w| w.sources(now)).map(|s| json!({"name": source_label(key.0, s), "priority": s.priority})).collect::<Vec<_>>());
            u["active"] = json!(levels.as_ref().map(|l| l.iter().filter(|v| **v > 0).count()));
            u["levels"] = json!(levels.map(|l| to_hex(&l)));
            // The nodes that send this Art-Net universe out as DMX, once a poll has found them.
            let outputs = st.nodes.values().filter(|(n, _)| key.0 == Protocol::ArtNet && n.outputs.contains(&key.1)).map(|(n, _)| json!(n.name));
            u["outputs"] = json!(outputs.collect::<Vec<_>>());
        }
        out["nodes"] = json!(st
            .nodes
            .values()
            .map(|(n, at)| json!({"ip": n.ip.to_string(), "name": n.name, "long_name": n.long_name, "mac": mac_text(n.mac), "firmware": format!("{}.{}", n.firmware >> 8, n.firmware & 0xff), "outputs": n.outputs, "inputs": n.inputs, "seen": now.saturating_duration_since(*at).as_secs()}))
            .collect::<Vec<_>>());
        out["polling"] = json!(st.polling);
        for s in out["snapshots"].as_array_mut().into_iter().flatten() {
            let universes = s["frames"].as_array().map_or(0, Vec::len);
            *s = json!({"id": s["id"], "name": s["name"], "universes": universes});
        }
        out["sending"] = st.sending.as_ref().map_or(Value::Null, |s| json!({"what": s.look.what, "name": s.look.name, "priority": s.look.priority}));
        out["error"] = json!(if st.error.is_empty() { &st.send_error } else { &st.error });
        out["buttons"] = json!(buttons);
        out
    }

    /// The look being sent (`house`, `blackout` or a snapshot's id), for boards.
    pub fn sending(&self) -> Option<String> {
        self.lock().sending.as_ref().map(|s| s.look.what.clone())
    }

    pub fn health(&self) -> Health {
        let now = Instant::now();
        let st = self.lock();
        if let Some(e) = [&st.error, &st.send_error].into_iter().find(|e| !e.is_empty()) {
            return Health::owned(HealthState::Error, e.clone());
        }
        if st.watches.is_empty() {
            return Health::new(HealthState::Warn, "Not set up: add a universe to watch");
        }
        if let Some(s) = &st.sending {
            return Health::owned(HealthState::Warn, format!("Sending {}", s.look.name));
        }
        let count = |state| st.watches.values().filter(|w| w.state(now) == state).count();
        if count("lost") > 0 {
            return Health::new(HealthState::Error, "A universe has stopped arriving");
        }
        if count("conflict") > 0 {
            return Health::new(HealthState::Warn, "Two sources are sending the same universe");
        }
        if count("ok") < st.watches.len() {
            return Health::new(HealthState::Warn, "Listening, a universe has not been heard");
        }
        Health::new(HealthState::Ok, "Receiving every universe")
    }
}

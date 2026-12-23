//! Dante discovery and reachability (#257): which Dante devices answer on Relay's Dante network, and whether Relay can reach their control port
//! (`service.py`).
//!
//! Discovery is multicast DNS through the `dante` traffic class's network port (`mdns.rs`); this folds its answers into one record per Dante device and
//! asks each device's control port (ARC) whether it answers, then reads its clock and subscriptions. A device is a JSON object, as the admin page reads it.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use relay_core::caps::{InterfacesCap, LocalPort, INTERFACES};
use relay_core::{Host, RouteError, UdpOptions};
use serde_json::{json, Map, Value};
use tokio::net::UdpSocket; // allow-socket: the type of the sockets Host::net() opens
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::arc::{self, CLASS_ID};
use crate::clock;
use crate::heartbeat::{self, Heartbeats};
use crate::inventory::{inventory, DEFAULT_ARC, SERVICES};
use crate::mdns::{self, Ask};
use crate::metering::{self, Meters};
use crate::monitor::{self, Monitor};
use crate::routing::Routing;

/// Between looks at the network.
pub const SCAN_EVERY: Duration = Duration::from_secs(30);
pub const METER_EVERY: Duration = Duration::from_secs(1);
pub const PROBE_WAIT: Duration = Duration::from_millis(600);
/// How many devices a scan asks at once.
const SCAN_AT_ONCE: usize = 8;
/// How long a list of this computer's addresses is used before it is made again.
const LOCAL_FOR: Duration = Duration::from_secs(10);

/// Everything a test turns down: waits, and where the module listens and asks.
#[derive(Clone, Debug)]
pub struct Tuning {
    pub scan_every: Duration,
    pub meter_every: Duration,
    pub probe_wait: Duration,
    pub arc_wait: Duration,
    pub write_wait: Duration,
    pub mdns: Ask,
    /// The port the heartbeat is heard on (8708), and whether to join the multicast group on it.
    pub heartbeat_port: u16,
    pub heartbeat_join: bool,
    /// The port a device is told to push its meters to (8751), and the control port it is asked on (8800).
    pub meter_port: u16,
    pub control_port: u16,
    /// The most a routing change waits for one still being written.
    pub write_lock: Duration,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            scan_every: SCAN_EVERY,
            meter_every: METER_EVERY,
            probe_wait: PROBE_WAIT,
            arc_wait: arc::WAIT,
            write_wait: arc::WRITE_WAIT,
            mdns: Ask::default(),
            heartbeat_port: heartbeat::PORT,
            heartbeat_join: true,
            meter_port: metering::PORT,
            control_port: metering::CONTROL_PORT,
            write_lock: Duration::from_secs(10),
        }
    }
}

/// The 10-byte ARC header alone (protocol 0x27ff, length, sequence, command 0x1000, no result). Checked on 2026-11-20 against real DT168 stage boxes, a
/// Mac running Dante Virtual Soundcard and Dante Via (port 24440), from the Dante network and from the main LAN across the router.
pub fn probe_packet(sequence: u16) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [arc::PROTOCOL, 10, sequence, arc::CMD_COUNTS, 0] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    out
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

#[derive(Default)]
struct State {
    devices: Arc<Vec<Value>>,
    error: String,
    /// `(device key, {"device", "channels"})`, in the order the devices were checked.
    levels: Vec<(String, Value)>,
    scanned: f64,
    /// Why there are no levels from heartbeats, or from hardware boxes; empty when there is nothing to say.
    heartbeat_note: &'static str,
    meter_note: &'static str,
}

pub struct Service {
    pub host: Host,
    pub tuning: Tuning,
    state: Mutex<State>,
    pub monitor: Monitor,
    pub routing: Routing,
    pub heartbeats: Arc<Heartbeats>,
    pub meters: Arc<Meters>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    wake: Notify,
    /// This computer's addresses and when they were listed: listing them is a system call the meter loop need not make every second.
    local: Mutex<Option<(Instant, Arc<BTreeSet<String>>)>>,
    running: AtomicBool,
    /// Whether the heartbeat listener is open; until it is, each scan tries again.
    hearing: AtomicBool,
    /// The stage button this module pressed.
    pressed: Arc<Mutex<Option<String>>>,
    /// Held across a stop and a restart, so one never undoes the other.
    life: tokio::sync::Mutex<()>,
}

impl Service {
    pub fn new(host: Host, tuning: Tuning) -> Arc<Self> {
        let service = Arc::new(Self {
            host: host.clone(),
            tuning,
            state: Mutex::new(State::default()),
            monitor: Monitor::new(),
            routing: Routing::new(),
            heartbeats: Heartbeats::new(),
            meters: Meters::new(),
            tasks: Mutex::new(Vec::new()),
            wake: Notify::new(),
            local: Mutex::new(None),
            running: AtomicBool::new(false),
            hearing: AtomicBool::new(false),
            pressed: Arc::default(),
            life: tokio::sync::Mutex::default(),
        });
        let pressed = Arc::clone(&service.pressed);
        service.monitor.set_stage(Some(Arc::new(move |_why: &str, on: bool| monitor::stage_alert(&host, on, &pressed))));
        service
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    // ---------------------------------------------------------------------------------------------- this computer
    /// This computer's network ports, as core reports them (none when core offers no list).
    pub fn local_ports(&self) -> Vec<LocalPort> {
        self.host.using::<InterfacesCap>(INTERFACES).map_or_default(|c| (c.0)())
    }

    /// Every address this computer has.
    pub fn local_addresses(&self) -> BTreeSet<String> {
        self.local_ports().into_iter().flat_map(|p| p.addresses).collect()
    }

    /// The local addresses mDNS questions leave from: none when a Dante port is chosen (the class's own port is used), else every real port.
    fn scan_addresses(&self) -> Vec<Ipv4Addr> {
        if self.host.net().routed_address(CLASS_ID).is_some() {
            return Vec::new();
        }
        self.local_ports().into_iter().filter(|p| !p.virtual_).flat_map(|p| p.addresses).filter_map(|a| a.parse::<Ipv4Addr>().ok()).collect()
    }

    // ---------------------------------------------------------------------------------------------- scanning
    /// Whether something at `ip:port` sent a datagram back. Errors only when the Dante network is not there.
    pub async fn probe(&self, ip: &str, port: u16, sequence: u16, wait: Duration) -> Result<bool, RouteError> {
        Self::probe_on(&arc::socket(self.host.net())?, ip, port, sequence, wait).await
    }

    async fn probe_on(sock: &UdpSocket, ip: &str, port: u16, sequence: u16, wait: Duration) -> Result<bool, RouteError> {
        let Ok(addr) = ip.parse::<IpAddr>() else { return Ok(false) };
        if sock.send_to(&probe_packet(sequence), SocketAddr::new(addr, port)).await.is_err() {
            return Err(RouteError::new("The Dante network could not be reached."));
        }
        let end = tokio::time::Instant::now() + wait;
        let mut buf = vec![0u8; 2048];
        loop {
            let Ok(got) = tokio::time::timeout_at(end, sock.recv_from(&mut buf)).await else { return Ok(false) };
            if let Ok((n, from)) = got {
                if from.ip() == addr && n >= 2 {
                    return Ok(true);
                }
            }
        }
    }

    /// Listen, fold, probe each device's control port, and keep the answer.
    pub async fn scan_once(&self) {
        if let Err(e) = self.host.net().udp(CLASS_ID, &UdpOptions::default()) {
            self.state().error = e.message;
            return;
        }
        let found = mdns::scan(self.host.net(), &self.scan_addresses(), &SERVICES, &self.tuning.mdns).await;
        // A few devices are asked at once, so one that does not answer holds up none of the others, and a socket is handed on
        // from one device to the next.
        let idle = Mutex::new(Vec::new());
        let devices: Vec<Value> = futures_util::stream::iter(inventory(&found).into_iter().enumerate()).map(|(i, d)| self.look_at(i, d, &idle)).buffered(SCAN_AT_ONCE).collect().await;
        let shown = self.with_stale(devices.clone());
        self.record(shown);
        self.monitor.observe(&devices).await;
    }

    /// A device that one scan missed is still listed, marked stale, until [`monitor::MISSING_SCANS`] have missed it.
    fn with_stale(&self, mut devices: Vec<Value>) -> Vec<Value> {
        let found: BTreeSet<String> = devices.iter().map(|d| text(&d["key"]).to_owned()).collect();
        for old in self.devices_shared().iter().filter(|d| !found.contains(text(&d["key"]))) {
            let missed = old["missed"].as_u64().unwrap_or(0) + 1;
            if missed < u64::from(monitor::MISSING_SCANS) {
                let mut kept = old.clone();
                kept["missed"] = json!(missed);
                kept["stale"] = json!(true);
                devices.push(kept);
            }
        }
        devices
    }

    /// One device of a scan: probed and, when it answers, read.
    async fn look_at(&self, i: usize, mut d: Value, idle: &Mutex<Vec<UdpSocket>>) -> Value {
        let seq = u16::try_from(i + 1).unwrap_or(u16::MAX);
        d["reachable"] = Value::Null;
        let ip = d["ips"][0].as_str().unwrap_or("").to_owned();
        let port = d["ports"]["arc"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(DEFAULT_ARC);
        d["arc_port"] = json!(port);
        if ip.is_empty() {
            return d;
        }
        let taken = idle.lock().unwrap_or_else(PoisonError::into_inner).pop();
        let sock = taken.or_else(|| arc::socket(self.host.net()).ok());
        if let Some(sock) = &sock {
            let mut answered = Self::probe_on(sock, &ip, port, seq, self.tuning.probe_wait).await;
            // One lost packet is asked again.
            if matches!(answered, Ok(false)) {
                answered = Self::probe_on(sock, &ip, port, seq, self.tuning.probe_wait).await;
            }
            d["reachable"] = answered.map_or(Value::Null, |b| json!(b));
        }
        d["clock"] = Value::Null;
        d["subscriptions"] = Value::Null;
        d["info"] = json!({});
        let beat = self.heartbeats.seen(&ips_of(&d), Instant::now());
        d["heartbeat"] = json!(beat);
        d["online"] = json!(d["reachable"] == json!(true) || beat);
        if let Some(sock) = sock {
            if d["reachable"] == json!(true) {
                self.read_state_on(&sock, &mut d, &ip, port).await;
            }
            idle.lock().unwrap_or_else(PoisonError::into_inner).push(sock);
        }
        d
    }

    /// The clock and the subscriptions of one device that answered. A device that answers in a way Relay cannot read keeps `null`, which is "no reading",
    /// never a made-up one.
    pub async fn read_state(&self, d: &mut Value, ip: &str, port: u16) {
        if let Ok(sock) = arc::socket(self.host.net()) {
            self.read_state_on(&sock, d, ip, port).await;
        }
    }

    async fn read_state_on(&self, sock: &UdpSocket, d: &mut Value, ip: &str, port: u16) {
        let wait = self.tuning.arc_wait;
        let Ok(info) = arc::read_info(sock, ip, port, 10, wait).await else { return };
        d["info"] = Value::Object(info);
        let Ok(clock) = arc::ask(sock, ip, port, arc::CMD_CLOCK, 2, wait).await else { return };
        d["clock"] = arc::parse_clock(clock.as_deref()).unwrap_or(Value::Null);
        let Ok(subs) = arc::read_subscriptions(sock, ip, port, 3, wait).await else { return };
        d["subscriptions"] = subs.map_or(Value::Null, Value::Array);
    }

    /// Keep what a scan found.
    pub fn record(&self, devices: Vec<Value>) {
        let mut s = self.state();
        s.devices = Arc::new(devices);
        s.error.clear();
        s.scanned = clock::epoch();
    }

    // ---------------------------------------------------------------------------------------------- levels
    /// Per device key, the channel numbers worth metering: Relay's own computer's channels and the starred ones.
    pub async fn meter_targets(&self) -> BTreeMap<String, BTreeSet<usize>> {
        self.targets_in(&self.devices_shared()).await
    }

    /// Ask the computer for its addresses again at the next read, instead of in up to [`LOCAL_FOR`].
    pub fn forget_local_addresses(&self) {
        *self.local.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    fn recent_local_addresses(&self) -> Arc<BTreeSet<String>> {
        let mut local = self.local.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, known)) = local.as_ref().filter(|(at, _)| at.elapsed() < LOCAL_FOR) {
            return Arc::clone(known);
        }
        let now = Arc::new(self.local_addresses());
        *local = Some((Instant::now(), Arc::clone(&now)));
        now
    }

    async fn targets_in(&self, devices: &[Value]) -> BTreeMap<String, BTreeSet<usize>> {
        let local = self.recent_local_addresses();
        let starred = self.monitor.starred().await;
        let mut out = BTreeMap::new();
        for d in devices {
            let names: Vec<&str> = d["transmit"].as_array().into_iter().flatten().map(text).collect();
            let own = ips_of(d).iter().any(|ip| local.contains(ip));
            let wanted = |c: &str| own || starred.contains(&(text(&d["name"]).to_owned(), c.to_owned()));
            let mut want: BTreeSet<usize> = names.iter().filter(|c| wanted(c)).filter_map(|c| d["numbers"][*c].as_u64()).filter_map(|n| usize::try_from(n).ok()?.checked_sub(1)).collect();
            // A wanted channel whose number was not announced could be any of them: watch them all, shown by number.
            if names.iter().any(|c| wanted(c) && d["numbers"][*c].is_null()) {
                want.extend(0..names.len());
            }
            if !want.is_empty() && d["ips"].as_array().is_some_and(|a| !a.is_empty()) {
                out.insert(text(&d["key"]).to_owned(), want);
            }
        }
        out
    }

    /// One meter reading of every device with a channel worth watching.
    pub async fn read_levels(&self) {
        let shared = self.devices_shared();
        let targets = self.targets_in(&shared).await;
        if targets.is_empty() {
            self.state().levels.clear();
            return;
        }
        let devices: BTreeMap<&str, &Value> = shared.iter().map(|d| (text(&d["key"]), d)).collect();
        let mut out: Vec<(String, Value)> = Vec::new();
        for (key, want) in targets {
            let Some(d) = devices.get(key.as_str()) else { continue };
            let ips = ips_of(d);
            let now = Instant::now();
            let mut got = self.heartbeats.levels(&ips, now);
            if got.is_none() {
                // No signal presence in its heartbeat (a hardware box): ask it for meters.
                self.ask_for_meters(text(&d["name"]), &ips, now).await;
                got = self.meters.levels(&ips, Instant::now());
            }
            let Some(got) = got else { continue };
            // Level `i` is transmit channel `i + 1`; a channel with no announced name for that number goes by the number alone.
            let channels: Vec<Value> = want
                .iter()
                .filter_map(|i| {
                    let level = (*got.get(*i)?)?;
                    let name = d["names"][(i + 1).to_string()].as_str().map_or_else(|| format!("Channel {}", i + 1), str::to_owned);
                    Some(json!({"channel": name, "level": level}))
                })
                .collect();
            out.push((key, json!({"device": text(&d["name"]), "channels": channels})));
        }
        self.state().levels = out;
    }

    /// Ask a device to push its meters to the address of this computer that reaches it: never 0.0.0.0, which tells it to stop.
    async fn ask_for_meters(&self, name: &str, ips: &[String], now: Instant) {
        let Some(mine) = self.meters.local() else { return };
        let mut source = None;
        if mine.ip().is_unspecified() {
            let Some(address) = self.source_for(ips).await else {
                self.state().meter_note = "No levels from hardware boxes: Relay cannot tell which of its addresses reaches them. Choose a Dante port in Network.";
                return;
            };
            source = Some((address, self.mac_of(&address.to_string())));
        }
        self.state().meter_note = "";
        self.meters.ask(name, ips, now, self.tuning.control_port, source).await;
    }

    /// The local address the system would send to one of `ips` from.
    async fn source_for(&self, ips: &[String]) -> Option<Ipv4Addr> {
        let sock = arc::socket(self.host.net()).ok()?;
        sock.connect((ips.first()?.parse::<IpAddr>().ok()?, self.tuning.control_port)).await.ok()?;
        match sock.local_addr().ok()?.ip() {
            IpAddr::V4(a) if !a.is_unspecified() => Some(a),
            _ => None,
        }
    }

    /// The last meter reading of one device, by its key.
    pub fn levels_of(&self, key: &str) -> Option<Value> {
        self.state().levels.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }

    // ---------------------------------------------------------------------------------------------- loops
    async fn scan_loop(self: Arc<Self>) {
        loop {
            self.open_listeners();
            self.scan_once().await;
            tokio::select! {
                () = self.host.shutdown.wait() => return,
                () = self.wake.notified() => {}
                () = tokio::time::sleep(self.tuning.scan_every) => {}
            }
        }
    }

    async fn meter_loop(self: Arc<Self>) {
        loop {
            self.read_levels().await;
            tokio::select! {
                () = self.host.shutdown.wait() => return,
                () = tokio::time::sleep(self.tuning.meter_every) => {}
            }
        }
    }

    /// Stop and start again, unless the module is stopping or stopped (a switch-off must not be undone by a changed network port).
    pub async fn restart(self: &Arc<Self>) {
        let _turn = self.life.lock().await;
        if !self.running() {
            return;
        }
        self.halt().await;
        self.start();
    }

    /// Begin scanning and listening. Every listener is a task, so a stop ends them at once.
    pub fn start(self: &Arc<Self>) {
        let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        if !tasks.is_empty() {
            return;
        }
        self.running.store(true, Ordering::SeqCst);
        // Before the loops, so only one of them ever opens at a time.
        self.open_listeners();
        tasks.push(tokio::spawn(Arc::clone(self).scan_loop()));
        tasks.push(tokio::spawn(Arc::clone(self).meter_loop()));
    }

    /// Open the heartbeat and meter listeners that are not open yet. One that fails does not hold up the other.
    fn open_listeners(&self) {
        if !self.hearing.load(Ordering::SeqCst) {
            let note = match self.listen_heartbeats() {
                Ok(()) => "",
                Err(why) => {
                    tracing::warn!("dante: cannot listen for heartbeats: {why}");
                    "Relay cannot listen for Dante heartbeats, so devices that only send those show no levels."
                }
            };
            self.hearing.store(note.is_empty(), Ordering::SeqCst);
            self.state().heartbeat_note = note;
        }
        if self.meters.local().is_none() {
            match self.host.net().udp(CLASS_ID, &UdpOptions { port: self.tuning.meter_port, reuse: true, ..UdpOptions::default() }) {
                Ok(sock) => {
                    let mac = sock.local_addr().ok().map_or([0; 6], |a| self.mac_of(&a.ip().to_string()));
                    self.meters.listen(sock, mac);
                }
                Err(e) => {
                    tracing::warn!("dante: cannot listen for device meters: {e}");
                    self.state().meter_note = "Relay cannot listen for device meters, so hardware boxes show no levels.";
                }
            }
        }
    }

    fn listen_heartbeats(&self) -> Result<(), String> {
        let sock = self.host.net().udp(CLASS_ID, &UdpOptions { port: self.tuning.heartbeat_port, reuse: true, ..UdpOptions::default() }).map_err(|e| e.message)?;
        if self.tuning.heartbeat_join {
            let iface = match self.host.net().routed_address(CLASS_ID) {
                Some(IpAddr::V4(a)) => a,
                _ => Ipv4Addr::UNSPECIFIED,
            };
            sock.join_multicast_v4(Ipv4Addr::from(heartbeat::GROUP), iface).map_err(|e| e.to_string())?;
        }
        self.heartbeats.listen(sock);
        Ok(())
    }

    /// The hardware address of the port that has `address`, or zeros.
    fn mac_of(&self, address: &str) -> [u8; 6] {
        let ports = self.local_ports();
        let hex: String = ports.iter().find(|p| p.addresses.iter().any(|a| a == address) && !p.mac.is_empty()).map_or_default(|p| p.mac.replace([':', '-'], ""));
        let mut out = [0u8; 6];
        if hex.len() >= 12 {
            for (i, b) in out.iter_mut().enumerate() {
                *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0);
            }
        }
        out
    }

    /// Switch off: stop, and take down the stage alert this module raised.
    pub async fn stop(&self) {
        let _turn = self.life.lock().await;
        self.halt().await;
        monitor::stage_alert(&self.host, false, &self.pressed);
        self.monitor.forget_problems();
    }

    async fn halt(&self) {
        self.running.store(false, Ordering::SeqCst);
        // The loops end first, so none opens a listener again. Then devices asked for meters are told to stop and every listener ends: tasks, so none
        // of it waits on a thread.
        let tasks: Vec<JoinHandle<()>> = std::mem::take(&mut *self.tasks.lock().unwrap_or_else(PoisonError::into_inner));
        for t in tasks {
            t.abort();
            let _ = t.await;
        }
        self.meters.release(self.tuning.control_port).await;
        self.meters.stop();
        self.heartbeats.stop();
        self.hearing.store(false, Ordering::SeqCst);
    }

    /// Scan again now. With the loop running it wakes the loop; without it, scans here.
    pub async fn rescan(&self) {
        if self.running() {
            self.wake.notify_one();
        } else {
            self.scan_once().await;
        }
    }

    // ---------------------------------------------------------------------------------------------- what is shown
    pub fn snapshot(&self) -> Value {
        let (devices, error, scanned, levels, notes) = {
            let s = self.state();
            let notes: Vec<&str> = [s.heartbeat_note, s.meter_note].into_iter().filter(|n| !n.is_empty()).collect();
            (Arc::clone(&s.devices), s.error.clone(), s.scanned, s.levels.iter().map(|(_, v)| v.clone()).collect::<Vec<_>>(), notes.join(" "))
        };
        let count = |f: &dyn Fn(&Value) -> bool| devices.iter().filter(|d| f(d)).count();
        json!({
            "devices": devices,
            "error": error,
            "scanned": scanned,
            "running": self.running(),
            "reachable": count(&|d| d["reachable"] == json!(true)),
            "online": count(&|d| d["online"] == json!(true)),
            "unreachable": count(&|d| d["reachable"] == json!(false)),
            "problems": self.monitor.current(),
            "levels": levels,
            "level_note": notes,
            "leader": monitor::leader_of(&devices),
        })
    }

    pub fn devices_copy(&self) -> Vec<Value> {
        self.state().devices.to_vec()
    }

    fn devices_shared(&self) -> Arc<Vec<Value>> {
        Arc::clone(&self.state().devices)
    }

    /// Routing wrote and read back a device: keep what it now shows, so the page does not wait for the next scan.
    pub fn keep_subscriptions(&self, key: &str, subs: &Value) {
        if let Some(d) = Arc::make_mut(&mut self.state().devices).iter_mut().find(|d| d["key"] == json!(key)) {
            d["subscriptions"] = subs.clone();
        }
    }

    /// Boxes for the network map and each device's transmit channels as core channels. `None` until the first scan has run, so nothing turns missing
    /// before Relay has looked. Core's gear list is not in Rust, so no group names a gear id.
    pub fn gear_list(&self) -> Option<Value> {
        let devices = {
            let s = self.state();
            if s.scanned == 0.0 {
                return None;
            }
            Arc::clone(&s.devices)
        };
        let mut out_devices = Vec::new();
        let mut groups = Vec::new();
        for d in devices.iter() {
            let via = d["via"] == json!(true);
            out_devices.push(json!({"ips": d["ips"], "host": d["host"], "name": d["name"], "kind": "av", "dante": true, "tags": if via { json!(["Dante", "Dante Via"]) } else { json!(["Dante"]) }}));
            let key = text(&d["key"]);
            let items: Vec<Value> = d["transmit"].as_array().into_iter().flatten().map(|c| json!({"key": format!("{key}:tx:{}", text(c)), "kind": "audio", "direction": "source", "gear_name": c})).collect();
            groups.push(json!({"gear": Value::Null, "within": format!("{key}:"), "items": items}));
        }
        Some(json!({"devices": out_devices, "channels": groups}))
    }
}

/// A device's addresses.
pub fn ips_of(d: &Value) -> Vec<String> {
    d["ips"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

/// The fields of a device a plain object holds, for a test that builds one; `transmit` is in channel-number order.
pub fn device(name: &str, ips: &[&str], arc_port: Option<u16>, transmit: &[&str]) -> Value {
    let mut ports = Map::new();
    if let Some(p) = arc_port {
        ports.insert("arc".into(), json!(p));
    }
    let numbers: Map<String, Value> = (1..).zip(transmit).map(|(n, c)| ((*c).to_owned(), json!(n))).collect();
    let names: Map<String, Value> = (1..).zip(transmit).map(|(n, c): (usize, _)| (n.to_string(), json!(c))).collect();
    json!({"name": name, "key": name.to_lowercase(), "host": "", "ips": ips, "ports": ports, "transmit": transmit, "numbers": numbers, "names": names, "via": false})
}

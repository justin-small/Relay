//! Searches the ranges on a timer or when asked.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use relay_core::net::UdpOptions;
use relay_core::{snmp, Health, HealthState, Host};
use serde_json::{json, Value};
use tokio::sync::Notify;
use tokio::task::{JoinHandle, JoinSet};

use crate::found::{self, Seen};
use crate::{scope, settings, KEY};

const SYS_DESCR: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 1, 0];
const SYS_NAME: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 5, 0];
const SYS_SERVICES: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 7, 0];
/// `ifPhysAddress`.
const IF_MAC: &[u32] = &[1, 3, 6, 1, 2, 1, 2, 2, 1, 6];
/// `lldpRemPortId` and `lldpRemSysName`, indexed by time mark, local port number and row.
const LLDP_PORT: &[u32] = &[1, 0, 8802, 1, 1, 2, 1, 4, 1, 1, 7];
const LLDP_NAME: &[u32] = &[1, 0, 8802, 1, 1, 2, 1, 4, 1, 1, 9];

const WAIT: Duration = Duration::from_millis(1000);
const ROWS: usize = 96;
/// Devices asked for their tables at once.
const AT_ONCE: usize = 16;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Service {
    host: Host,
    task: Mutex<Option<JoinHandle<()>>>,
    again: Notify,
    searching: AtomicBool,
    /// When the last search ended, and how many answered.
    last: Mutex<Option<(u64, usize)>>,
    port: u16,
}

fn mac(bytes: &[u8]) -> Option<String> {
    (bytes.len() == 6 && bytes.iter().any(|b| *b != 0)).then(|| bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":"))
}

fn line(value: &snmp::Value, most: usize) -> String {
    value.text().chars().take(most).collect()
}

/// A neighbour's port as text. An LLDP port id is a name when the neighbour sends one, but many send the port's MAC
/// address or another raw number instead, which is shown as a MAC (six bytes) or hex rather than as garbage characters.
pub fn port_name(value: &snmp::Value) -> String {
    let snmp::Value::Bytes(b) = value else { return line(value, 40) };
    let text = std::str::from_utf8(b).ok().filter(|t| !t.is_empty() && t.chars().all(|c| !c.is_control()));
    if let Some(t) = text {
        return t.trim().chars().take(40).collect();
    }
    mac(b).unwrap_or_else(|| b.iter().take(20).map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(":"))
}

/// Everything asked of one device that answered.
async fn details(host: Host, device: SocketAddr, community: String, mut seen: Seen) -> Seen {
    let Ok(socket) = host.net().udp(KEY, &UdpOptions::default()) else { return seen };
    for (_, value) in snmp::walk(&socket, device, &community, IF_MAC, ROWS, WAIT).await {
        if let snmp::Value::Bytes(b) = value {
            if let Some(m) = mac(&b).filter(|m| !seen.macs.contains(m)) {
                seen.macs.push(m);
            }
        }
    }
    seen.macs.truncate(16);
    let names = snmp::walk(&socket, device, &community, LLDP_NAME, ROWS, WAIT).await;
    let ports = if names.is_empty() { Vec::new() } else { snmp::walk(&socket, device, &community, LLDP_PORT, ROWS, WAIT).await };
    for (oid, name) in names {
        let Some(index) = oid.get(LLDP_NAME.len()..) else { continue };
        let Some(&local) = index.get(1) else { continue };
        let their = ports.iter().find(|(o, _)| o.get(LLDP_PORT.len()..) == Some(index)).map_or_default(|(_, v)| port_name(v));
        seen.neighbours.push((i64::from(local), line(&name, 80), their));
    }
    seen
}

impl Service {
    pub fn new(host: Host) -> Arc<Self> {
        Self::on_port(host, 161)
    }

    /// The tests' devices listen on an unprivileged port.
    pub fn on_port(host: Host, port: u16) -> Arc<Self> {
        Arc::new(Self { host, task: Mutex::default(), again: Notify::new(), searching: AtomicBool::new(false), last: Mutex::default(), port })
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    pub fn settings(&self) -> Value {
        settings::clean(&self.host.settings(KEY).unwrap_or(Value::Null))
    }

    pub fn start(self: &Arc<Self>) {
        let mut task = lock(&self.task);
        if task.is_some() {
            return;
        }
        let service = Arc::clone(self);
        *task = Some(tokio::spawn(async move {
            loop {
                service.search().await;
                let every = Duration::from_secs(service.settings()["every_min"].as_u64().unwrap_or(30) * 60);
                let _ = tokio::time::timeout(every, service.again.notified()).await;
            }
        }));
    }

    pub async fn stop(&self) {
        let task = lock(&self.task).take();
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
        self.searching.store(false, Ordering::Relaxed);
    }

    pub fn search_now(&self) {
        self.again.notify_one();
    }

    /// Ask every address once (twice for a lost datagram), and take whoever answers.
    async fn sweep(&self, addresses: &[Ipv4Addr], community: &str) -> Vec<Seen> {
        let Ok(socket) = self.host.net().udp(KEY, &UdpOptions::default()) else { return Vec::new() };
        let id = snmp::next_id();
        let packet = snmp::request(false, community, id, &[SYS_DESCR, SYS_NAME, SYS_SERVICES]);
        let mut seen: Vec<Seen> = Vec::new();
        let mut buffer = vec![0; snmp::DATAGRAM_MAX];
        for _ in 0..2 {
            for chunk in addresses.chunks(32) {
                for address in chunk.iter().filter(|a| !seen.iter().any(|s| s.ip == a.to_string())) {
                    // An address nothing is at is expected to fail.
                    let _ = socket.send_to(&packet, (*address, self.port)).await;
                }
                // Read between bursts, so answers are not dropped and switches are not flooded.
                let quiet = if chunk.len() < 32 { WAIT } else { Duration::from_millis(50) };
                while let Ok(got) = tokio::time::timeout(quiet, socket.recv_from(&mut buffer)).await {
                    let Ok((len, from)) = got else { continue };
                    let IpAddr::V4(ip) = from.ip() else { continue };
                    let Some(reply) = buffer.get(..len).and_then(snmp::parse).filter(|r| r.id == id && r.error == 0) else { continue };
                    if !addresses.contains(&ip) || seen.iter().any(|s| s.ip == ip.to_string()) {
                        continue;
                    }
                    let get = |oid: &[u32]| reply.binds.iter().find(|(o, _)| o == oid).map(|(_, v)| v);
                    seen.push(Seen {
                        ip: ip.to_string(),
                        name: get(SYS_NAME).map_or_default(|v| line(v, 80)),
                        descr: get(SYS_DESCR).map_or_default(|v| line(v, 160)),
                        services: get(SYS_SERVICES).and_then(snmp::Value::number).unwrap_or(0),
                        ..Seen::default()
                    });
                }
            }
        }
        seen
    }

    pub async fn search(&self) {
        let now_set = self.settings();
        let ranges: Vec<String> = now_set["ranges"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
        let addresses = scope::addresses(&ranges);
        if addresses.is_empty() {
            return;
        }
        self.searching.store(true, Ordering::Relaxed);
        let community = now_set["community"].as_str().filter(|c| !c.is_empty()).unwrap_or("public").to_owned();
        let mut waiting = self.sweep(&addresses, &community).await.into_iter();
        let mut set = JoinSet::new();
        let mut answers = Vec::new();
        loop {
            while set.len() < AT_ONCE {
                let Some(seen) = waiting.next() else { break };
                let Ok(ip) = seen.ip.parse::<IpAddr>() else { continue };
                set.spawn(details(self.host.clone(), SocketAddr::new(ip, self.port), community.clone(), seen));
            }
            let Some(done) = set.join_next().await else { break };
            answers.extend(done.ok());
        }
        answers.sort_by(|a, b| a.ip.cmp(&b.ip));
        let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let kept = self.host.update_settings(KEY, |stored| {
            let mut next = settings::clean(stored);
            let mut known = next["found"].as_array().cloned().unwrap_or_default();
            found::merge(&mut known, &answers, at);
            next["found"] = Value::Array(known);
            *stored = next;
            Ok::<(), ()>(())
        });
        if kept.is_err() {
            tracing::warn!("network discovery: what was found could not be saved");
        }
        *lock(&self.last) = Some((at, answers.len()));
        self.searching.store(false, Ordering::Relaxed);
    }

    pub fn view(&self) -> Value {
        let now = self.settings();
        let last = *lock(&self.last);
        let ranges: Vec<String> = now["ranges"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
        json!({"left_out": scope::left_out(&ranges), "ranges": now["ranges"],"every_min": now["every_min"], "found": now["found"],
               "has_community": now["community"].as_str().is_some_and(|c| !c.is_empty()),
               "searching": self.searching.load(Ordering::Relaxed), "searched_at": last.map(|l| l.0), "answered": last.map(|l| l.1),
               "network": self.host.net().problem(KEY)})
    }

    /// For the network map; `None` until the first search of this run is done, so the map keeps what it had.
    pub fn gear(&self) -> Option<Value> {
        let settings = self.settings();
        let known = settings["found"].as_array()?;
        let searched = *lock(&self.last);
        // What the last search did not hear is old; before the first of this run, so is anything older than two searches.
        let since = searched.map_or_else(
            || SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()).saturating_sub(settings["every_min"].as_u64().unwrap_or(30) * 120),
            |l| l.0,
        );
        (searched.is_some() || !known.is_empty()).then(|| json!({"devices": found::gear(known, since)}))
    }

    pub fn forget(&self) -> bool {
        self.host
            .update_settings(KEY, |stored| {
                let mut next = settings::clean(stored);
                next["found"] = json!([]);
                *stored = next;
                Ok::<(), ()>(())
            })
            .is_ok()
    }

    pub fn health(&self) -> Health {
        if self.settings()["ranges"].as_array().is_none_or(Vec::is_empty) {
            return Health::idle();
        }
        match *lock(&self.last) {
            Some((_, 0)) => Health::new(HealthState::Warn, "Nothing answered the last search."),
            Some(_) => Health::new(HealthState::Ok, "Searching the ranges you set."),
            None => Health::new(HealthState::Ok, "The first search is running."),
        }
    }
}

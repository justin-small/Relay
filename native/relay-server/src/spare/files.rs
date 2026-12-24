//! Which files of the state folder a spare gets, and what of the other computer's settings is changed to fit this one. Paths
//! from the other computer are checked here before anything touches the disk.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

pub const MAX_FILES: usize = 50_000;
/// A file larger than this is left out (and said so): nothing Relay needs to run a service is near it.
pub const MAX_FILE: u64 = 8 << 30;
const MAX_PATH: usize = 512;
const MAX_DEPTH: usize = 16;

/// Folders and files at the top of the state folder that belong to one computer, or that it can make again. Everything else is
/// copied, so one left off this list costs disk space, not a missing file in a service.
const OWN: [&str; 21] = [
    "recordings", "mixreports", "spllog", "logs", "backups", "stt", "ndi", "cloudflared.pid", "shell.json", "lockouts.json", "setup-code",
    "update-pending.json", "secret.key", "secret-key.id", "spare.json", "relay.db", "relay.db-wal", "relay.db-shm", "relay.db.lock", "server.log",
    "relay.db-journal",
];

/// config.json's keys that say which of this computer's addresses the sockets open on.
const OWN_KEYS: [&str; 2] = ["host", "admin_host"];
/// And its ports, kept only when both Relays run on one computer and so cannot share them.
const PORT_KEYS: [&str; 2] = ["port", "admin_port"];

pub const CONFIG: &str = "config.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub size: u64,
    pub sha256: String,
}

pub type Manifest = BTreeMap<String, Entry>;

/// A relative path with forward slashes that stays in the folder, means the same on every system and is one that is copied.
pub fn wanted(rel: &str) -> bool {
    if rel.is_empty() || rel.len() > MAX_PATH || rel.chars().any(|c| c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')) {
        return false;
    }
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.len() > MAX_DEPTH || parts.iter().any(|p| p.is_empty() || p.starts_with('.') || p.ends_with(['.', ' ']) || device_name(p)) {
        return false;
    }
    let part_way = |p: &str| {
        let p = p.to_ascii_lowercase();
        p.ends_with(".tmp") || p.ends_with(".lock") || p.ends_with(".part")
    };
    let first = parts.first().copied().unwrap_or_default().to_ascii_lowercase();
    !OWN.contains(&first.as_str()) && !first.starts_with("relay.db.") && !parts.last().is_some_and(|p| part_way(p))
}

/// Names Windows opens as a device whatever folder they are in.
fn device_name(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or_default().trim_end().to_ascii_lowercase();
    let numbered = |p: &str| stem.strip_prefix(p).is_some_and(|n| matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"));
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt")
}

/// `rel` under `root`, or `None` when it is not [`wanted`] or a folder on the way is a link.
pub fn place(root: &Path, rel: &str) -> Option<PathBuf> {
    if !wanted(rel) {
        return None;
    }
    let mut at = root.to_path_buf();
    for part in Path::new(rel).components() {
        let Component::Normal(part) = part else { return None };
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
            return None;
        }
    }
    Some(at)
}

pub fn sha256_of(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(buf.get(..n).unwrap_or_default());
    }
    Ok(hex(&hash.finalize()))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Sums already worked out, by path, size and time changed, so an unchanged file is read once.
#[derive(Default)]
pub struct Sums(BTreeMap<String, (u64, SystemTime, String)>);

impl Sums {
    /// Every file under `root` that is copied. An error means the list is not whole, and must not be used to remove anything.
    pub fn list(&mut self, root: &Path) -> std::io::Result<Manifest> {
        let mut found = Manifest::new();
        let mut kept = BTreeMap::new();
        let mut folders = vec![(root.to_path_buf(), String::new())];
        while let Some((folder, base)) = folders.pop() {
            for item in std::fs::read_dir(&folder)? {
                let item = item?;
                let name = item.file_name();
                let Some(name) = name.to_str() else { continue };
                let rel = if base.is_empty() { name.to_owned() } else { format!("{base}/{name}") };
                if !wanted(&rel) {
                    continue;
                }
                // Gone since the folder was read: it is not a file any more.
                let Ok(meta) = std::fs::symlink_metadata(item.path()) else { continue };
                if meta.is_dir() {
                    folders.push((item.path(), rel));
                } else if meta.is_file() && meta.len() <= MAX_FILE {
                    if found.len() >= MAX_FILES {
                        return Err(std::io::Error::other("too many files"));
                    }
                    let changed = meta.modified()?;
                    let known = self.0.remove(&rel).filter(|(size, at, _)| *size == meta.len() && *at == changed);
                    let sha256 = match known {
                        Some((_, _, sum)) => sum,
                        None => match sha256_of(&item.path()) {
                            Ok(sum) => sum,
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                            Err(e) => return Err(e),
                        },
                    };
                    kept.insert(rel.clone(), (meta.len(), changed, sha256.clone()));
                    found.insert(rel, Entry { size: meta.len(), sha256 });
                }
            }
        }
        self.0 = kept;
        Ok(found)
    }
}

/// What has to be fetched and what is no longer there, to make `have` into `want`. config.json is fetched like the rest but
/// compared by its sum on the other computer (`config`), because it is changed on the way in.
pub fn differences(have: &Manifest, want: &Manifest, config: &str) -> (Vec<String>, Vec<String>) {
    let fetch = want
        .iter()
        .filter(|(path, _)| wanted(path))
        .filter(|(path, entry)| if path.as_str() == CONFIG { entry.sha256 != config } else { have.get(*path) != Some(entry) })
        .map(|(path, _)| path.clone())
        .collect();
    let gone = have.keys().filter(|p| p.as_str() != CONFIG && !want.contains_key(*p)).cloned().collect();
    (fetch, gone)
}

/// A network port as the other computer lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Nic {
    pub id: String,
    pub name: String,
    /// Interface notation, `192.168.1.20/24`.
    pub ipv4: Vec<String>,
}

/// The network an address is on: its first `prefix` bits.
fn network(address: &str) -> Option<(u32, u32)> {
    let (ip, prefix) = address.split_once('/')?;
    let (ip, prefix) = (ip.parse::<std::net::Ipv4Addr>().ok()?, prefix.parse::<u32>().ok().filter(|p| (1..=32).contains(p))?);
    Some((u32::from(ip) & (u32::MAX << (32 - prefix)), prefix))
}

/// Their port ids to mine: the port on the same network, else the one of the same name. Settings name a port by its hardware
/// address, which is never the same on two computers.
pub fn match_ports(theirs: &[Nic], mine: &[Nic]) -> BTreeMap<String, String> {
    let on = |nic: &Nic| nic.ipv4.iter().filter_map(|a| network(a)).collect::<Vec<_>>();
    let mut out = BTreeMap::new();
    for their in theirs.iter().filter(|t| !mine.iter().any(|m| m.id == t.id)) {
        let nets = on(their);
        let same = mine.iter().find(|m| on(m).iter().any(|n| nets.contains(n)));
        if let Some(m) = same.or_else(|| mine.iter().find(|m| m.name == their.name)) {
            out.insert(their.id.clone(), m.id.clone());
        }
    }
    out
}

/// The ids of the network ports the settings choose that are not on this computer.
pub fn missing_ports(config: &Value, mine: &[Nic]) -> BTreeSet<String> {
    let routes = config.pointer("/network/routes").and_then(Value::as_object);
    let chosen = routes.into_iter().flat_map(Map::values).filter_map(crate::netroute::route_key);
    chosen.filter(|id| !mine.iter().any(|n| &n.id == id)).collect()
}

/// Those ports by a name an operator knows.
pub fn unmatched(config: &Value, theirs: &[Nic], mine: &[Nic]) -> Vec<String> {
    let known = config.pointer("/network/known_ports");
    let called = |id: &String| {
        let info = known.and_then(|k| k.get(id));
        let text = |key: &str| info.and_then(|i| i.get(key)).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
        let there = || theirs.iter().find(|n| &n.id == id).map(|n| n.name.clone());
        text("friendly_name").or_else(|| text("name")).or_else(there).unwrap_or_else(|| id.split_once(':').map_or(id.as_str(), |(_, rest)| rest).to_owned())
    };
    missing_ports(config, mine).iter().map(called).collect()
}

fn rewrite(value: &mut Value, names: &BTreeMap<String, String>) {
    match value {
        Value::String(s) => {
            if let Some(mine) = names.get(s) {
                s.clone_from(mine);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| rewrite(v, names)),
        Value::Object(map) => {
            map.values_mut().for_each(|v| rewrite(v, names));
            let renamed: Vec<String> = map.keys().filter(|k| names.contains_key(*k)).cloned().collect();
            for old in renamed {
                if let (Some(v), Some(new)) = (map.remove(&old), names.get(&old)) {
                    map.insert(new.clone(), v);
                }
            }
        }
        _ => {}
    }
}

/// The sound device pairs the operator saved (`"spare": {"devices": [["Focusrite", "Scarlett"]]}`): two names for the device
/// that does the same job on each computer.
pub fn pairs(config: &Value) -> Vec<(String, String)> {
    let list = config.pointer("/spare/devices").and_then(Value::as_array);
    list.into_iter().flatten().filter_map(|p| Some((p.get(0)?.as_str()?.to_owned(), p.get(1)?.as_str()?.to_owned()))).collect()
}

/// Every sound device the audio settings name.
pub fn devices_used(config: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for list in ["lanes", "outputs"] {
        for item in config.pointer(&format!("/audio_bus/{list}")).and_then(Value::as_array).into_iter().flatten() {
            // Only a sound card is looked for: a lane fed by a module (NDI, a mixer) has no device here.
            let kind = item.get("source").or_else(|| item.get("output")).and_then(Value::as_str).unwrap_or("");
            let name = item.get("device").and_then(Value::as_str).unwrap_or("");
            if (kind.is_empty() || kind == relay_audio::bus::SOUND_CARD) && !name.is_empty() && !out.iter().any(|o| o == name) {
                out.push(name.to_owned());
            }
        }
    }
    out
}

/// What is known of this computer when settings arrive from the other one.
#[derive(Clone, Debug, Default)]
pub struct Here {
    /// Their port ids to mine, from [`match_ports`].
    pub ports: BTreeMap<String, String>,
    /// The sound devices here.
    pub sound: Vec<String>,
    /// Both Relays run on this computer.
    pub same_computer: bool,
}

/// The other computer's config.json made to fit this one, whose own is `mine`.
pub fn fit(mut theirs: Value, mine: &Value, here: &Here) -> Value {
    let devices: BTreeMap<String, String> = pairs(&theirs)
        .into_iter()
        .filter_map(|(a, b)| match (here.sound.contains(&a), here.sound.contains(&b)) {
            (false, true) => Some((a, b)),
            (true, false) => Some((b, a)),
            _ => None,
        })
        .collect();
    if let Some(network) = theirs.get_mut("network") {
        rewrite(network, &here.ports);
    }
    if let Some(bus) = theirs.get_mut("audio_bus") {
        rewrite(bus, &devices);
    }
    let empty = Map::new();
    let own = mine.as_object().unwrap_or(&empty);
    let ports = if here.same_computer { &PORT_KEYS[..] } else { &[] };
    if let Some(map) = theirs.as_object_mut() {
        for key in OWN_KEYS.iter().chain(ports) {
            match own.get(*key) {
                Some(v) => map.insert((*key).to_owned(), v.clone()),
                None => map.remove(*key),
            };
        }
    }
    theirs
}

//! Announce this Relay on the LAN so caption panels find it (`app/announce.py`): the service `_relay-captions._tcp` on the
//! viewer port actually in use, with TXT `v=<version>`, `name=<install name>`, `id=<install id>`, `path=/` and, for
//! each port a module serves pages on, `<module>.<listener>=<port>`. It says so at start-up, again when the address, a port or the
//! name changes, and says goodbye when stopped.
//!
//! The address is the "discovery" class's port when it is routed (`netroute`), else the first LAN address. Failing to announce
//! (port 5353 taken, no network) is logged, tried again after a growing pause and never stops Relay: an unannounced Relay
//! still works at its address. `RELAY_ANNOUNCE=0` turns it off.
//!
//! A panel keeps the first Relay it meets, so the name and the id are saved in config.json and do not follow the computer's
//! host name, which on a Mac can change with the network. `RELAY_INSTALL_NAME` names the install.

use std::time::{Duration, Instant};

use mdns_sd::{ServiceDaemon, ServiceInfo};
use serde_json::{json, Value};

pub const SERVICE: &str = "_relay-captions._tcp.local.";
/// The config.json keys that keep what panels know this install by.
pub const NAME_KEY: &str = "announce_name";
pub const ID_KEY: &str = "announce_id";

/// The first pause before trying a failed start again, and the longest.
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(300);

pub fn enabled() -> bool {
    let raw = std::env::var("RELAY_ANNOUNCE").unwrap_or_else(|_| "1".to_owned());
    !matches!(raw.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no" | "off")
}

fn chosen_name() -> Option<String> {
    std::env::var("RELAY_INSTALL_NAME").ok().filter(|n| !n.trim().is_empty())
}

pub fn install_name() -> String {
    chosen_name().unwrap_or_else(|| gethostname::gethostname().to_string_lossy().split('.').next().unwrap_or_default().to_owned())
}

/// The saved name in `cfg`, which outranks the host name; `RELAY_INSTALL_NAME` outranks both.
pub fn name_in(cfg: &Value, host_name: &str) -> String {
    let saved = cfg.get(NAME_KEY).and_then(Value::as_str).filter(|n| !n.trim().is_empty());
    chosen_name().unwrap_or_else(|| saved.unwrap_or(host_name).to_owned())
}

/// The name and id this install is announced under, saving what is not saved yet. A config that cannot be saved is logged
/// and the host name used, with an id that lasts until Relay stops.
pub fn identity(settings: &relay_config::Settings, host_name: &str) -> (String, String) {
    let saved = settings.update::<(String, String), ()>(|cfg| {
        let name = name_in(cfg, host_name);
        let id = cfg.get(ID_KEY).and_then(Value::as_str).filter(|i| !i.is_empty()).map_or_else(new_id, str::to_owned);
        if let Some(c) = cfg.as_object_mut() {
            if c.get(NAME_KEY).and_then(Value::as_str).is_none_or(|n| n.trim().is_empty()) && !name.is_empty() {
                c.insert(NAME_KEY.to_owned(), json!(name));
            }
            c.insert(ID_KEY.to_owned(), json!(id));
        }
        Ok((name, id))
    });
    if let Ok(Ok((identity, _))) = saved {
        identity
    } else {
        tracing::warn!("the name panels know Relay by could not be saved");
        (host_name.to_owned(), new_id())
    }
}

fn new_id() -> String {
    format!("{:016x}", rand::random::<u64>())
}

/// Save the name panels already know a Mac by: its computer name, which is what Relay 2.0 announced.
pub fn save_computer_name(settings: &relay_config::Settings) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let Ok(out) = std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output() else { return };
    let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if !out.status.success() || name.is_empty() {
        return;
    }
    let saved = settings.update::<(), ()>(|cfg| {
        if let Some(c) = cfg.as_object_mut() {
            c.insert(NAME_KEY.to_owned(), json!(name));
        }
        Ok(())
    });
    if saved.is_err() {
        tracing::warn!("the computer's name could not be saved for panels to find Relay by");
    }
}

/// One DNS label's worth of an install name: printable, no dots, bounded.
pub fn clean_label(text: &str) -> String {
    let printable: String = text.chars().filter(|c| !c.is_control()).collect::<String>().replace('.', " ");
    let mut out = String::new();
    for c in printable.trim().chars() {
        if out.len() + c.len_utf8() > 63 {
            break;
        }
        out.push(c);
    }
    out.trim().to_owned()
}

/// `relay-<name>` made of letters, digits and hyphens, for the A record.
pub fn host_label(name: &str) -> String {
    let mut slug = String::new();
    let mut gap = false;
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            if gap && !slug.is_empty() {
                slug.push('-');
            }
            gap = false;
            slug.push(c);
        } else {
            gap = true;
        }
    }
    let slug: String = slug.chars().take(40).collect::<String>().trim_matches('-').to_owned();
    format!("relay-{}", if slug.is_empty() { "install" } else { &slug })
}

/// What is announced now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Where {
    pub ip: String,
    pub port: u16,
    /// The ports modules serve pages on, by listener key (`<module>.<listener>`): a TXT entry of that name for each.
    pub listeners: Vec<(String, u16)>,
}

/// Which address to announce, from the discovery network's and those the viewer pages answer on: the first the two share.
/// Failing that one of the viewers' own, so a panel is never sent where nothing listens; the flag says they differ.
pub fn address_for(discovery: &[String], viewers: &[String]) -> (Option<String>, bool) {
    let everywhere = viewers.iter().any(|h| h == "0.0.0.0");
    if let Some(ip) = discovery.iter().find(|ip| everywhere || viewers.contains(ip)) {
        return (Some(ip.clone()), false);
    }
    if discovery.is_empty() {
        return (None, false);
    }
    (viewers.iter().find(|h| *h != crate::listen::LOOPBACK).cloned(), true)
}

type Start = Box<dyn FnMut() -> Result<ServiceDaemon, mdns_sd::Error> + Send>;

pub struct Announcer {
    name: String,
    version: String,
    id: String,
    start: Start,
    daemon: Option<ServiceDaemon>,
    announced: Option<(Where, String)>,
    /// When a daemon that did not start is tried again, and the pause that led to then.
    retry: Option<(Instant, Duration)>,
    pause: Duration,
}

fn labelled(name: &str) -> String {
    let name = clean_label(name);
    if name.is_empty() {
        "Relay".to_owned()
    } else {
        name
    }
}

impl Announcer {
    pub fn new(name: &str, version: &str, id: &str) -> Self {
        Self::starting_with(name, version, id, Box::new(ServiceDaemon::new), RETRY_FIRST)
    }

    /// [`Announcer::new`] with the daemon's maker and the first retry pause given.
    pub fn starting_with(name: &str, version: &str, id: &str, start: Start, pause: Duration) -> Self {
        Self { name: labelled(name), version: version.to_owned(), id: id.to_owned(), start, daemon: None, announced: None, retry: None, pause }
    }

    pub fn current(&self) -> Option<&Where> {
        self.announced.as_ref().map(|(w, _)| w)
    }

    /// The sentence for the admin page while discovery cannot start.
    pub fn problem(&self) -> Option<&'static str> {
        self.retry
            .map(|_| "Relay cannot announce itself on the network, so panels and phones that look for it by name will not find it. It keeps trying.")
    }

    /// Take another name (an import brought the one panels know); the next [`Announcer::update`] announces it.
    pub fn rename(&mut self, name: &str) {
        let name = labelled(name);
        if name != self.name {
            self.update(None);
            self.name = name;
        }
    }

    /// Announce at `ip`:`port`, or stop announcing when there is no address. Does nothing when nothing changed.
    pub fn update(&mut self, at: Option<Where>) {
        if self.announced.as_ref().map(|(w, _)| w) == at.as_ref() {
            return;
        }
        if let (Some(daemon), Some((_, fullname))) = (&self.daemon, self.announced.take()) {
            let _ = daemon.unregister(&fullname);
        }
        let Some(at) = at else { return };
        if self.daemon.is_none() && !self.started() {
            return;
        }
        let host = format!("{}.local.", host_label(&self.name));
        let mut props = vec![("v", self.version.clone()), ("name", self.name.clone()), ("id", self.id.clone()), ("path", "/".to_owned())];
        props.extend(at.listeners.iter().map(|(key, port)| (key.as_str(), port.to_string())));
        let info = match ServiceInfo::new(SERVICE, &self.name, &host, at.ip.as_str(), at.port, &props[..]) {
            Ok(info) => info,
            Err(e) => {
                tracing::warn!(error = %e, "Panel announcement could not be built");
                return;
            }
        };
        let fullname = info.get_fullname().to_owned();
        if let Some(daemon) = &self.daemon {
            match daemon.register(info) {
                Ok(()) => self.announced = Some((at, fullname)),
                Err(e) => tracing::warn!(error = %e, "Panel announcement stopped"),
            }
        }
    }

    /// Start the daemon unless a failed try is still being waited out. Logged once, not at every try.
    fn started(&mut self) -> bool {
        if self.retry.is_some_and(|(at, _)| Instant::now() < at) {
            return false;
        }
        match (self.start)() {
            Ok(d) => {
                self.daemon = Some(d);
                self.retry = None;
                true
            }
            Err(e) => {
                let pause = if let Some((_, last)) = self.retry {
                    (last * 2).min(RETRY_MAX)
                } else {
                    tracing::warn!(error = %e, "Panel announcement could not start; trying again later");
                    self.pause
                };
                self.retry = Some((Instant::now() + pause, pause));
                false
            }
        }
    }

    /// Say goodbye and release the multicast socket.
    pub fn stop(&mut self) {
        self.update(None);
        if let Some(daemon) = self.daemon.take() {
            let _ = daemon.shutdown();
        }
    }
}

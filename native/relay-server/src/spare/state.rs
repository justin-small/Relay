//! `spare.json`: what this computer remembers about being one of two (its role, the other computer, the secret between them).
//! It is about this computer, so it is never copied to the other one.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::files::Nic;
use super::rules::{Leaving, Role, Said};

pub const FILE: &str = "spare.json";
/// What the shared secret is sealed for.
pub const PURPOSE: &str = "spare:link";
/// The first port tried for the link between the two.
pub const PORT: u16 = 8447;

const MAX_LIST: usize = 64;
const MAX_ADDRESSES: usize = 16;
const MAX_TEXT: usize = 200;

/// What the two tell each other every second.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Beat {
    pub said: Said,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub leaving: Option<Leaving>,
    /// Where this side is reached, and the port of its end of the link.
    #[serde(default)]
    pub addresses: Vec<String>,
    /// The address its end of the link keeps to; empty when that is open on all of them.
    #[serde(default)]
    pub link: Vec<String>,
    #[serde(default)]
    pub port: u16,
    /// The names it goes by, which the shared certificate has to carry.
    #[serde(default)]
    pub dns: Vec<String>,
    #[serde(default)]
    pub nics: Vec<Nic>,
    /// The ports the active one serves, by listener.
    #[serde(default)]
    pub listeners: BTreeMap<String, u16>,
    /// The buildings whose captions run (`""` is the first).
    #[serde(default)]
    pub captions: BTreeSet<String>,
    /// Sentences for the operator: what would not work if this side took over.
    #[serde(default)]
    pub problems: Vec<String>,
    /// The command that lets this side hold the shared address, when it cannot yet.
    #[serde(default)]
    pub permit: String,
    /// When this side last finished a copy, in Unix seconds.
    #[serde(default)]
    pub copied: u64,
    /// The pairing is over: the one told this goes back to a new install.
    #[serde(default)]
    pub removed: bool,
    /// The spare left the pair: the one told this goes on alone and keeps everything.
    #[serde(default)]
    pub left: bool,
}

fn cut(text: &mut String, max: usize) {
    if text.chars().count() > max || text.chars().any(char::is_control) {
        *text = text.chars().filter(|c| !c.is_control()).take(max).collect();
    }
}

impl Beat {
    /// Bounded, and with only addresses and names a certificate and a socket can use.
    pub fn cleaned(mut self) -> Self {
        cut(&mut self.name, 60);
        cut(&mut self.version, 40);
        cut(&mut self.permit, 1000);
        for list in [&mut self.addresses, &mut self.link] {
            list.retain(|a| a.parse::<std::net::Ipv4Addr>().is_ok());
            list.truncate(MAX_ADDRESSES);
        }
        self.dns.retain(|d| !d.is_empty() && d.len() <= 253 && d.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_')));
        self.dns.truncate(MAX_ADDRESSES);
        self.nics.truncate(MAX_LIST);
        self.problems.truncate(MAX_ADDRESSES);
        self.problems.iter_mut().for_each(|p| cut(p, 2 * MAX_TEXT));
        while self.listeners.len() > MAX_LIST {
            self.listeners.pop_last();
        }
        while self.captions.len() > MAX_LIST {
            self.captions.pop_last();
        }
        self
    }
}

/// The other computer, as last heard.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub said: Said,
    pub name: String,
    pub addresses: Vec<String>,
    #[serde(default)]
    pub link: Vec<String>,
    pub port: u16,
    pub dns: Vec<String>,
    pub nics: Vec<Nic>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Saved {
    pub me: Said,
    /// Set by the takeover itself for the start that follows it. Without it Relay starts as a standby, whatever it was
    /// before, until it has asked the other one.
    #[serde(default)]
    pub go: bool,
    /// Why it took over, for the timeline.
    #[serde(default)]
    pub why: String,
    /// The buildings whose captions ran here, and when that was last so.
    #[serde(default)]
    pub captions: BTreeSet<String>,
    #[serde(default)]
    pub captions_at: u64,
    /// Sealed.
    pub secret: String,
    #[serde(default)]
    pub port: u16,
    /// Both Relays run on this computer (a trial, or a test).
    #[serde(default)]
    pub same_computer: bool,
    pub peer: Peer,
    #[serde(default)]
    pub copied: u64,
    /// The operator ended the pairing and the spare has not been told yet.
    #[serde(default)]
    pub removed: bool,
    /// The other one ended the pairing: at the next start this computer becomes a new install.
    #[serde(default)]
    pub forget: bool,
    /// It becomes one because it left the pair itself.
    #[serde(default)]
    pub left: bool,
    /// When a takeover last failed to start.
    #[serde(default)]
    pub failed_at: u64,
    /// The term and whether the data was its own, before the last takeover, for one that fails.
    #[serde(default)]
    pub before: Option<(u64, bool)>,
    /// It was in charge when it last ran, and has not met the other one since.
    #[serde(default)]
    pub was_active: bool,
}

impl Saved {
    /// A pairing just made. `secret` is sealed.
    pub fn new(me: Said, secret: String, port: u16, same_computer: bool, peer: Peer) -> Self {
        Self {
            me,
            go: false,
            why: String::new(),
            captions: BTreeSet::new(),
            captions_at: 0,
            secret,
            port,
            same_computer,
            peer,
            copied: 0,
            removed: false,
            forget: false,
            left: false,
            failed_at: 0,
            before: None,
            was_active: false,
        }
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// `Ok(None)` when this computer is not one of two. A file that cannot be read is an error, never "not paired": starting as
/// if alone could put two Relays in charge.
pub fn load(dir: &Path) -> Result<Option<Saved>, String> {
    match std::fs::read_to_string(path(dir)) {
        Ok(text) => serde_json::from_str(&text).map(Some).map_err(|e| format!("spare.json is not valid: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("spare.json could not be read: {e}")),
    }
}

pub fn store(dir: &Path, saved: Option<&Saved>) -> std::io::Result<()> {
    let path = path(dir);
    let Some(saved) = saved else {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    let text = serde_json::to_string_pretty(saved).map_err(std::io::Error::other)?;
    relay_config::private::write_private(&path, &dir.join(".spare.json.tmp"), &text)?;
    relay_config::private::restrict(&path);
    Ok(())
}

/// A new computer's id, or the secret between two.
pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut buf);
    super::files::hex(&buf)
}

pub fn standby(id: String) -> Said {
    Said { id, role: Role::Standby, term: 0, fresh: false, ready: false, yielding: false }
}

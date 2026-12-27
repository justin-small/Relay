//! What tells one device on the network from another, and how a found one is added. Core knows no product: each module lists
//! the devices it works with as [`Sign`]s ([`crate::Module::signs`]) and turns one the operator picked into a request to its own
//! add route ([`crate::Module::adopt`]). A module that searches the network asks for all of them through [`FINDS`] and names no
//! other module.
//!
//! A [`Probe`] only ever asks a question. It must change nothing on whatever answers, which may be any product at all.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;

use crate::future::BoxFuture;

/// `Arc<FindsCap>`, from the server: every module's signs, and what each makes of a device.
pub const FINDS: &str = "core.finds";
/// `Arc<LookCap>`, from the server: what this computer can see of its networks without asking any one device.
pub const LOOK: &str = "core.look";

/// Printers print whatever arrives on these, so nothing is ever sent to or opened on them.
pub const NEVER: std::ops::RangeInclusive<u16> = 9100..=9109;

/// A service a device announced over mDNS.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Service {
    /// `_ndi._tcp`, lowercase.
    pub kind: String,
    /// The instance's own name.
    pub name: String,
    pub host: String,
    pub port: u16,
    pub ips: Vec<String>,
    /// Its TXT items, keys lowercase.
    pub text: BTreeMap<String, String>,
}

/// Everything learned about one address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub ip: String,
    /// `aa:bb:cc:dd:ee:ff`, or empty: only known for a device on a network this computer is on.
    pub mac: String,
    /// Who made its network port, from the MAC address.
    pub maker: String,
    pub hostname: String,
    pub services: Vec<Service>,
    /// TCP ports that accepted a connection.
    pub ports: Vec<u16>,
    /// The title, server name and sign-in name of its web pages.
    pub web: String,
    pub snmp_descr: String,
    /// `sysObjectID`, dotted.
    pub snmp_id: String,
    /// It is the way out of a network this computer is on.
    pub gateway: bool,
}

impl Facts {
    pub fn service(&self, kind: &str) -> Option<&Service> {
        self.services.iter().find(|s| s.kind == kind)
    }
}

/// One piece of circumstantial evidence. Words are compared without regard to case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clue {
    /// It announces this service type.
    Announces(&'static str),
    /// It announces this service type, and its name or details contain the word.
    AnnouncesWord(&'static str, &'static str),
    Port(u16),
    Web(&'static str),
    Hostname(&'static str),
    Maker(&'static str),
    Snmp(&'static str),
    /// Its `sysObjectID` is this or under it.
    SnmpId(&'static str),
    Gateway,
}

fn has(hay: &str, word: &str) -> bool {
    hay.to_lowercase().contains(&word.to_lowercase())
}

impl Clue {
    pub fn fits(&self, f: &Facts) -> bool {
        match self {
            Self::Announces(kind) => f.service(kind).is_some(),
            Self::AnnouncesWord(kind, word) => f.services.iter().any(|s| s.kind == *kind && (has(&s.name, word) || s.text.values().any(|v| has(v, word)))),
            Self::Port(p) => f.ports.contains(p),
            Self::Web(word) => has(&f.web, word),
            Self::Hostname(word) => has(&f.hostname, word),
            Self::Maker(word) => has(&f.maker, word),
            Self::Snmp(word) => has(&f.snmp_descr, word),
            Self::SnmpId(id) => f.snmp_id.strip_prefix(id).is_some_and(|rest| rest.is_empty() || rest.starts_with('.')),
            Self::Gateway => f.gateway,
        }
    }

    /// Why this counts, for the operator.
    pub fn why(&self) -> String {
        match self {
            Self::Announces(kind) | Self::AnnouncesWord(kind, _) => format!("announces {kind}"),
            Self::Port(p) => format!("port {p} is open"),
            Self::Web(word) => format!("its web page says {word}"),
            Self::Hostname(word) => format!("its name contains {word}"),
            Self::Maker(word) => format!("made by {word}"),
            Self::Snmp(_) | Self::SnmpId(_) => "its SNMP description".to_owned(),
            Self::Gateway => "it is the way out of this network".to_owned(),
        }
    }
}

/// What a device said in answer to a [`Probe`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// The model as a person reads it.
    pub model: String,
    /// The name the device was given.
    pub name: String,
    /// What the module's `adopt` needs back: a model id, an address, a channel count.
    pub key: String,
    /// How sure the answer makes it, in percent.
    pub sure: u8,
    /// Fields of the sign that must be filled in for this one (it said it wants a password).
    pub needs: &'static [&'static str],
}

impl Answer {
    /// An answer only this product gives.
    pub fn new(model: impl Into<String>, name: impl Into<String>) -> Self {
        Self { model: model.into(), name: name.into(), key: String::new(), sure: 99, needs: &[] }
    }

    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = key.into();
        self
    }

    #[must_use]
    pub fn sure(mut self, percent: u8) -> Self {
        self.sure = percent.min(99);
        self
    }

    #[must_use]
    pub fn needs(mut self, fields: &'static [&'static str]) -> Self {
        self.needs = fields;
        self
    }
}

/// Where a question goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// Connect, send, and read what comes. An empty question waits for a device that speaks first.
    Tcp(u16),
    Udp(u16),
    /// UDP to each address and to a multicast group too.
    Group(u16, [u8; 4]),
    /// UDP from the port it is sent to, because devices answer to that port. Asked only while the module is off: a module that
    /// is on listens there itself.
    Same(u16),
    /// One SNMP value; `reads` is given its text.
    Snmp(&'static [u32]),
}

/// A read-only question, and how to tell from the reply that this is the product.
pub struct Probe {
    pub way: Way,
    pub ask: fn() -> Vec<u8>,
    /// Given everything read so far, so a reply that comes in pieces is tried again as it grows. Untrusted bytes.
    pub reads: fn(&[u8]) -> Option<Answer>,
}

/// One thing the operator fills in to add a device.
pub struct Field {
    pub id: &'static str,
    pub label: &'static str,
    pub secret: bool,
    pub required: bool,
    /// `(value, label)`; empty is a text box.
    pub choices: &'static [(&'static str, &'static str)],
}

impl Field {
    pub const fn text(id: &'static str, label: &'static str) -> Self {
        Self { id, label, secret: false, required: false, choices: &[] }
    }
    pub const fn secret(id: &'static str, label: &'static str) -> Self {
        Self { id, label, secret: true, required: false, choices: &[] }
    }
    pub const fn choice(id: &'static str, label: &'static str, choices: &'static [(&'static str, &'static str)]) -> Self {
        Self { id, label, secret: false, required: true, choices }
    }
    #[must_use]
    pub const fn required(mut self) -> Self {
        self.required = true;
        self
    }
}

/// How a found one is set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setup {
    /// `adopt` gives the request that adds it.
    Add,
    /// The module finds its own devices: switching it on is all there is to do.
    SwitchOn,
    /// Known, but not something to add; the sentence says why.
    Listed(&'static str),
    /// A computer, which says only what something else runs on.
    Computer,
}

/// A kind of device a module knows.
pub struct Sign {
    /// Unique in the module.
    pub id: &'static str,
    pub what: &'static str,
    pub probes: &'static [Probe],
    /// Each with how sure it alone makes it, in percent.
    pub clues: &'static [(Clue, u8)],
    pub setup: Setup,
    pub fields: &'static [Field],
}

/// The device the operator picked.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub sign: String,
    pub facts: Facts,
    pub answer: Option<Answer>,
    /// The name to give it.
    pub name: String,
    pub fields: BTreeMap<String, String>,
}

impl Found {
    pub fn field(&self, id: &str) -> &str {
        self.fields.get(id).map_or("", |v| v.trim())
    }

    pub fn key(&self) -> &str {
        self.answer.as_ref().map_or("", |a| a.key.as_str())
    }
}

/// The request to the module's own route that adds a device, with that route's checks and permission.
#[derive(Clone, Debug, PartialEq)]
pub struct Adopt {
    pub method: &'static str,
    pub path: &'static str,
    pub body: Value,
    /// What the operator still has to do afterwards, or empty.
    pub then: &'static str,
}

impl Adopt {
    pub fn new(method: &'static str, path: &'static str, body: Value) -> Self {
        Self { method, path, body, then: "" }
    }

    #[must_use]
    pub fn then(mut self, sentence: &'static str) -> Self {
        self.then = sentence;
        self
    }
}

/// A question for a [`Probe`]: the web page at `path`.
pub fn get(path: &str) -> Vec<u8> {
    format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nUser-Agent: Relay\r\nConnection: close\r\n\r\n").into_bytes()
}

/// The status and body of an answer to [`get`], once its headers are all there.
pub fn page(answer: &[u8]) -> Option<(u16, String)> {
    let text = String::from_utf8_lossy(answer);
    let (head, body) = text.split_once("\r\n\r\n")?;
    let status = head.strip_prefix("HTTP/1.")?.split_whitespace().nth(1)?.parse().ok()?;
    Some((status, body.to_owned()))
}

/// The JSON object in an answer to [`get`], once it is whole.
pub fn json(answer: &[u8]) -> Option<Value> {
    let (status, body) = page(answer)?;
    let object = body.get(body.find('{')?..=body.rfind('}')?)?;
    if status == 200 { serde_json::from_str(object).ok() } else { None }
}

/// `list` with one more in it, or a sentence when the module is full. For a module whose route saves its whole list.
///
/// # Errors
/// The list is full.
pub fn with_one_more(list: &Value, most: usize, new: Value) -> Result<Vec<Value>, &'static str> {
    let mut all = list.as_array().cloned().unwrap_or_default();
    if all.len() >= most {
        return Err("That list is full. Take one out first.");
    }
    all.push(new);
    Ok(all)
}

/// A module and what it can recognise.
#[derive(Clone)]
pub struct Known {
    pub module: &'static str,
    pub name: &'static str,
    pub enabled: bool,
    pub signs: &'static [Sign],
}

pub trait Finds: Send + Sync + 'static {
    /// The modules with signs.
    fn known(&self) -> Vec<Known>;
    /// Whether the module's saved settings already hold one of these addresses or names.
    fn holds(&self, module: &str, names: &[String]) -> bool;
    /// The request that adds `found`.
    ///
    /// # Errors
    /// A sentence for the operator.
    fn adopt(&self, module: &str, found: &Found) -> Result<Adopt, &'static str>;
}

pub struct FindsCap(pub Arc<dyn Finds>);

/// A device this computer's system has spoken to on a network it is on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Neighbour {
    pub ip: String,
    pub mac: String,
}

/// An IPv4 network this computer is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Network {
    /// This computer's address on it.
    pub address: std::net::Ipv4Addr,
    pub prefix: u8,
    pub gateway: Option<std::net::Ipv4Addr>,
}

pub trait Look: Send + Sync + 'static {
    /// The networks a traffic class reaches directly: its port's when it is routed, else every real port's.
    fn networks(&self, class: &'static str) -> BoxFuture<'_, Vec<Network>>;
    /// Listen for mDNS announcements on those networks, asking for `kinds` (`_ndi._tcp`) and for whatever else is offered.
    fn announced(&self, class: &'static str, kinds: Vec<&'static str>, time: std::time::Duration) -> BoxFuture<'_, Vec<Service>>;
    /// The system's address table.
    fn neighbours(&self) -> BoxFuture<'_, Vec<Neighbour>>;
}

pub struct LookCap(pub Arc<dyn Look>);

/// A module's settings as its [`crate::Module::adopt`] is given them: whole, so that a route which saves everything it is sent loses
/// nothing, but for the secrets, which it keeps when they are not sent. Not [`crate::Module::public`], which may leave things out.
pub fn settings_to_add_to(module: &dyn crate::Module, stored: &Value) -> Value {
    let mut out = module.clean(stored);
    if let Some(o) = out.as_object_mut() {
        // Only text is a secret of its own. A list named there holds the devices, and saving without it would drop them.
        for secret in module.secret_settings() {
            if o.get(*secret).is_some_and(Value::is_string) {
                o.remove(*secret);
            }
        }
    }
    out
}

/// Whether any text in `value` is, or is a web address at, one of `names`.
pub fn mentions(value: &Value, names: &[String]) -> bool {
    match value {
        Value::String(s) => {
            let host = url::Url::parse(s).ok().and_then(|u| u.host_str().map(str::to_owned));
            names.iter().filter(|n| !n.is_empty()).any(|n| s.eq_ignore_ascii_case(n) || host.as_ref().is_some_and(|h| h.eq_ignore_ascii_case(n)))
        }
        Value::Array(a) => a.iter().any(|v| mentions(v, names)),
        Value::Object(o) => o.values().any(|v| mentions(v, names)),
        _ => false,
    }
}

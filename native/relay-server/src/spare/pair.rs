//! Making two computers one pair. The main one shows a code; the spare sends it to the main one's operator port and gets what
//! the two then share: the panel key, the key that opens sealed settings, and a secret for the link between them.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hyper::Method;
use serde::{Deserialize, Serialize};

use super::codes::{Code, Codes};
use super::files::Nic;
use super::link::{Client, Failed, Trust};
use super::rules::{Role, Said};
use super::state::{self, Beat, Peer, Saved};
use super::{blocking, can_read, lock, port, Spare, NOT_SAVED};

/// Where a spare asks.
pub const ADDRESS: &str = "/api/spare/pair";
const ANSWER: Duration = Duration::from_secs(20);
/// Long enough for the page that says it worked to reach the browser.
const SHOWN: Duration = Duration::from_secs(1);

/// How long the other one gets to hear that this one leaves.
const LEAVING: Duration = Duration::from_secs(6);

const NOT_PAIRED: &str = "This computer is not a spare.";
const RUNNING: &str = "Relay is running on this computer. Stop it first.";
const IN_CHARGE: &str = "This computer was in charge when Relay last ran here, so it is not the spare. End the pairing on the Spare server page instead.";
const NEWEST: &str = "This computer was in charge last and may hold the newest changes. Start Relay on both computers, wait until this one has copied the other, then try again.";
const HAS_ONE: &str = "This Relay already has a spare. Remove it on the Spare server page first.";
const NO_CERT: &str = "The operator panel's certificate could not be read.";

/// What the spare says when it asks.
#[derive(Debug, Serialize, Deserialize)]
pub struct Ask {
    pub code: String,
    /// What it will say of itself every second from now on.
    pub me: Beat,
}

/// What it gets.
#[derive(Serialize, Deserialize)]
pub struct Given {
    secret: String,
    /// The panel's private key and certificate, as PEM.
    key: String,
    certificate: String,
    /// The key that opens sealed settings, as `SecretBox::export` gives it.
    vault: String,
    main: Beat,
    same_computer: bool,
}

/// A socket for the link on the usual port, else on any. The two have not met yet, so it is open everywhere at first.
fn open_port() -> Result<(std::net::TcpListener, u16), String> {
    let (sockets, port) = port::open(&[port::EVERYWHERE.to_owned()], 0)?;
    sockets.into_iter().next().map(|l| (l, port)).ok_or_else(|| "it could not be opened".to_owned())
}

fn plain_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn peer_of(beat: &Beat) -> Peer {
    Peer { said: beat.said.clone(), name: beat.name.clone(), addresses: beat.addresses.clone(), link: beat.link.clone(), port: beat.port, dns: beat.dns.clone(), nics: beat.nics.clone() }
}

impl Spare {
    fn first_beat(&self, said: Said, port: u16) -> Beat {
        let inner = lock(&self.inner);
        let nics: Vec<Nic> = inner.mine.nics.clone();
        Beat {
            said,
            name: self.name.clone(),
            version: self.version.clone(),
            leaving: None,
            addresses: inner.mine.addresses.clone(),
            link: Vec::new(),
            port,
            dns: inner.mine.dns.clone(),
            nics,
            listeners: std::collections::BTreeMap::new(),
            captions: std::collections::BTreeSet::new(),
            problems: Vec::new(),
            permit: String::new(),
            copied: 0,
            removed: false,
            left: false,
        }
    }

    /// Put a new pairing in place of whatever was known. Blocks.
    fn begin_pair(&self, saved: Saved, secret: &str, port: std::net::TcpListener, at: IpAddr) -> bool {
        let before = {
            let mut inner = lock(&self.inner);
            let before = (inner.saved.replace(saved), std::mem::replace(&mut inner.secret, secret.to_owned()));
            inner.client = None;
            inner.heard = None;
            inner.met = false;
            inner.told = false;
            inner.at = Some(at);
            inner.leaving = None;
            inner.started = Instant::now();
            inner.armed = false;
            before
        };
        if let Err(e) = self.persist() {
            tracing::error!("the pairing could not be written down: {e}");
            let mut inner = lock(&self.inner);
            (inner.saved, inner.secret) = before;
            return false;
        }
        *lock(&self.bound) = Some(port);
        true
    }

    /// A code for a new spare, which works once.
    pub(super) async fn make_code(&self) -> Result<String, &'static str> {
        if self.is_paired() {
            return Err(HAS_ONE);
        }
        let pin = blocking(|| crate::tls::on_disk(&crate::tls::cert_dir())).await.flatten().ok_or(NO_CERT)?.0;
        Ok(lock(&self.codes).make(&pin))
    }

    /// The main one's half: the code is right, so make the pair.
    pub(super) async fn give(self: &Arc<Self>, ask: Ask, from: IpAddr) -> Result<Given, (u16, String)> {
        let no = |status: u16, why: &str| Err((status, why.to_owned()));
        let code = ask.code;
        let spent = lock(&self.codes).spend(&code);
        if let Err(why) = spent {
            return no(403, why);
        }
        if self.is_paired() {
            return no(409, HAS_ONE);
        }
        let theirs = ask.me.cleaned();
        if !plain_id(&theirs.said.id) || theirs.port == 0 {
            return no(422, "That is not a Relay asking to be a spare.");
        }
        if !can_read(&theirs.version, &self.version) {
            return no(409, "The spare runs an older Relay than this one. Update Relay on the spare, then make a new code.");
        }
        let me = Arc::clone(self);
        blocking(move || me.give_now(&theirs, from)).await.unwrap_or_else(|| no(500, NOT_SAVED))
    }

    fn give_now(&self, theirs: &Beat, from: IpAddr) -> Result<Given, (u16, String)> {
        let failed = |why: String| {
            tracing::error!("the spare could not be paired: {why}");
            (500, "The spare could not be paired. See the log.".to_owned())
        };
        let dir = crate::tls::cert_dir();
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).map_err(|e| failed(e.to_string()));
        let (key, certificate) = (read("admin.key")?, read("admin.crt")?);
        let vault = self.settings.secretbox().export().map_err(|_| failed("the settings key could not be read".into()))?;
        let secret = state::random_hex(32);
        let sealed = self.settings.secretbox().seal(&secret, state::PURPOSE).map_err(|_| failed("the secret could not be sealed".into()))?;
        let (listener, port) = open_port().map_err(failed)?;
        let old = lock(&self.inner).saved.as_ref().map(|s| s.me.clone());
        let me = Said {
            term: old.as_ref().map_or(0, |o| o.term).max(theirs.said.term).saturating_add(1),
            id: old.map_or_else(|| state::random_hex(16), |o| o.id),
            role: Role::Active,
            fresh: true,
            ready: true,
            yielding: false,
        };
        let mine = self.first_beat(me.clone(), port);
        let same_computer = from.is_loopback() || mine.addresses.iter().any(|a| *a == from.to_string());
        let saved = Saved::new(me, sealed, port, same_computer, peer_of(theirs));
        if !self.begin_pair(saved, &secret, listener, from) {
            return Err((500, NOT_SAVED.to_owned()));
        }
        self.paired.send_modify(|n| *n = n.wrapping_add(1));
        Ok(Given { secret, key, certificate, vault, main: mine, same_computer })
    }

    /// The spare's half: ask the Relay at `at` with the code its page shows. The error is a sentence for whoever typed them.
    pub async fn join(self: &Arc<Self>, at: &str, typed: &str) -> Result<(), String> {
        let Some(code) = Code::read(typed) else { return Err("That is not a whole pairing code. It has 24 letters and digits.".to_owned()) };
        let targets = places(at).await;
        if targets.is_empty() {
            return Err("Type the main Relay's address, like 192.168.1.20.".to_owned());
        }
        let me = Arc::clone(self);
        let (listener, port) = blocking(move || {
            me.read_facts();
            open_port()
        })
        .await
        .unwrap_or_else(|| Err("it did not finish".into()))
        .map_err(|e| format!("The port between the two computers could not be opened: {e}."))?;
        let id = state::random_hex(16);
        let ask = Ask { code: code.secret.clone(), me: self.first_beat(state::standby(id.clone()), port) };
        let ask = serde_json::to_value(ask).map_err(|_| NOT_SAVED.to_owned())?;
        let client = Client::new(Trust::Maker(code), "").map_err(|_| "This computer cannot make a secure connection.".to_owned())?;
        let mut why = "Nothing answered there. Check the address, and that the main Relay is running.".to_owned();
        for to in targets {
            match client.json(to, Method::POST, ADDRESS, Some(&ask), ANSWER).await {
                Ok(answer) => {
                    let given: Given = serde_json::from_value(answer).map_err(|_| "The main Relay gave an answer this one does not understand. Update both to the same version.".to_owned())?;
                    let me = Arc::clone(self);
                    blocking(move || me.become_spare(id, given, listener, port, to.ip())).await.unwrap_or_else(|| Err(NOT_SAVED.to_owned()))?;
                    let me = Arc::clone(self);
                    tokio::spawn(async move {
                        tokio::time::sleep(SHOWN).await;
                        me.change.send_replace(true);
                    });
                    return Ok(());
                }
                Err(Failed::Unreachable) => {}
                Err(Failed::Stranger) => "The Relay at that address did not make this code. Check the address and the code.".clone_into(&mut why),
                Err(Failed::Refused(404, _)) => return Err("The main Relay is too old to have a spare. Update it first.".to_owned()),
                Err(Failed::Refused(_, said)) if !said.is_empty() => return Err(said),
                Err(_) => "The main Relay did not give an answer. Try again.".clone_into(&mut why),
            }
        }
        Err(why)
    }

    fn become_spare(&self, id: String, given: Given, listener: std::net::TcpListener, port: u16, at: IpAddr) -> Result<(), String> {
        let main = given.main.cleaned();
        if !plain_id(&main.said.id) || main.port == 0 {
            return Err("The main Relay gave an answer this one does not understand. Update both to the same version.".to_owned());
        }
        let secretbox = self.settings.secretbox();
        crate::tls::adopt(&crate::tls::cert_dir(), &given.key, &given.certificate).map_err(|e| {
            tracing::error!("the main Relay's panel key could not be saved: {e}");
            NOT_SAVED.to_owned()
        })?;
        secretbox.adopt(&given.vault).map_err(|_| "The key that opens the main Relay's settings could not be saved on this computer.".to_owned())?;
        let sealed = secretbox.seal(&given.secret, state::PURPOSE).map_err(|_| NOT_SAVED.to_owned())?;
        let saved = Saved::new(state::standby(id), sealed, port, given.same_computer, peer_of(&main));
        if self.begin_pair(saved, &given.secret, listener, at) {
            Ok(())
        } else {
            Err(NOT_SAVED.to_owned())
        }
    }

    /// End the pairing from the active side. The spare is told as soon as it is reached.
    pub(super) async fn remove(self: &Arc<Self>) -> Option<String> {
        let name = {
            let mut inner = lock(&self.inner);
            let saved = inner.saved.as_mut().filter(|s| !s.removed)?;
            saved.removed = true;
            saved.peer.name.clone()
        };
        *lock(&self.codes) = Codes::default();
        self.persist_soon().await;
        Some(name)
    }

    /// End the pairing from the spare's side. This computer becomes a new install at its next start and the other one goes on
    /// alone. True when the other one has heard it; one that has not still lists this spare until it is removed there.
    pub async fn leave(self: &Arc<Self>) -> Result<bool, &'static str> {
        {
            let mut inner = lock(&self.inner);
            let saved = inner.saved.as_mut().filter(|s| !s.removed && !s.forget).ok_or(NOT_PAIRED)?;
            if saved.me.role == Role::Active || saved.go {
                return Err(IN_CHARGE);
            }
            // It was in charge last, as far as it knows: its data may be the only copy of the newest changes.
            if saved.me.fresh {
                return Err(NEWEST);
            }
            (saved.forget, saved.left) = (true, true);
        }
        let me = Arc::clone(self);
        if !matches!(blocking(move || me.persist()).await, Some(Ok(()))) {
            if let Some(saved) = lock(&self.inner).saved.as_mut() {
                (saved.forget, saved.left) = (false, false);
            }
            return Err(NOT_SAVED);
        }
        let told = tokio::time::timeout(LEAVING, self.say()).await.unwrap_or(false);
        self.change.send_replace(true);
        Ok(told)
    }

    /// [`Self::leave`] from the keyboard, with Relay stopped. The answer is a sentence either way.
    pub async fn leave_stopped(self: &Arc<Self>) -> Result<&'static str, &'static str> {
        let port = lock(&self.inner).saved.as_ref().map(|s| s.port).ok_or(NOT_PAIRED)?;
        // A Relay that runs would write its own state over this, and go on as a spare that the other one has let go.
        let link = tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port));
        if tokio::time::timeout(Duration::from_secs(2), link).await.is_ok_and(|r| r.is_ok()) {
            return Err(RUNNING);
        }
        self.leave().await.map(left)
    }
}

/// What to say once this computer has left the pair; `told` is what [`Spare::leave`] gave.
pub const fn left(told: bool) -> &'static str {
    if told {
        "This computer is no longer a spare. It starts as a new install, and its copy is kept in the backups folder."
    } else {
        "This computer is no longer a spare. It starts as a new install, and its copy is kept in the backups folder. The other computer did not answer, so remove the spare on its Spare server page too."
    }
}

/// The operator port at an address as typed: `192.168.1.20`, `relay.local:8443`, or one copied out of a browser.
async fn places(typed: &str) -> Vec<SocketAddr> {
    let plain = typed.trim();
    let plain = plain.split_once("://").map_or(plain, |(_, rest)| rest).split('/').next().unwrap_or_default();
    let (host, ports) = match plain.rsplit_once(':').and_then(|(h, p)| Some((h, p.parse::<u16>().ok()?))) {
        Some((h, p)) => (h, vec![p]),
        None => (plain, vec![443, 8443]),
    };
    if host.is_empty() || host.len() > 253 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for port in ports {
        if let Ok(found) = tokio::net::lookup_host((host, port)).await {
            out.extend(found.filter(SocketAddr::is_ipv4).take(4));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_address_is_read_however_it_was_copied() {
        let at = |t: &'static str| async move { places(t).await.iter().map(ToString::to_string).collect::<Vec<_>>() };
        assert_eq!(at(" 192.168.1.20 ").await, ["192.168.1.20:443", "192.168.1.20:8443"]);
        assert_eq!(at("https://192.168.1.20:9443/admin#spare").await, ["192.168.1.20:9443"]);
        assert!(at("").await.is_empty() && at("https:///admin").await.is_empty());
    }
}

//! A spare Relay (#1136): a second computer that holds a copy of everything and takes over by itself when the main one is gone.
//!
//! One of the two is **active** and is an ordinary Relay. The other is the **standby**: it runs no captions and no modules, copies
//! the active one's files and database, and passes anyone who opens its own address on to the active one. They tell each other how
//! they are every second ([`state::Beat`], over [`link`]); [`rules`] decides who is active from that and from a witness on the
//! network ([`witness`]). A change of role restarts the server inside the same program ([`Spare::role_changed`]), so a takeover
//! starts Relay exactly as any start does. `docs/spare-server.md` has the whole picture.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use hyper::Method;
use serde_json::{json, Value};
use tokio::sync::watch;

pub mod active;
pub mod address;
pub mod codes;
mod copy;
pub mod files;
pub mod link;
mod pair;
mod peer;
pub mod routes;
pub mod rules;
pub mod standby;
pub mod state;
pub mod witness;

use rules::{Leaving, Role, Said, Step, View};
use state::{Beat, Peer, Saved};

/// What this is offered as through `Host`.
pub const SPARE: &str = "core.spare";

/// How often the two look at where they stand.
const LOOK: Duration = Duration::from_millis(250);
const BEAT: Duration = Duration::from_secs(1);
const ANSWER: Duration = Duration::from_secs(2);
/// How often the facts about this computer (its ports, what would not work here) are read again.
const FACTS: Duration = Duration::from_secs(5);
/// How long a computer that did not start as the active one leaves the other to try.
const FAILED_FOR: u64 = 60;
/// Captions that ran this recently are started again after a takeover.
const RESUME_WITHIN: u64 = 600;

const NOT_SAVED: &str = "Relay could not write to its folder on this computer. Check that the disk is not full.";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Run work that blocks (the disk, the system's network tools) off the runtime. `None` when it could not finish.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(work).await.ok()
}

/// What this side knows about its own computer.
#[derive(Clone, Default)]
struct Mine {
    nics: Vec<files::Nic>,
    addresses: Vec<String>,
    dns: Vec<String>,
    /// Why this computer could not do everything if it took over.
    problems: Vec<String>,
    permit: String,
    listeners: BTreeMap<String, u16>,
}

struct Inner {
    saved: Option<Saved>,
    /// Opened once: the sealed form is on the disk.
    secret: String,
    client: Option<Arc<link::Client>>,
    started: Instant,
    booting: bool,
    heard: Option<(Beat, Instant)>,
    met: bool,
    /// Where the other one last answered or called from.
    at: Option<IpAddr>,
    leaving: Option<Leaving>,
    witness_ok: Instant,
    witness_since: Option<Instant>,
    armed: bool,
    mine: Mine,
    /// Why the last copy did not finish.
    copy_problem: String,
    /// The other one has heard that the pairing is over.
    told: bool,
}

pub struct Spare {
    dir: PathBuf,
    settings: Arc<relay_config::Settings>,
    version: String,
    name: String,
    inner: Mutex<Inner>,
    /// Held by whoever writes `spare.json`, so the last state is what stays.
    writing: Mutex<()>,
    /// Held while a copied file or database is put in place, and by a takeover.
    installing: Mutex<()>,
    codes: Mutex<codes::Codes>,
    change: watch::Sender<bool>,
    /// Counts pairings, so the active side notices one.
    paired: watch::Sender<u64>,
    /// The link's socket, opened by the pairing that had to tell its port.
    bound: Mutex<Option<std::net::TcpListener>>,
    shelf: Arc<Mutex<copy::Shelf>>,
    outgoing: tokio::sync::Mutex<copy::Outgoing>,
    /// The shared address, while this computer holds it.
    held: Mutex<Option<Ipv4Addr>>,
    /// The sound cards here and when they were listed.
    cards: Mutex<Option<(Instant, Vec<String>)>>,
}

/// How this start goes on.
pub enum Start {
    /// `took_over` is why, when this start follows a takeover.
    Active { took_over: Option<String>, resume: BTreeSet<String> },
    Standby,
}

/// Whether a Relay of version `mine` can go on with the data of one of version `theirs`: a database is brought forward, never back.
pub fn can_read(mine: &str, theirs: &str) -> bool {
    let numbers = |v: &str| {
        let plain = v.trim_start_matches('v').split(['-', '+']).next().unwrap_or_default().to_owned();
        let parts: Option<Vec<u32>> = plain.split('.').map(|p| p.parse().ok()).collect();
        parts.filter(|p| p.len() == 3)
    };
    mine == theirs || numbers(mine).zip(numbers(theirs)).is_some_and(|(m, t)| m > t)
}

/// The address the two take turns with, from config.json.
pub fn shared_address(config: &Value) -> Option<Ipv4Addr> {
    address::read(config.pointer("/spare/address")?.as_str()?)
}

fn witnesses(config: &Value) -> Vec<(IpAddr, Option<u16>)> {
    let list = config.pointer("/spare/witnesses").and_then(Value::as_array);
    list.into_iter().flatten().filter_map(|w| witness::read(w.as_str()?)).take(witness::MAX).collect()
}

impl Spare {
    /// Read what this computer remembers. Blocks.
    pub fn open(settings: Arc<relay_config::Settings>, version: &str, name: &str) -> Result<Arc<Self>, String> {
        let dir = settings.path().parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| Path::new(".")).to_path_buf();
        let mut saved = state::load(&dir)?;
        if let Some(over) = saved.as_ref().filter(|s| s.forget) {
            let mine = over.same_computer.then(|| settings.read_raw());
            copy::set_aside_all(&dir, mine.as_ref())?;
            state::store(&dir, None).map_err(|e| format!("spare.json could not be removed: {e}"))?;
            saved = None;
        }
        let secret = saved.as_ref().and_then(|s| settings.secretbox().unseal(&s.secret, state::PURPOSE)).unwrap_or_default();
        if saved.is_some() && secret.is_empty() {
            tracing::error!("the secret shared with the other Relay cannot be read, so the two cannot talk; pair them again");
        }
        let at = Instant::now();
        let booting = saved.as_ref().is_some_and(|s| (s.me.role == Role::Active || s.was_active) && !s.go);
        let inner = Inner {
            saved,
            secret,
            client: None,
            started: at,
            booting,
            heard: None,
            met: false,
            at: None,
            leaving: None,
            witness_ok: at,
            witness_since: None,
            armed: false,
            mine: Mine::default(),
            copy_problem: String::new(),
            told: false,
        };
        Ok(Arc::new(Self {
            dir,
            settings,
            version: version.to_owned(),
            name: name.to_owned(),
            inner: Mutex::new(inner),
            writing: Mutex::default(),
            installing: Mutex::default(),
            codes: Mutex::default(),
            change: watch::channel(false).0,
            paired: watch::channel(0).0,
            bound: Mutex::default(),
            shelf: Arc::default(),
            outgoing: tokio::sync::Mutex::default(),
            held: Mutex::default(),
            cards: Mutex::default(),
        }))
    }

    /// Whether this start serves or stands by. A paired computer stands by until it has asked the other one, whatever it was
    /// before, unless a takeover has just decided it. Blocks.
    pub fn begin(&self) -> Result<Start, String> {
        let start = {
            let mut inner = lock(&self.inner);
            let Some(saved) = inner.saved.as_mut() else {
                return Ok(Start::Active { took_over: None, resume: BTreeSet::new() });
            };
            if saved.removed {
                return Ok(Start::Active { took_over: None, resume: BTreeSet::new() });
            }
            if saved.go {
                saved.go = false;
                let recent = state::now().saturating_sub(saved.captions_at) < RESUME_WITHIN;
                let resume = if recent { saved.captions.clone() } else { BTreeSet::new() };
                Start::Active { took_over: Some(std::mem::take(&mut saved.why)).filter(|w| !w.is_empty()), resume }
            } else {
                // It wrote its own data until it stopped; if the other one has taken over since, a copy replaces it.
                if saved.me.role == Role::Active {
                    saved.me.role = Role::Standby;
                    saved.me.fresh = true;
                    saved.was_active = true;
                }
                return Ok(Start::Standby);
            }
        };
        // Written before anything starts: a crash from here on asks the other one first.
        self.persist().map_err(|e| format!("{NOT_SAVED} ({e})"))?;
        Ok(start)
    }

    /// Write `spare.json` as things stand. Blocks.
    fn persist(&self) -> std::io::Result<()> {
        let _one = lock(&self.writing);
        let saved = lock(&self.inner).saved.clone();
        state::store(&self.dir, saved.as_ref())
    }

    async fn persist_soon(self: &Arc<Self>) {
        let me = Arc::clone(self);
        if let Some(Err(e)) = blocking(move || me.persist()).await {
            tracing::error!("spare.json could not be written: {e}");
        }
    }

    /// Resolves when this computer's role has changed and the server has to be started again.
    pub async fn role_changed(&self) {
        let mut change = self.change.subscribe();
        let _ = change.wait_for(|c| *c).await;
    }

    pub fn is_paired(&self) -> bool {
        lock(&self.inner).saved.as_ref().is_some_and(|s| !s.removed)
    }

    fn config(&self) -> Arc<Value> {
        self.settings.get().unwrap_or_else(|_| Arc::new(json!({})))
    }

    /// What this side says about itself now.
    fn me(&self, inner: &Inner) -> Option<Said> {
        let saved = inner.saved.as_ref()?;
        let mut me = saved.me.clone();
        let failed = state::now().saturating_sub(saved.failed_at) < FAILED_FOR;
        let theirs = inner.heard.as_ref().map(|(b, _)| b.version.as_str());
        // What was copied from a newer Relay cannot be opened here.
        let unreadable = !me.fresh && theirs.is_some_and(|v| !can_read(&self.version, v));
        if me.role == Role::Standby {
            me.ready &= !failed && !unreadable && !inner.secret.is_empty();
            me.fresh &= !failed;
            // Nobody took what was handed over.
            me.yielding &= inner.started.elapsed() < rules::DISARM;
        }
        Some(me)
    }

    fn beat(&self) -> Option<Beat> {
        let inner = lock(&self.inner);
        let said = self.me(&inner)?;
        let saved = inner.saved.as_ref()?;
        let mut problems = inner.mine.problems.clone();
        problems.extend(Some(inner.copy_problem.clone()).filter(|p| !p.is_empty()));
        Some(Beat {
            said,
            name: self.name.clone(),
            version: self.version.clone(),
            leaving: inner.leaving,
            addresses: if saved.same_computer { vec!["127.0.0.1".to_owned()] } else { inner.mine.addresses.clone() },
            port: saved.port,
            dns: inner.mine.dns.clone(),
            nics: inner.mine.nics.clone(),
            listeners: inner.mine.listeners.clone(),
            captions: saved.captions.clone(),
            problems,
            permit: inner.mine.permit.clone(),
            copied: saved.copied,
            removed: saved.removed || saved.forget,
        })
    }

    /// Take in what the other one said. Both the answer to a beat and a beat that arrives come here.
    async fn hear(self: &Arc<Self>, beat: Beat, from: Option<IpAddr>) {
        let beat = beat.cleaned();
        let mut forget = false;
        let write = {
            let mut inner = lock(&self.inner);
            let Some(saved) = inner.saved.as_mut() else { return };
            // The shared address answers with this computer when this one holds it.
            if beat.said.id != saved.peer.said.id {
                return;
            }
            let before = (saved.peer.clone(), saved.captions.clone(), saved.forget);
            if beat.removed && !saved.removed && !saved.forget {
                saved.forget = true;
                forget = true;
            }
            let told = beat.removed && saved.removed;
            saved.peer = Peer {
                said: beat.said.clone(),
                name: beat.name.clone(),
                addresses: if beat.addresses.is_empty() { before.0.addresses.clone() } else { beat.addresses.clone() },
                port: beat.port,
                dns: beat.dns.clone(),
                nics: beat.nics.clone(),
            };
            // While the other one is in charge, or handing over, its captions are the ones to go on with.
            if saved.me.role == Role::Standby && (beat.said.role == Role::Active || beat.said.yielding) {
                saved.captions.clone_from(&beat.captions);
                saved.captions_at = state::now();
            }
            if beat.said.role == Role::Active {
                saved.me.yielding = false;
            }
            let write = before != (saved.peer.clone(), saved.captions.clone(), saved.forget);
            inner.at = from.or(inner.at);
            inner.heard = Some((beat, Instant::now()));
            inner.met = true;
            inner.told |= told;
            write
        };
        if write {
            self.persist_soon().await;
        }
        if forget {
            tracing::warn!("the other Relay ended the pairing; this one starts again as a new install");
            Arc::clone(self).answer_and_leave();
        }
    }

    fn answer_and_leave(self: Arc<Self>) {
        tokio::spawn(async move {
            // The other one waits to hear that this one knows.
            let _ = tokio::time::timeout(ANSWER, self.say()).await;
            self.change.send_replace(true);
        });
    }

    fn client(&self) -> Option<Arc<link::Client>> {
        let mut inner = lock(&self.inner);
        if inner.client.is_none() && !inner.secret.is_empty() {
            let (pin, _) = crate::tls::on_disk(&crate::tls::cert_dir())?;
            inner.client = link::Client::new(link::Trust::Key(pin), &inner.secret).ok().map(Arc::new);
        }
        inner.client.clone()
    }

    /// Where the other one may be reached, the address that worked last first.
    fn targets(&self) -> Vec<SocketAddr> {
        let inner = lock(&self.inner);
        let Some(saved) = inner.saved.as_ref().filter(|s| s.peer.port != 0) else { return Vec::new() };
        let mut all: Vec<IpAddr> = inner.at.into_iter().collect();
        for ip in saved.peer.addresses.iter().filter_map(|a| a.parse().ok()) {
            if !all.contains(&ip) {
                all.push(ip);
            }
        }
        all.into_iter().map(|ip| SocketAddr::new(ip, saved.peer.port)).collect()
    }

    /// Say how things are here and take in the answer. True when the other one answered.
    async fn say(self: &Arc<Self>) -> bool {
        let Some((beat, client)) = self.beat().zip(self.client()) else { return false };
        let Ok(beat) = serde_json::to_value(beat) else { return false };
        let mut targets = self.targets().into_iter();
        let ask = |to: SocketAddr| {
            let (client, beat) = (Arc::clone(&client), beat.clone());
            async move {
                let answer = client.json(to, Method::POST, "/beat", Some(&beat), ANSWER).await.ok()?;
                Some((serde_json::from_value::<Beat>(answer).ok()?, to.ip()))
            }
        };
        let Some(first) = targets.next() else { return false };
        let mut found = ask(first).await.filter(|(b, _)| self.is_peer(&b.said.id));
        if found.is_none() {
            let mut asked: tokio::task::JoinSet<_> = targets.map(ask).collect();
            while let Some(answer) = asked.join_next().await {
                if let Some(answer) = answer.ok().flatten().filter(|(b, _)| self.is_peer(&b.said.id)) {
                    found = Some(answer);
                    break;
                }
            }
        }
        let Some((beat, ip)) = found else { return false };
        self.hear(beat, Some(ip)).await;
        true
    }

    fn is_peer(&self, id: &str) -> bool {
        lock(&self.inner).saved.as_ref().is_some_and(|s| s.peer.said.id == id)
    }

    /// Where things stand, as the rules read it.
    fn look(&self, decide: impl FnOnce(&View) -> Step) -> Step {
        let mut inner = lock(&self.inner);
        let Some((me, saved)) = self.me(&inner).zip(inner.saved.as_ref().filter(|s| !s.removed && !s.forget)) else { return Step::Stay };
        let v = View {
            me: &me,
            peer: Some(&saved.peer.said),
            silent: inner.heard.as_ref().map_or(inner.started, |(_, at)| *at).elapsed(),
            met: inner.met,
            no_witness: inner.witness_ok.elapsed(),
            witness_for: inner.witness_since.map_or(Duration::ZERO, |at| at.elapsed()),
            booting: inner.booting,
            leaving: inner.heard.as_ref().and_then(|(b, _)| b.leaving),
        };
        let armed = rules::armed(inner.armed, &v);
        let step = if me.role == Role::Active { rules::active(&v, armed) } else { decide(&v) };
        inner.armed = armed;
        step
    }

    fn silent(&self) -> Duration {
        let inner = lock(&self.inner);
        inner.heard.as_ref().map_or(inner.started, |(_, at)| *at).elapsed()
    }

    /// The beats, the witness, the link's own server and the facts about this computer: what both roles need while paired.
    async fn keep_in_touch(self: &Arc<Self>, tasks: &mut tokio::task::JoinSet<()>) {
        match self.listener().await {
            Ok(listener) => {
                let me = Arc::clone(self);
                tasks.spawn(async move { peer::serve(me, listener).await });
            }
            // The other one still answers this one's beats, which is enough for both to know.
            Err(e) => tracing::error!("the link to the other Relay could not be opened: {e}"),
        }
        let me = Arc::clone(self);
        tasks.spawn(async move {
            loop {
                let _ = me.say().await;
                tokio::time::sleep(BEAT).await;
            }
        });
        let me = Arc::clone(self);
        tasks.spawn(async move { me.watch_witness().await });
        let me = Arc::clone(self);
        tasks.spawn(async move {
            loop {
                let facts = Arc::clone(&me);
                let _ = blocking(move || facts.read_facts()).await;
                tokio::time::sleep(FACTS).await;
            }
        });
    }

    async fn watch_witness(&self) {
        let mut witness = witness::Witness::default();
        loop {
            let peers: Vec<IpAddr> = self.targets().iter().map(SocketAddr::ip).collect();
            let ok = witness.ask(&witnesses(&self.config()), &peers).await;
            {
                let at = Instant::now();
                let mut inner = lock(&self.inner);
                if ok {
                    inner.witness_ok = at;
                    inner.witness_since.get_or_insert(at);
                } else {
                    inner.witness_since = None;
                }
            }
            // Asked now and then while the two are in touch, and every second once they are not.
            let asked = Instant::now();
            let quiet = |s: Duration| s >= BEAT + BEAT / 2;
            while asked.elapsed() < if quiet(self.silent()) { BEAT } else { 5 * BEAT } {
                tokio::time::sleep(LOOK).await;
            }
        }
    }

    /// The link's socket: the one pairing opened, else the saved port, the usual one, or any.
    async fn listener(self: &Arc<Self>) -> Result<tokio::net::TcpListener, String> {
        let (listener, moved) = {
            let kept = lock(&self.bound).take();
            let saved = lock(&self.inner).saved.as_ref().map_or(0, |s| s.port);
            let (listener, port) = match kept {
                Some(l) => {
                    let port = l.local_addr().map_err(|e| e.to_string())?.port();
                    (l, port)
                }
                None => pair::open_port(saved)?,
            };
            if let Some(s) = lock(&self.inner).saved.as_mut() {
                s.port = port;
            }
            (listener, port != saved)
        };
        if moved {
            self.persist_soon().await;
        }
        tokio::net::TcpListener::from_std(listener).map_err(|e| e.to_string())
    }

    /// Read again what this computer has: its ports, names and sound devices, and whether it may hold the shared address. Blocks.
    pub fn read_facts(&self) {
        let ports = crate::netinfo::interfaces();
        let config = self.config();
        let shared = shared_address(&config);
        let names = crate::tls::names("", &[], &[]);
        let own = |ip: &str| shared.is_none_or(|s| s.to_string() != ip);
        let mut mine = Mine {
            nics: ports.iter().map(|p| files::Nic { id: p.id.clone(), name: p.name.clone(), ipv4: p.ipv4.iter().filter(|a| own(a.split('/').next().unwrap_or(a))).cloned().collect() }).collect(),
            addresses: crate::netinfo::lan_ips(&ports).into_iter().filter(|a| own(a)).collect(),
            dns: names.dns.into_iter().filter(|d| d != "localhost").collect(),
            ..Mine::default()
        };
        let waiting = lock(&self.inner).saved.as_ref().is_some_and(|s| s.me.role == Role::Standby);
        if let Some(ip) = shared {
            let (problem, permit) = address::check(ip);
            mine.problems.extend(problem);
            mine.permit = permit;
        }
        // The active one's audio bus says itself when a device is missing.
        if waiting {
            let used = files::devices_used(&config);
            if !used.is_empty() {
                let here = self.sound_cards();
                mine.problems.extend(used.iter().filter(|d| !here.contains(d)).map(|d| format!("There is no sound device called \"{d}\" on this computer.")));
            }
        }
        let mut inner = lock(&self.inner);
        mine.listeners = std::mem::take(&mut inner.mine.listeners);
        inner.mine = mine;
    }

    /// The sound cards here, listed again once a minute: some drivers take a second to answer. Blocks.
    fn sound_cards(&self) -> Vec<String> {
        let mut cards = lock(&self.cards);
        if let Some((_, known)) = cards.as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(60)) {
            return known.clone();
        }
        let found = relay_audio::bus::sound_cards();
        *cards = Some((Instant::now(), found.clone()));
        found
    }

    /// The names and addresses the shared certificate and the Host list carry for the other computer.
    pub fn names(&self) -> crate::tls::Names {
        let shared = shared_address(&self.config()).map(|ip| ip.to_string());
        let inner = lock(&self.inner);
        let peer = inner.saved.as_ref().filter(|s| !s.removed).map(|s| &s.peer);
        crate::tls::Names {
            dns: peer.map_or_default(|p| p.dns.clone()),
            ips: shared.into_iter().chain(peer.map_or_default(|p| p.addresses.clone())).collect(),
        }
    }

    /// Become the active one: written down, told to the other one, and then the server starts again. False when it could not
    /// be written, so that it is tried again.
    async fn take(self: &Arc<Self>, why: &str) -> bool {
        let (me, why) = (Arc::clone(self), why.to_owned());
        let done = blocking(move || {
            // No copied file may still be on its way into place.
            let _still = lock(&me.installing);
            let before = {
                let mut inner = lock(&me.inner);
                let Some(saved) = inner.saved.as_mut() else { return false };
                let before = saved.clone();
                saved.before = Some((saved.me.term, saved.me.fresh));
                saved.me = Said { term: rules::next_term(&saved.me, Some(&saved.peer.said)), role: Role::Active, fresh: true, ready: true, yielding: false, id: saved.me.id.clone() };
                saved.go = true;
                saved.was_active = false;
                saved.why = why;
                saved.failed_at = 0;
                before
            };
            if let Err(e) = me.persist() {
                tracing::error!("the takeover could not be written down: {e}");
                lock(&me.inner).saved = Some(before);
                return false;
            }
            true
        })
        .await
        .unwrap_or(false);
        if done {
            self.set_leaving(Leaving::BackSoon);
            let _ = tokio::time::timeout(ANSWER, self.say()).await;
            self.change.send_replace(true);
        }
        done
    }

    /// The active one stops being it. `yielding` is a planned switch.
    async fn step_down(self: &Arc<Self>, yielding: bool) {
        {
            let mut inner = lock(&self.inner);
            let Some(saved) = inner.saved.as_mut() else { return };
            saved.me.role = Role::Standby;
            saved.me.fresh = true;
            saved.me.ready = true;
            saved.me.yielding = yielding;
            saved.go = false;
            // Stopped by the rules, not by a crash: alone and with no witness it must not start again by itself.
            saved.was_active = false;
        }
        // Even unwritten it must stop: a start with the old file asks the other one first.
        self.persist_soon().await;
        self.change.send_replace(true);
    }

    /// The takeover did not start: give the other one, or a second try, a turn. Blocks.
    pub fn failed(&self) {
        {
            let mut inner = lock(&self.inner);
            let Some(saved) = inner.saved.as_mut().filter(|s| !s.removed) else { return };
            if let Some((term, fresh)) = saved.before.take() {
                saved.me.term = term;
                saved.me.fresh = fresh;
            }
            saved.me.role = Role::Standby;
            saved.go = false;
            saved.failed_at = state::now();
        }
        if let Err(e) = self.persist() {
            tracing::error!("spare.json could not be written: {e}");
        }
    }

    fn set_leaving(&self, leaving: Leaving) {
        lock(&self.inner).leaving = Some(leaving);
    }

    /// Tell the other one that this one is stopping.
    pub async fn goodbye(self: &Arc<Self>, leaving: Leaving) {
        if *self.change.borrow() || !self.is_paired() {
            return;
        }
        self.set_leaving(leaving);
        let _ = tokio::time::timeout(ANSWER, self.say()).await;
    }

    /// Nothing here goes on after this: the address is not taken back.
    pub async fn stop(self: &Arc<Self>) {
        self.change.send_replace(true);
        self.release_address().await;
    }

    /// The lines a standby prints at start-up.
    pub fn banner(&self) -> Vec<String> {
        let inner = lock(&self.inner);
        let name = inner.saved.as_ref().map_or("the other computer", |s| s.peer.name.as_str());
        vec![format!("  This Relay is one of two. It asks {name} which of them is in charge, and takes over when {name} stops.")]
    }

    /// What the operator panel warns of.
    pub fn notices(&self) -> Vec<String> {
        let inner = lock(&self.inner);
        let Some(saved) = inner.saved.as_ref().filter(|s| !s.removed) else { return Vec::new() };
        let name = &saved.peer.name;
        let mut out = Vec::new();
        if inner.secret.is_empty() {
            out.push("This Relay can no longer talk to its spare. Remove the spare on the Spare server page and pair it again.".to_owned());
        } else {
            match inner.heard.as_ref().filter(|(_, at)| at.elapsed() < rules::DISARM) {
                None if inner.started.elapsed() >= rules::DISARM => out.push(format!("The spare, {name}, does not answer, so nothing takes over if this computer stops.")),
                Some((b, _)) if !b.said.copied() => out.push(format!("The spare, {name}, does not have a whole copy yet.")),
                _ => {}
            }
        }
        out.extend(inner.mine.problems.iter().cloned());
        out
    }

    /// The Spare server page's data.
    pub fn view(&self) -> Value {
        let config = self.config();
        let shown = json!({
            "address": config.pointer("/spare/address").and_then(Value::as_str).unwrap_or(""),
            "witnesses": config.pointer("/spare/witnesses").cloned().unwrap_or_else(|| json!([])),
            "devices": config.pointer("/spare/devices").cloned().unwrap_or_else(|| json!([])),
        });
        let inner = lock(&self.inner);
        let mine = json!({"name": self.name, "version": self.version, "problems": inner.mine.problems, "permit": inner.mine.permit, "addresses": inner.mine.addresses});
        let peer = inner.saved.as_ref().filter(|s| !s.removed).map(|saved| {
            let heard = inner.heard.as_ref();
            let online = heard.is_some_and(|(_, at)| at.elapsed() < rules::LOST);
            let beat = heard.map(|(b, _)| b);
            json!({
                "name": saved.peer.name, "addresses": saved.peer.addresses, "online": online, "seen": heard.map(|(_, at)| at.elapsed().as_secs()),
                "ready": online && saved.peer.said.copied(), "copied": beat.map_or(0, |b| b.copied), "version": beat.map_or("", |b| &b.version),
                "problems": beat.map_or_default(|b| b.problems.clone()), "permit": beat.map_or("", |b| &b.permit),
            })
        });
        let witness = inner.witness_since.is_some();
        json!({"me": mine, "peer": peer, "settings": shown, "witness": witness})
    }

    /// The spare as the pre-service check lists it; nothing when there is none.
    pub fn readiness(&self) -> Vec<Value> {
        let view = self.view();
        let peer = &view["peer"];
        if peer.is_null() {
            return Vec::new();
        }
        let (ready, clear) = (peer["ready"] == true, peer["problems"].as_array().is_none_or(Vec::is_empty));
        let detail = match (peer["online"] == true, ready, clear) {
            (false, _, _) => "Does not answer",
            (_, false, _) => "Still copying",
            (_, _, false) => "Would not take over everything: see the Spare server page",
            _ => "Ready to take over",
        };
        vec![json!({"name": peer["name"], "ok": ready && clear, "detail": detail})]
    }
}

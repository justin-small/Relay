//! What runs while the module is on: watch for the song that goes live (Planning Center's LIVE item, or the presentation
//! ProPresenter puts up), and send its key once.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use relay_core::caps::{LinkTrack, PlanLink, PLAN_LINK};
use relay_core::net::{resolve_v4, UdpOptions};
use relay_core::{Health, HealthState, Host};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::key::{self, Key};
use crate::midiport::{Keeper, Ports};
use crate::rtp::{self, Link, Timing};
use crate::settings::clean;
use crate::wire;
use crate::KEY;

/// How often the live item is looked at.
const POLL: Duration = Duration::from_millis(500);
const QUEUE: usize = 8;

#[derive(Default)]
struct State {
    settings: Value,
    running: bool,
    /// The live item seen per service type, so a re-poll of the same item sends nothing.
    live: HashMap<String, String>,
    presentation: String,
    /// The presentation that is up and no followed plan holds (yet).
    waiting: Option<String>,
    /// The plan song ProPresenter has up: its service type and place in that plan.
    pp_up: Option<(String, usize)>,
    /// The item whose key went last.
    sent_item: String,
    last: Option<Value>,
    /// Why the last live song sent nothing, for the page.
    unread: String,
    osc_problem: &'static str,
    rtp_send: Option<mpsc::Sender<Vec<Vec<u8>>>>,
    rtp_link: rtp::Status,
    midi: Option<Keeper>,
    tasks: Vec<JoinHandle<()>>,
}

pub struct Service {
    host: Host,
    ports: Arc<dyn Ports>,
    poll: Duration,
    timing: Timing,
    state: Mutex<State>,
}

/// A song that is up: its item, title and typed key.
struct Song {
    item: String,
    title: String,
    key: String,
}

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn song(item: &Value) -> Option<Song> {
    (str_of(item, "type") == "song").then(|| Song { item: str_of(item, "id").to_owned(), title: str_of(item, "title").to_owned(), key: str_of(item, "key").to_owned() })
}

impl Service {
    pub fn new(host: Host, ports: Arc<dyn Ports>, poll: Option<Duration>, timing: Timing) -> Arc<Self> {
        let state = State { settings: clean(&Value::Null), ..State::default() };
        Arc::new(Self { host, ports, poll: poll.unwrap_or(POLL), timing, state: Mutex::new(state) })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn start(self: &Arc<Self>) {
        self.lock().running = true;
        self.open();
    }

    /// Open the outputs the settings name now, closing what was open. What has already been sent is remembered.
    fn open(self: &Arc<Self>) {
        let settings = clean(&self.host.settings(KEY).unwrap_or_default());
        let mut st = self.lock();
        st.tasks.drain(..).for_each(|t| t.abort());
        (st.rtp_send, st.midi, st.osc_problem) = (None, None, "");
        st.rtp_link = rtp::Status::default();
        st.settings = settings.clone();
        let port_name = str_of(&settings, "midi_port");
        if !port_name.is_empty() {
            st.midi = Keeper::start(Arc::clone(&self.ports), port_name.to_owned());
        }
        let peer = str_of(&settings, "rtp_host");
        if !peer.is_empty() {
            let (send, got) = mpsc::channel(QUEUE);
            let port = u16::try_from(settings["rtp_port"].as_u64().unwrap_or(0)).unwrap_or(crate::settings::RTP_PORT);
            let run = rtp::run(self.host.clone(), peer.to_owned(), port, self.timing, Arc::clone(&st.rtp_link), got);
            st.tasks.push(tokio::spawn(run));
            st.rtp_send = Some(send);
        }
        let me = Arc::downgrade(self);
        let poll = self.poll;
        st.tasks.push(tokio::spawn(async move {
            let mut every = tokio::time::interval(poll);
            loop {
                every.tick().await;
                let Some(me) = me.upgrade() else { return };
                me.look().await;
            }
        }));
    }

    pub async fn stop(&self) {
        let tasks = {
            let mut st = self.lock();
            st.running = false;
            (st.rtp_send, st.midi) = (None, None);
            st.live.clear();
            st.presentation.clear();
            (st.waiting, st.pp_up) = (None, None);
            st.sent_item.clear();
            std::mem::take(&mut st.tasks)
        };
        for t in tasks {
            t.abort();
            // Cancelled is the answer expected.
            drop(t.await);
        }
    }

    pub fn restart(self: &Arc<Self>) {
        let running = self.lock().running;
        if running {
            self.open();
        }
    }

    /// The followed service types this module listens to.
    fn tracks(&self) -> Vec<LinkTrack> {
        let only = str_of(&self.lock().settings, "service_type").to_owned();
        let mut tracks = self.host.using::<PlanLink>(PLAN_LINK).map_or_else(Vec::new, |l| (l.tracks)());
        tracks.retain(|t| only.is_empty() || t.service_type == only || t.name == only);
        tracks
    }

    /// Send the key of a LIVE item that was not up at the last look.
    pub async fn look(&self) {
        // A presentation that was not in any plan when it came up may be by now.
        let waiting = self.lock().waiting.clone();
        if let Some(name) = waiting {
            self.find_presentation(&name).await;
        }
        if self.lock().settings["planning_center"] != true {
            return;
        }
        for t in self.tracks() {
            let Some(item) = t.live.as_ref().and_then(|l| l["current"]["item"].as_str()) else { continue };
            if self.lock().live.get(&t.service_type).map(String::as_str) == Some(item) {
                continue;
            }
            // Not read into the plan yet: looked for again at the next look, not marked as seen.
            let Some(at) = t.items.iter().position(|i| str_of(i, "id") == item) else {
                "The live item is not in the plan yet.".clone_into(&mut self.lock().unread);
                continue;
            };
            let behind = {
                let mut st = self.lock();
                st.live.insert(t.service_type.clone(), item.to_owned());
                // LIVE catching up from behind the song ProPresenter has up must not take the key back.
                st.pp_up.as_ref().is_some_and(|(service, up)| *service == t.service_type && at < *up)
            };
            if let Some(s) = t.items.get(at).and_then(song).filter(|_| !behind) {
                self.song_up(s, "Planning Center").await;
            }
        }
    }

    /// ProPresenter put a presentation up: the followed plan's song of that name is live.
    pub async fn presentation(&self, name: &str) {
        {
            let mut st = self.lock();
            if !st.running || st.settings["propresenter"] != true || st.presentation == name {
                return;
            }
            name.clone_into(&mut st.presentation);
            (st.waiting, st.pp_up) = (None, None);
        }
        self.find_presentation(name).await;
    }

    /// The plan song of this name: the one in the service whose LIVE is running, nearest its live item, when two plans hold it.
    async fn find_presentation(&self, name: &str) {
        let tracks = self.tracks();
        let found = tracks
            .iter()
            .flat_map(|t| {
                let live = t.live.as_ref().and_then(|l| l["current"]["item"].as_str()).and_then(|id| t.items.iter().position(|i| str_of(i, "id") == id));
                t.items.iter().enumerate().filter_map(move |(at, i)| {
                    let s = song(i).filter(|s| relay_core::text::same_name(&s.title, name))?;
                    Some(((live.is_none(), live.map_or(at, |l| l.abs_diff(at))), t.service_type.clone(), at, s))
                })
            })
            .min_by_key(|(rank, ..)| *rank);
        let Some((_, service, at, s)) = found else {
            let mut st = self.lock();
            st.waiting = Some(name.to_owned());
            st.unread = format!("{} is not in the plan yet.", name.chars().take(120).collect::<String>());
            return;
        };
        {
            let mut st = self.lock();
            st.waiting = None;
            st.pp_up = Some((service, at));
        }
        self.song_up(s, "ProPresenter").await;
    }

    async fn song_up(&self, s: Song, source: &str) {
        if self.lock().sent_item == s.item {
            return;
        }
        let Some(key) = key::parse(&s.key) else {
            let why = if s.key.trim().is_empty() {
                format!("{} has no key.", s.title)
            } else {
                tracing::warn!("the key of a live song could not be read, nothing was sent");
                format!("{}: the key \"{}\" is not one Relay reads.", s.title, s.key.chars().take(key::MAX_KEY).collect::<String>())
            };
            self.lock().unread = why;
            return;
        };
        self.lock().sent_item = s.item;
        self.send(&key, &s.title, source).await;
    }

    /// Send a key to every output that is set.
    pub async fn send(&self, key: &Key, title: &str, source: &str) {
        let settings = {
            let mut st = self.lock();
            st.unread.clear();
            let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let channel = u8::try_from(st.settings["channel"].as_u64().unwrap_or(1)).unwrap_or(1);
            let cc = st.settings["cc"].as_u64().and_then(|n| u8::try_from(n).ok());
            let messages = wire::midi(channel, cc, key.pc);
            // What did not take the key, for the page.
            let mut missed = Vec::new();
            if let Some(m) = &st.midi {
                if !m.up() {
                    missed.push("the MIDI port is not there");
                }
                if m.send.try_send(messages.clone()).is_err() {
                    tracing::warn!("the MIDI port is not taking messages");
                    missed.push("the MIDI port is not taking messages");
                }
            }
            // A link that is down drops the key: sent later it could be the wrong song's.
            if let Some(send) = &st.rtp_send {
                if *st.rtp_link.lock().unwrap_or_else(PoisonError::into_inner) != Link::Up {
                    missed.push("rtpMIDI is down");
                } else if send.try_send(messages).is_err() {
                    tracing::warn!("the rtpMIDI session is not taking messages");
                    missed.push("rtpMIDI is not taking messages");
                }
            }
            if st.midi.is_none() && st.rtp_send.is_none() && str_of(&st.settings, "osc_host").is_empty() {
                missed.push("no output is set");
            }
            st.last = Some(json!({"key": key.name, "pc": key.pc, "title": title, "source": source, "at": at, "missed": missed}));
            st.settings.clone()
        };
        tracing::info!("song key {} sent ({source})", key.name);
        let problem = self.osc(&settings, key).await;
        self.lock().osc_problem = problem;
    }

    async fn osc(&self, settings: &Value, key: &Key) -> &'static str {
        let host = str_of(settings, "osc_host");
        if host.is_empty() {
            return "";
        }
        let port = u16::try_from(settings["osc_port"].as_u64().unwrap_or(0)).unwrap_or(0);
        let Ok(to) = resolve_v4(host, port).await else { return "The OSC host could not be found." };
        let Ok(socket) = self.host.net().udp(KEY, &UdpOptions::default()) else { return "The OSC network port is not available." };
        for packet in [wire::osc_key(key), wire::osc_pc(key)] {
            if socket.send_to(&packet, to).await.is_err() {
                return "The OSC message could not be sent.";
            }
        }
        ""
    }

    /// The MIDI ports of this computer, for the settings' list.
    pub async fn midi_ports(&self) -> Vec<String> {
        let ports = Arc::clone(&self.ports);
        tokio::task::spawn_blocking(move || ports.names()).await.unwrap_or_default()
    }

    pub fn snapshot(&self) -> Value {
        let st = self.lock();
        let link = match *st.rtp_link.lock().unwrap_or_else(PoisonError::into_inner) {
            _ if st.rtp_send.is_none() => "off",
            Link::Up => "up",
            Link::Waiting => "waiting",
            Link::Refused => "refused",
            Link::Unreachable => "unreachable",
        };
        let midi = match &st.midi {
            None => "off",
            Some(m) if m.up() => "up",
            Some(_) => "waiting",
        };
        json!({
            "settings": st.settings, "running": st.running, "last": st.last, "unread": st.unread,
            "midi": midi, "rtp": link, "osc_problem": st.osc_problem,
        })
    }

    /// The key that went last, to send again.
    pub fn last_key(&self) -> Option<Key> {
        self.lock().last.as_ref().and_then(|l| key::parse(str_of(l, "key")))
    }

    pub fn health(&self) -> Health {
        let s = self.snapshot();
        if let Some(p) = s["osc_problem"].as_str().filter(|p| !p.is_empty()) {
            return Health::owned(HealthState::Error, p.to_owned());
        }
        if s["midi"] == "waiting" {
            return Health::new(HealthState::Warn, "The MIDI port is not there");
        }
        if ["waiting", "refused", "unreachable"].iter().any(|l| s["rtp"] == *l) {
            return Health::new(HealthState::Warn, "The rtpMIDI link is down");
        }
        if ["osc_host", "midi_port", "rtp_host"].iter().all(|k| str_of(&s["settings"], k).is_empty()) {
            return Health::new(HealthState::Warn, "No output is set");
        }
        Health::new(HealthState::Ok, "Ready to send")
    }
}

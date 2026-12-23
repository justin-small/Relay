//! Intercom remote (#277, ported from `app/modules/intercom_remote` in #662): crew talk from outside the building, over Cloudflare Realtime.
//!
//! Off by default; it needs `intercom` and `remote_access`, which it reaches only through core capabilities (`relay_core::remote`). A remote phone connects
//! straight to Cloudflare Realtime, never to this computer's WebRTC ports; Relay stays in charge of the matrix, bridging each channel between LiveKit and
//! Cloudflare and deciding every permission through the same talk arbiter as a local phone. The Realtime app secret is held by relay-cloud. Everything here
//! is outbound, so losing the internet, or switching this module off, never interrupts local audio.

pub mod bridge;
pub mod cloud;
pub mod feeds;
pub mod media;
pub mod mixbus;
pub mod remote;
pub mod routes;
pub mod store;

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use axum::Router;
use relay_core::future::BoxFuture;
use relay_core::lanes::{LanesCap, LANES as LANES_CAP};
use relay_core::remote::{BridgeCap, BridgeState, CloudCap, CloudFailure, IntercomCap, BRIDGE, CLOUD, INTERCOM};
use relay_core::{AdminPage, AppError, Health, HealthState, Host, Manifest, Module, Permission};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::bridge::{Bridge, Outside, State};
use crate::cloud::Realtime;
use crate::feeds::Feed;
use crate::media::{LiveMedia, Media};
use crate::mixbus::MixBus;
use crate::remote::{Crew, Hooks};

pub const KEY: &str = "intercom_remote";
const REACH_EVERY_S: u64 = 30;

pub const MANIFEST: Manifest = Manifest {
    id: "intercom_remote",
    name: "Intercom remote",
    version: "0.1.0",
    summary: "Lets allowed crew use the intercom from outside the building, through Cloudflare Realtime.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#intercom-remote",
    uses: &["intercom", "remote_access"],
    route_prefixes: &["/api/admin/intercom-remote", "/intercom/remote"],
    renamed_from: "",
    section: "Crew",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "intercom_remote.view", label: "See who may use the intercom remotely and the link to Cloudflare", group: "Intercom remote", min_role: "viewer" },
    Permission { id: "intercom_remote.manage", label: "Allow or cut off remote intercom users", group: "Intercom remote", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage { id: "intercom-remote", title: "Remote crew", template: "admin.html", icon: r#"<circle cx="8" cy="8" r="6"/><path d="M2 8h12M8 2c2 2 2.5 4 2.5 6S10 12 8 14M8 2C6 4 5.5 6 5.5 8S6 12 8 14"/>"#, permission: "", tab_of: "" }];

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Builds the audio side. The tests put a fake here.
pub type MakeMedia = Arc<dyn Fn(Host, Arc<Realtime>) -> Arc<dyn Media> + Send + Sync>;

/// What the routes, the sockets and the bridge share while the module is on.
pub struct Shared {
    pub host: Host,
    pub pool: SqlitePool,
    pub realtime: Arc<Realtime>,
}

impl Shared {
    /// One line in the intercom's connection log.
    pub async fn log(&self, kind: &'static str, user: Option<i64>, device: Option<i64>, actor: Option<i64>, detail: Value) {
        if let Some(intercom) = self.host.using::<IntercomCap>(INTERCOM) {
            intercom.0.log(kind, user, device, actor, detail).await;
        }
    }

    pub fn feeds(&self) -> Vec<Feed> {
        feeds::clean_list(&self.host.settings(KEY).unwrap_or(Value::Null)["feeds"])
    }

    /// The main bus's engine, when the server runs its audio in Rust.
    pub(crate) fn main_engine(&self) -> Option<Arc<relay_bus::engine::Engine>> {
        self.host.using::<LanesCap>(LANES_CAP)?.0.engine()?.downcast().ok()
    }

    /// Start (or set the gain of) one saved feed in a running mixer.
    pub fn start_feed(&self, mix: &MixBus, feed: &Feed) {
        let lane = usize::try_from(feed.lane).unwrap_or(0);
        let added = self.main_engine().is_some_and(|engine| mix.add_feed(feed.channel, &engine, lane, feed.gain_db as f32));
        if !added {
            tracing::warn!("intercom_remote: main lane {} was not added to channel {}", feed.lane, feed.channel);
        }
    }
}

/// How long the link has been down and whether Relay's cloud answers, for the intercom's health page (`watch.py`).
#[derive(Default)]
struct Watch {
    down_since: Option<Instant>,
    /// What the connection log last said: only changes into and out of connected are written there.
    logged_up: bool,
    reachable: Option<bool>,
    asked: Option<Instant>,
}

struct Link {
    shared: Arc<Shared>,
    crew: Arc<Crew>,
    media: Arc<dyn Media>,
    watch: Arc<Mutex<Watch>>,
}

impl Outside for Link {
    fn probe(&self) -> BoxFuture<'_, Result<String, CloudFailure>> {
        Box::pin(self.shared.realtime.open_session())
    }

    fn drop_probe<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            self.shared.realtime.close_session(session).await.ok();
        })
    }

    fn reachable(&self) -> BoxFuture<'_, bool> {
        Box::pin(self.shared.realtime.reachable())
    }

    fn lost(&self) {
        self.crew.drop_all(&self.shared, "link_lost");
    }

    fn listening(&self, channel: i64) {
        let Some(mix) = self.media.mix() else { return };
        for feed in self.shared.feeds().iter().filter(|f| f.channel == channel) {
            self.shared.start_feed(&mix, feed);
        }
    }

    fn state_changed(&self, state: State) {
        let up = state == State::Connected;
        let log = {
            let mut watch = lock(&self.watch);
            if matches!(state, State::Connected | State::Off) {
                watch.down_since = None;
            } else if watch.down_since.is_none() {
                watch.down_since = Some(Instant::now());
            }
            std::mem::replace(&mut watch.logged_up, up) != up
        };
        let shared = Arc::clone(&self.shared);
        if log && tokio::runtime::Handle::try_current().is_ok() {
            tokio::spawn(async move { shared.log("bridge_state", None, None, None, json!({"state": state.as_str()})).await });
        }
    }
}

/// What the intercom's watchdog is told. Relay's cloud is asked at most every 30 s, well inside its limit of about 30 calls a minute per install; the
/// answer is the one from the last time it was asked.
fn bridge_state(bridge: &Bridge, watch: &Arc<Mutex<Watch>>, realtime: &Arc<Realtime>) -> BridgeState {
    let (state, detail) = bridge.state();
    let mut w = lock(watch);
    let now = Instant::now();
    if state != State::Off && w.asked.is_none_or(|t| now.duration_since(t).as_secs() >= REACH_EVERY_S) && tokio::runtime::Handle::try_current().is_ok() {
        w.asked = Some(now);
        let (watch, realtime) = (Arc::clone(watch), Arc::clone(realtime));
        tokio::spawn(async move {
            let answered = realtime.reachable().await;
            lock(&watch).reachable = Some(answered);
        });
    }
    let down_s = w.down_since.map_or(0.0, |t| now.duration_since(t).as_secs_f64());
    BridgeState { state: state.as_str().to_owned(), detail, down_s, reachable: w.reachable }
}

pub struct Running {
    pub shared: Arc<Shared>,
    pub crew: Arc<Crew>,
    pub bridge: Arc<Bridge>,
    pub hooks: Arc<Hooks>,
    task: Mutex<Option<JoinHandle<()>>>,
}

pub type Slot = Arc<Mutex<Option<Arc<Running>>>>;

#[derive(Default)]
pub struct IntercomRemote {
    host: OnceLock<Host>,
    running: Slot,
    media: OnceLock<MakeMedia>,
}

impl IntercomRemote {
    pub fn new() -> Self {
        Self::default()
    }

    /// With an audio side of the test's own in place of `libwebrtc`'s.
    #[must_use]
    pub fn with_media(self, make: MakeMedia) -> Self {
        let _ = self.media.set(make);
        self
    }

    pub fn running(&self) -> Option<Arc<Running>> {
        lock(&self.running).clone()
    }
}

impl Module for IntercomRemote {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "intercom_remote", label: "Remote intercom (audio to Cloudflare, over the internet)", media: true, exclusive: false }]
    }

    fn defaults(&self) -> Value {
        json!({"feeds": []})
    }

    fn clean(&self, raw: &Value) -> Value {
        json!({"feeds": feeds::clean_list(&raw["feeds"]).iter().map(Feed::json).collect::<Vec<_>>()})
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["remote.js"]
    }

    /// The remote phone page talks; Chrome refuses the microphone without this.
    fn microphone_pages(&self) -> &'static [&'static str] {
        &["/intercom/remote/"]
    }

    fn routes(&self) -> Router {
        match self.host.get() {
            Some(host) => routes::router(host, Arc::clone(&self.running)),
            None => Router::new(),
        }
    }

    fn attach(&self, host: &Host) {
        let _ = self.host.set(host.clone());
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            commands::offer(&host, MANIFEST.id, "intercom_remote.status", Command::get("Remote intercom", "Who may use the intercom remotely and the link to Cloudflare.", "intercom_remote.view", "/api/admin/intercom-remote"));
            let Some(pool) = host.using::<SqlitePool>(relay_core::screens::DB) else {
                tracing::warn!("intercom_remote: there is no database, so the remote intercom cannot keep anything");
                return Ok(());
            };
            if let Err(e) = store::migrate(&pool).await {
                tracing::warn!("intercom_remote: its tables could not be made: {e}");
                return Ok(());
            }
            let realtime = Realtime::new(host.clone());
            let shared = Arc::new(Shared { host: host.clone(), pool: (*pool).clone(), realtime: Arc::clone(&realtime) });
            let media = match self.media.get() {
                Some(make) => make(host.clone(), Arc::clone(&realtime)),
                None => LiveMedia::new(host.clone(), Arc::clone(&realtime)),
            };
            let crew = Arc::new(Crew::default());
            let watch = Arc::new(Mutex::new(Watch::default()));
            let link = Link { shared: Arc::clone(&shared), crew: Arc::clone(&crew), media: Arc::clone(&media), watch: Arc::clone(&watch) };
            let bridge = Bridge::new(media, Arc::new(link));
            let hooks = Arc::new(Hooks { shared: Arc::clone(&shared), crew: Arc::clone(&crew), bridge: Arc::clone(&bridge) });
            let (seen, asks) = (Arc::downgrade(&bridge), Arc::clone(&realtime));
            host.provide(MANIFEST.id, BRIDGE, Arc::new(BridgeCap(Box::new(move || seen.upgrade().map(|b| bridge_state(&b, &watch, &asks))))));
            let task = tokio::spawn(Arc::clone(&bridge).run());
            *lock(&self.running) = Some(Arc::new(Running { shared, crew, bridge, hooks, task: Mutex::new(Some(task)) }));
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let Some(running) = lock(&self.running).take() else { return };
            running.crew.drop_all(&running.shared, "module_off");
            let task = lock(&running.task).take();
            if let Some(task) = task {
                task.abort();
                task.await.ok();
            }
            running.bridge.end().await;
            running.shared.host.withdraw_all(MANIFEST.id);
        })
    }

    fn health(&self) -> Health {
        let enrolled = self.host.get().and_then(|h| h.using::<CloudCap>(CLOUD)).is_some_and(|c| c.0.enrolled());
        if !enrolled {
            return Health::new(HealthState::Warn, "Enroll this install on the Remote access page first");
        }
        let Some((state, detail)) = self.running().map(|r| r.bridge.state()) else { return Health::new(HealthState::Idle, "The bridge is not running") };
        match state {
            State::Connected => Health::new(HealthState::Ok, "Connected to Cloudflare"),
            State::Connecting | State::Reconnecting => {
                Health::owned(HealthState::Warn, if detail.is_empty() { "Connecting to Cloudflare".to_owned() } else { detail })
            }
            State::Off => Health::new(HealthState::Idle, "The bridge is not running"),
        }
    }

    fn has_test(&self) -> bool {
        true
    }

    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let ok = match self.host.get().and_then(|h| h.using::<CloudCap>(CLOUD)) {
                Some(cloud) => cloud.0.reachable().await,
                None => false,
            };
            json!({"ok": ok, "detail": if ok { "Relay's cloud answered." } else { "Couldn't reach Relay's cloud." }})
        })
    }
}

use relay_core::commands::{self, Command};

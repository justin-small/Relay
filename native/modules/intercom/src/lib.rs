//! Intercom (#237, ported from `app/modules/intercom` in #662): phone intercom for the crew, over a media server Relay runs on this computer.
//!
//! This slice is the module's data and its admin routes: channels and members, each person's choices, the production label, the connection log,
//! signed-in phones with their credentials (a part of a core device), the settings, the phone's socket and talk leases, and the media server's
//! signalling proxy and webhook, the supervised livekit-server, the watchdog and the live page.


pub mod arbiter;
mod commands;
pub mod devices;
pub mod download;
pub mod jwt;
pub mod live;
pub mod livekit;
pub mod panels;
pub mod presence;
pub mod rooms;
pub mod routes;
pub mod seam;
pub mod rtcproxy;
pub mod settings;
pub mod store;
pub mod supervisor;
pub mod watchdog;
pub mod webhook;

use std::sync::{Arc, OnceLock};

use axum::Router;
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, CrewTab, Health, HealthState, Host, Manifest, Module, Permission};
use serde_json::Value;
use sqlx::SqlitePool;

pub use settings::KEY;

/// Announced (`Host::announce`) with the user ids whose phones should be sent their channels again, comma separated; empty for every phone.
pub const CONFIG_CHANGED: &str = "intercom.config_changed";
/// Announced with `<user id>,<channel id>` after a member's rights on a channel changed, or `-,<channel id>` after the channel went.
pub const MEMBER_CHANGED: &str = "intercom.member_changed";

pub const MANIFEST: Manifest = Manifest {
    id: "intercom",
    name: "Intercom",
    version: "0.2.0",
    summary: "Crew intercom on phones over the church network, using a media server Relay runs itself.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#intercom",
    uses: &[],
    route_prefixes: &["/api/admin/intercom", "/intercom"],
    renamed_from: "",
    section: "Crew",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "intercom.use", label: "Use the crew intercom on a phone", group: "Intercom", min_role: "member" },
    Permission { id: "intercom.view", label: "See the intercom media server and its log", group: "Intercom", min_role: "viewer" },
    Permission { id: "intercom.live", label: "Mute, release talk and set the production label on the intercom live page", group: "Intercom", min_role: "operator" },
    Permission { id: "intercom.manage", label: "Restart the intercom media server and change its settings", group: "Intercom", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[
    AdminPage {
        id: "intercom",
        title: "Channels",
        template: "admin.html",
        icon: r#"<path d="M2.5 9.5v-2a5.5 5.5 0 0 1 11 0v2"/><rect x="1.5" y="9" width="3" height="4.5" rx="1"/><rect x="11.5" y="9" width="3" height="4.5" rx="1"/>"#,
        permission: "",
        tab_of: "",
    },
    AdminPage {
        id: "intercom-phones",
        title: "Signed-in phones",
        template: "phones.html",
        icon: r#"<rect x="4.5" y="1.5" width="7" height="13" rx="1.5"/><path d="M7 12.5h2"/>"#,
        permission: "intercom.manage",
        tab_of: "",
    },
];

const TABS: &[CrewTab] = &[CrewTab { id: "intercom", title: "Intercom", template: "crew.html", permission: "intercom.use" }];

/// What the routes share once the module is attached.
#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub pool: Arc<std::sync::Mutex<Option<SqlitePool>>>,
    /// The live side (phones connected, talk leases, LiveKit rooms), while the module is on.
    pub live: Arc<std::sync::Mutex<Option<Arc<presence::Presence>>>>,
    /// The talk channels as `gear.intercom` offers them, read again after each change to a channel.
    pub gear: Arc<std::sync::Mutex<Option<Value>>>,
    /// The media server's keeper, while the module is on.
    pub server: Arc<std::sync::Mutex<Option<Arc<supervisor::Supervisor>>>>,
    /// The watchdog, while the module is on.
    pub watchdog: Arc<std::sync::Mutex<Option<Arc<watchdog::Watchdog>>>>,
    /// Counts up when something the live page shows changed, which wakes every open stream.
    pub changed: Arc<tokio::sync::watch::Sender<u64>>,
    /// The live page's one producer, however many tabs are open.
    live_feed: Arc<relay_core::fanout::Fanout<()>>,
    /// The production label, kept for the top bar's pill.
    pub label: Arc<std::sync::Mutex<String>>,
}

impl Ctx {
    pub(crate) fn watchdog(&self) -> Option<Arc<watchdog::Watchdog>> {
        self.watchdog.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub(crate) fn live(&self) -> Option<Arc<presence::Presence>> {
        self.live.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Something the live page shows changed: wake the open streams and read the label again.
    pub(crate) fn bump(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
        let pool = self.pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        if let (Some(pool), Ok(handle)) = (pool, tokio::runtime::Handle::try_current()) {
            let kept = Arc::clone(&self.label);
            handle.spawn(async move {
                if let Ok(label) = store::production(&pool).await {
                    *kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = label;
                }
            });
        }
    }

    pub(crate) fn server(&self) -> Option<Arc<supervisor::Supervisor>> {
        self.server.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Read the talk channels again for `gear.intercom`.
    pub(crate) async fn gear_changed(&self, pool: &SqlitePool) {
        if let Ok(list) = store::gear_list(pool).await { *self.gear.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(list) } else { tracing::warn!("intercom: the talk channels could not be read") }
    }
}

#[derive(Default)]
pub struct Intercom {
    ctx: OnceLock<Ctx>,
    signal_port: OnceLock<u16>,
    key_folder: OnceLock<std::path::PathBuf>,
    idle_limit: OnceLock<std::time::Duration>,
    tasks: std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl Intercom {
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep the media server's API key pair in `folder` (a test's own) instead of the install's state folder.
    #[must_use]
    pub fn with_key_folder(self, folder: std::path::PathBuf) -> Self {
        self.key_folder.set(folder).ok();
        self
    }

    /// Reach the media server on another port than LiveKit's own (a test's fake).
    #[must_use]
    pub fn with_signal_port(self, port: u16) -> Self {
        self.signal_port.set(port).ok();
        self
    }

    /// Drop a phone that says nothing for `limit` instead of [`presence::IDLE`] (a test's, which cannot wait that long).
    #[must_use]
    pub fn with_idle_limit(self, limit: std::time::Duration) -> Self {
        self.idle_limit.set(limit).ok();
        self
    }
}

impl Module for Intercom {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "intercom", label: "Intercom audio (LiveKit media)", media: true, exclusive: false }]
    }

    fn defaults(&self) -> Value {
        settings::defaults()
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn clean(&self, raw: &Value) -> Value {
        settings::clean(raw)
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["intercom.js", "live.js", "health.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["intercom.css"]
    }

    fn crew_tabs(&self) -> &'static [CrewTab] {
        TABS
    }

    fn crew_scripts(&self) -> &'static [&'static str] {
        &["livekit-client.umd.js", "crew.js"]
    }

    fn crew_styles(&self) -> &'static [&'static str] {
        &["crew.css"]
    }

    /// Never on the plain-HTTP viewer port, so a remote access tunnel carries none of the local intercom.
    fn microphone_pages(&self) -> &'static [&'static str] {
        &["/crew"] // push to talk on the crew page; Chrome refuses the microphone without this
    }

    fn panel_prefixes(&self) -> &'static [&'static str] {
        &["/intercom/api", "/intercom/ws", "/intercom/rtc"]
    }

    fn routes(&self) -> Router {
        match self.ctx.get() {
            Some(c) => routes::router(c.clone()),
            None => Router::new(),
        }
    }

    fn attach(&self, host: &Host) {
        let _ = self.ctx.set(Ctx { host: host.clone(), pool: Arc::default(), live: Arc::default(), gear: Arc::default(), server: Arc::default(), watchdog: Arc::default(), changed: Arc::default(), live_feed: Arc::default(), label: Arc::default() });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return Ok(()) };
            let Some(pool) = host.using::<SqlitePool>(relay_core::screens::DB) else {
                tracing::warn!("intercom: there is no database, so the intercom cannot keep anything");
                return Ok(());
            };
            if let Err(e) = store::migrate(&pool).await {
                tracing::warn!("intercom: its tables could not be made: {e}");
                return Ok(());
            }
            *c.pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((*pool).clone());
            // Sessions a crash left open are over.
            if store::close_stale_sessions(&pool).await.is_err() {
                tracing::warn!("intercom: old sessions could not be closed");
            }
            // The core channel list (#538): one talk channel per intercom channel.
            c.gear_changed(&pool).await;
            let talk = Arc::clone(&c.gear);
            host.provide(MANIFEST.id, "gear.intercom", Arc::new(relay_core::caps::GearFeed(Box::new(move || talk.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()))));
            // The phones list reads this module's part of a phone.
            let part_pool = (*pool).clone();
            let (gone_pool, gone_ctx) = ((*pool).clone(), Arc::clone(&c.live));
            host.provide(
                MANIFEST.id,
                &format!("{}{}", relay_core::caps::DEVICE_PART_PREFIX, devices::PART),
                Arc::new(relay_core::caps::DevicePart {
                    kind: devices::PART.to_owned(),
                    label: "Intercom".to_owned(),
                    table: "intercom_devices".to_owned(),
                    // Sign the phone out and close its socket before core forgets the device.
                    revoke: Box::new(move |id: i64| {
                        let (pool, live) = (gone_pool.clone(), Arc::clone(&gone_ctx));
                        Box::pin(async move {
                            let Ok(rows) = devices::revoke_core(&pool, id).await else {
                                tracing::warn!("intercom: a forgotten phone could not be signed out");
                                return;
                            };
                            let live = live.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                            if let Some(live) = live {
                                for (device, user) in rows {
                                    live.revoked(device, user).await;
                                }
                            }
                        })
                    }),
                    describe: Box::new(move |id: i64| {
                        let pool = part_pool.clone();
                        Box::pin(async move { devices::describe_core(&pool, id).await.unwrap_or_default() })
                    }),
                }),
            );
            // The live side: the talk leases, LiveKit's rooms and the phones' sockets.
            let (port, folder) = (self.signal_port.get().copied().unwrap_or(livekit::SIGNAL_PORT), self.key_folder.get().cloned().unwrap_or_else(livekit::state_folder));
            let server = supervisor::Supervisor::new(host.clone(), folder.clone(), port, supervisor::Timing::default());
            // A test keeps its keys in a folder of its own, and must never fetch anything or run what this computer has installed.
            if self.key_folder.get().is_none() {
                server.look_in(supervisor::HOMEBREW);
                if std::env::var_os("RELAY_LIVEKIT_NO_DOWNLOAD").is_none() {
                    server.fetch_from(download::asset());
                }
            }
            let (restart_pool, restart_ctx) = ((*pool).clone(), c.clone());
            server.on_restart(Arc::new(move || {
                let (pool, ctx) = (restart_pool.clone(), restart_ctx.clone());
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    handle.spawn(async move {
                        if store::note(&pool, "livekit_restarted", None, None, None, &serde_json::json!({})).await.is_err() {
                            tracing::warn!("intercom: could not log livekit_restarted");
                        }
                        ctx.bump();
                    });
                }
            }));
            server.begin();
            *c.server.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::clone(&server));
            let rooms = rooms::Rooms::build(&host, (*pool).clone(), port, folder);
            let arbiter = Arc::new(arbiter::Arbiter::default());
            let live = presence::Presence::new((*pool).clone(), Arc::clone(&rooms), Arc::clone(&arbiter));
            *c.live.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::clone(&live));
            if let Some(limit) = self.idle_limit.get() {
                live.idle_after(*limit);
            }
            let asked = host.clone();
            live.require(Arc::new(move |user| {
                let host = asked.clone();
                Box::pin(async move { host.user_can(user, "intercom.use").await })
            }));
            let heard = c.clone();
            live.on_change(Arc::new(move || heard.bump()));
            c.bump(); // the label, for the pill
            // For a module that brings phones in from outside (#277).
            let seam = seam::Seam { pool: (*pool).clone(), live: Arc::clone(&live) };
            host.provide(MANIFEST.id, relay_core::remote::INTERCOM, Arc::new(relay_core::remote::IntercomCap(Arc::new(seam))));
            let watchdog = watchdog::Watchdog::new(host.clone(), (*pool).clone());
            *c.watchdog.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::clone(&watchdog));
            if store::note(&pool, "server_restart", None, None, None, &serde_json::json!({})).await.is_err() {
                tracing::warn!("intercom: could not log server_restart");
            }
            // Someone signed out everywhere or was turned off: their phones are signed out of the intercom too.
            let me = Arc::clone(&live);
            host.listen(MANIFEST.id, relay_core::caps::USER_SIGNED_OUT, Arc::new(move |id: &str| {
                if let (Ok(id), true) = (id.parse::<i64>(), tokio::runtime::Handle::try_current().is_ok()) {
                    let me = Arc::clone(&me);
                    tokio::spawn(async move { me.user_signed_out(id).await });
                }
            }));
            let me = Arc::clone(&live);
            host.listen(MANIFEST.id, relay_core::caps::SESSION_ENDED, Arc::new(move |key: &str| {
                if tokio::runtime::Handle::try_current().is_ok() {
                    let (me, key) = (Arc::clone(&me), key.to_owned());
                    tokio::spawn(async move { me.session_ended(&key).await });
                }
            }));
            // What phones may use changed (`CONFIG_CHANGED`: user ids, or `*` for every phone), or someone's rights on a channel did (`MEMBER_CHANGED`).
            let me = Arc::clone(&live);
            host.listen(MANIFEST.id, CONFIG_CHANGED, Arc::new(move |who: &str| {
                if tokio::runtime::Handle::try_current().is_ok() {
                    let me = Arc::clone(&me);
                    let users: Option<std::collections::HashSet<i64>> = (who != "*").then(|| who.split(',').filter_map(|u| u.parse().ok()).collect());
                    tokio::spawn(async move { me.push_config(users.as_ref()).await });
                }
            }));
            let me = Arc::clone(&live);
            host.listen(MANIFEST.id, MEMBER_CHANGED, Arc::new(move |arg: &str| {
                let Some((user, channel)) = arg.split_once(',').and_then(|(u, c)| Some((u, c.parse::<i64>().ok()?))) else { return };
                if tokio::runtime::Handle::try_current().is_ok() {
                    let (me, user) = (Arc::clone(&me), user.parse::<i64>().ok());
                    tokio::spawn(async move { me.member_changed(user, channel).await });
                }
            }));
            let mut tasks = self.tasks.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            tasks.push(tokio::spawn(Arc::clone(&watchdog).measure_lag()));
            let (checked, phones, leases, told) = (Arc::clone(&server), Arc::clone(&live), Arc::clone(&arbiter), c.clone());
            let bridged = host.clone();
            tasks.push(tokio::spawn(async move {
                loop {
                    // The bridge card shows only while a module bridges the intercom to the outside.
                    let bridge = bridged.using::<relay_core::remote::BridgeCap>(relay_core::remote::BRIDGE).and_then(|b| (b.0)());
                    phones.set_remote(bridge.as_ref().map(|b| b.state == "connected"));
                    phones.check_permitted().await;
                    if watchdog.tick(&checked, &phones, &leases, bridge.as_ref()).await {
                        told.bump();
                    }
                    tokio::time::sleep(std::time::Duration::from_secs_f64(watchdog::EVERY_S)).await;
                }
            }));
            // Talk leases are swept twice a second; armed rooms are watched every 0.3 s and reconciled every 10 s.
            let sweeper = Arc::clone(&arbiter);
            tasks.push(tokio::spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs_f64(arbiter::SWEEP_EVERY_S)).await;
                    sweeper.sweep().await;
                }
            }));
            let watched = Arc::clone(&rooms);
            tasks.push(tokio::spawn(async move {
                let mut last: Option<std::time::Instant> = None;
                loop {
                    let due = last.is_none_or(|t| t.elapsed().as_secs_f64() >= rooms::RECONCILE_EVERY_S);
                    if due {
                        last = Some(std::time::Instant::now());
                    }
                    watched.watch_once(due).await;
                    tokio::time::sleep(std::time::Duration::from_secs_f64(rooms::WATCH_EVERY_S)).await;
                }
            }));
            // The connection log is kept `log_days` days, pruned now and daily.
            let (kept, prune_pool) = (host.clone(), (*pool).clone());
            let shutdown = host.shutdown.clone();
            tasks.push(tokio::spawn(async move {
                loop {
                    let days = settings::log_days(&kept.settings(KEY).unwrap_or(Value::Null));
                    store::prune_events(&prune_pool, days).await.ok();
                    tokio::select! {
                        () = tokio::time::sleep(std::time::Duration::from_hours(24)) => {}
                        () = shutdown.wait() => return,
                    }
                }
            }));
            // Caption panels join channels too (#498); their menu offers it while this runs.
            host.provide(MANIFEST.id, relay_core::caps::PANEL_INTERCOM, Arc::new(relay_core::caps::PanelIntercom));
            commands::offer(&host);
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            for task in self.tasks.lock().unwrap_or_else(std::sync::PoisonError::into_inner).drain(..) {
                task.abort();
            }
            if let Some(c) = self.ctx.get() {
                if let Some(live) = c.live.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
                    for conn in live.connected() {
                        live.drop_device(conn.device_id, 1001, "server_stopping");
                    }
                }
                let server = c.server.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
                if let Some(server) = server {
                    server.end().await;
                }
                *c.watchdog.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                *c.pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                c.changed.send_modify(|n| *n = n.wrapping_add(1)); // open streams see there is nothing left and end
                c.host.withdraw_all(MANIFEST.id);
            }
        })
    }

    fn pills(&self) -> Vec<Value> {
        let Some(c) = self.ctx.get() else { return Vec::new() };
        let Some(live) = c.live() else { return Vec::new() };
        let label = c.label.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        let text = if label.is_empty() { "INTERCOM LIVE".to_owned() } else { format!("INTERCOM LIVE · {label}") };
        let mut out = vec![serde_json::json!({"id": "intercom", "text": text, "count": live.count(), "href": "#intercom"})];
        let cards = c.watchdog().map_or_default(|w| w.cards());
        let bad: Vec<_> = cards.iter().filter(|card| card.state >= watchdog::Level::Warn).collect();
        if let Some(first) = bad.first() {
            let what = if bad.len() == 1 { first.title.to_uppercase() } else { format!("{} PROBLEMS", bad.len()) };
            let level = if bad.iter().any(|card| card.state == watchdog::Level::Error) { "error" } else { "warn" };
            out.push(serde_json::json!({"id": "intercom-health", "level": level, "href": "#intercom", "text": format!("INTERCOM {what}")}));
        }
        out
    }

    fn health(&self) -> Health {
        use supervisor::State;
        // A watchdog card at warn or error (#276) wins; otherwise LiveKit's own state.
        if let Some(w) = self.ctx.get().and_then(Ctx::watchdog) {
            let worst = w.state();
            if worst >= watchdog::Level::Warn {
                let said: Vec<String> = w.cards().iter().filter(|c| c.state == worst).map(|c| format!("{}: {}", c.title, c.detail)).collect();
                let state = if worst == watchdog::Level::Error { HealthState::Error } else { HealthState::Warn };
                return Health::owned(state, said.join("; "));
            }
        }
        match self.ctx.get().and_then(Ctx::server).map_or(State::Off, |s| s.state()) {
            State::Running => Health::new(HealthState::Ok, "LiveKit is running"),
            State::Downloading | State::Starting | State::Restarting => Health::new(HealthState::Warn, "LiveKit is starting"),
            State::Missing => Health::new(HealthState::Error, "livekit-server is not installed"),
            State::Error => Health::new(HealthState::Error, "LiveKit could not be started"),
            State::Off => Health::new(HealthState::Idle, "LiveKit is not running"),
        }
    }

    fn network_changed(&self) {
        // LiveKit reads its address only when it starts: start it again on the port it goes to now.
        let Some(server) = self.ctx.get().and_then(Ctx::server) else { return };
        if server.state() != supervisor::State::Off && tokio::runtime::Handle::try_current().is_ok() {
            tokio::spawn(async move { server.restart().await });
        }
    }
}

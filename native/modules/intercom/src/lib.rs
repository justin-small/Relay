//! Intercom (#237, ported from `app/modules/intercom` in #662): phone intercom for the crew, over a media server Relay runs on this computer.
//!
//! This slice is the module's data and its admin routes: channels and members, each person's choices, the production label, the connection log,
//! signed-in phones with their credentials (a part of a core device), and the module's settings. The phone's socket and presence, the talk leases,
//! the supervised livekit-server with its signalling proxy and webhook, the watchdog and the live page follow in later slices, and until they do
//! the Rust server mounts the module only with `RELAY_RUST_INTERCOM` set, so an install that has run Python keeps the whole module in the app.

#![allow(clippy::result_large_err)]

pub mod arbiter;
pub mod devices;
pub mod livekit;
pub mod presence;
pub mod rooms;
pub mod routes;
pub mod settings;
pub mod store;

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
        icon: r##"<path d="M2.5 9.5v-2a5.5 5.5 0 0 1 11 0v2"/><rect x="1.5" y="9" width="3" height="4.5" rx="1"/><rect x="11.5" y="9" width="3" height="4.5" rx="1"/>"##,
        permission: "",
        tab_of: "",
    },
    AdminPage {
        id: "intercom-phones",
        title: "Signed-in phones",
        template: "phones.html",
        icon: r##"<rect x="4.5" y="1.5" width="7" height="13" rx="1.5"/><path d="M7 12.5h2"/>"##,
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
}

impl Ctx {
    /// Read the talk channels again for `gear.intercom`.
    pub(crate) async fn gear_changed(&self, pool: &SqlitePool) {
        match store::gear_list(pool).await {
            Ok(list) => *self.gear.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(list),
            Err(_) => tracing::warn!("intercom: the talk channels could not be read"),
        }
    }
}

#[derive(Default)]
pub struct Intercom {
    ctx: OnceLock<Ctx>,
    signal_port: OnceLock<u16>,
    key_folder: OnceLock<std::path::PathBuf>,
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
        let _ = self.ctx.set(Ctx { host: host.clone(), pool: Arc::default(), live: Arc::default(), gear: Arc::default() });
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
            let rooms = rooms::Rooms::build(&host, (*pool).clone(), self.signal_port.get().copied().unwrap_or(livekit::SIGNAL_PORT), self.key_folder.get().cloned().unwrap_or_else(livekit::state_folder));
            let arbiter = Arc::new(arbiter::Arbiter::default());
            let live = presence::Presence::new((*pool).clone(), Arc::clone(&rooms), Arc::clone(&arbiter));
            *c.live.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::clone(&live));
            // Someone signed out everywhere or was turned off: their phones are signed out of the intercom too.
            let me = Arc::clone(&live);
            host.listen(MANIFEST.id, relay_core::caps::USER_SIGNED_OUT, Arc::new(move |id: &str| {
                if let (Ok(id), true) = (id.parse::<i64>(), tokio::runtime::Handle::try_current().is_ok()) {
                    let me = Arc::clone(&me);
                    tokio::spawn(async move { me.user_signed_out(id).await });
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
            let (days, prune_pool) = (settings::log_days(&host.settings(KEY).unwrap_or(Value::Null)), (*pool).clone());
            let shutdown = host.shutdown.clone();
            tokio::spawn(async move {
                loop {
                    store::prune_events(&prune_pool, days).await.ok();
                    tokio::select! {
                        () = tokio::time::sleep(std::time::Duration::from_secs(24 * 3600)) => {}
                        () = shutdown.wait() => return,
                    }
                }
            });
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
                *c.pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                c.host.withdraw_all(MANIFEST.id);
            }
        })
    }

    fn health(&self) -> Health {
        Health::new(HealthState::Idle, "The intercom's media server is not in the Rust server yet")
    }
}

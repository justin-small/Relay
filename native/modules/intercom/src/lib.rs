//! Intercom (#237, ported from `app/modules/intercom` in #662): phone intercom for the crew, over a media server Relay runs on this computer.
//!
//! This slice is the module's data and its admin routes: channels and members, each person's choices, the production label, the connection log,
//! signed-in phones with their credentials (a part of a core device), and the module's settings. The phone's socket and presence, the talk leases,
//! the supervised livekit-server with its signalling proxy and webhook, the watchdog and the live page follow in later slices, and until they do
//! the Rust server mounts the module only with `RELAY_RUST_INTERCOM` set, so an install that has run Python keeps the whole module in the app.

#![allow(clippy::result_large_err)]

pub mod devices;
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
}

#[derive(Default)]
pub struct Intercom {
    ctx: OnceLock<Ctx>,
}

impl Intercom {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Module for Intercom {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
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
        let _ = self.ctx.set(Ctx { host: host.clone(), pool: Arc::default() });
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
            // The phones list reads this module's part of a phone.
            let part_pool = (*pool).clone();
            host.provide(
                MANIFEST.id,
                &format!("{}{}", relay_core::caps::DEVICE_PART_PREFIX, devices::PART),
                Arc::new(relay_core::caps::DevicePart {
                    kind: devices::PART.to_owned(),
                    label: "Intercom".to_owned(),
                    table: "intercom_devices".to_owned(),
                    describe: Box::new(move |id: i64| {
                        let pool = part_pool.clone();
                        Box::pin(async move { devices::describe_core(&pool, id).await.unwrap_or_default() })
                    }),
                }),
            );
            // Someone signed out everywhere or was turned off: their phones are signed out of the intercom too.
            let signed_out = (*pool).clone();
            host.listen(MANIFEST.id, relay_core::caps::USER_SIGNED_OUT, Arc::new(move |id: &str| {
                if let (Ok(id), true) = (id.parse::<i64>(), tokio::runtime::Handle::try_current().is_ok()) {
                    let pool = signed_out.clone();
                    tokio::spawn(async move {
                        devices::revoke_user(&pool, id, None, "signed_out").await.ok();
                    });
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
            if let Some(c) = self.ctx.get() {
                *c.pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                c.host.withdraw_all(MANIFEST.id);
            }
        })
    }

    fn health(&self) -> Health {
        Health::new(HealthState::Idle, "The intercom's media server is not in the Rust server yet")
    }
}

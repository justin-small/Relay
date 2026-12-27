//! NDI (#294; ported from `app/modules/ndi` in #658): finds NDI sources on the network and shares one receiver per source with everything
//! in Relay that uses NDI, with the frames never entering Python.
//!
//! Settings (every key and limit of the Python module), discovery (mDNS and the SDK's finder), the receiver pool, the single-source viewer,
//! multiviews, analysis, the router, test patterns, page outputs, the Bridge, the bus input and output, and the hooks and board widgets other
//! modules use. `docs/rust-server.md` says what each needs of core and what is left.


pub mod bridge;
mod commands;
pub mod finds;
pub mod hooks;
pub mod listen;
pub mod viewer;
pub mod widgets;
pub mod watch;
pub mod font;
pub mod render;
pub mod testpatterns;
pub mod trace;
pub mod discovery;
pub mod analysis;
pub mod bus;
pub mod multiview;
pub mod outputs;
pub mod pool;
pub mod ptz;
pub mod router;
pub mod service;
pub mod settings;
pub mod sync;

mod routes;

use std::sync::{Arc, OnceLock};

use crate::sync::Mutex;

use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, HealthState, Host, Manifest, Module, Permission};
use serde_json::Value;

use crate::service::Service;

pub const MANIFEST: Manifest = Manifest {
    id: "ndi",
    name: "NDI",
    version: "1.0.0",
    summary: "Finds NDI video sources on the network (cameras, converters, software) and shares one receiver per source with everything in Relay that uses NDI.",
    settings_key: "ndi",
    guide: "/docs/ndi",
    uses: &["blackmagic", "obs", "tally_arbiter"],
    route_prefixes: &["/api/admin/ndi", "/ndi", "/panel-video"],
    renamed_from: "",
    section: "Show",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "ndi.view", label: "See the NDI sources found on the network", group: "NDI", min_role: "viewer" },
    Permission { id: "ndi.manage", label: "Scan for NDI sources and set the extra addresses and groups to search", group: "NDI", min_role: "admin" },
];

pub type Slot = Arc<Mutex<Option<Arc<Service>>>>;

pub struct Ndi {
    host: OnceLock<Host>,
    slot: Slot,
    live: bool,
}

impl Default for Ndi {
    fn default() -> Self {
        Self::new()
    }
}

impl Ndi {
    pub fn new() -> Self {
        Self::switched(true)
    }

    /// A module that serves its routes and starts only when `live`.
    pub fn switched(live: bool) -> Self {
        Self { host: OnceLock::new(), slot: Slot::default(), live }
    }

    /// The slot the routes read the service from.
    pub fn slot(&self) -> &Slot {
        &self.slot
    }

    /// A module whose service a test built.
    pub fn with_service(host: Host, service: Service) -> Self {
        let me = Self::switched(true);
        let _ = me.host.set(host);
        if let Ok(mut s) = me.slot.lock() {
            *s = Some(Arc::new(service));
        }
        me
    }
}

const NDI_PAGES: &[AdminPage] = &[AdminPage { id: "ndi", title: "NDI", template: "ndi.html", icon: r#"<rect x="2" y="4" width="12" height="8" rx="1"/><path d="M5 7v2.5M5 7l2 2.5V7M10 7h1.5M10 9.5h1.5"/>"#, permission: "", tab_of: "" }];

impl Module for Ndi {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "ndi", label: "NDI discovery (multicast DNS) and video", media: false, exclusive: false }]
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn defaults(&self) -> Value {
        settings::defaults()
    }

    fn clean(&self, raw: &Value) -> Value {
        settings::clean_settings(raw)
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        NDI_PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["ndi.js", "ndi-router.js", "ndi-analysis.js", "ndi-tests.js", "ndi-watch.js", "ndi-panels.js", "ndi-bridge.js"]
    }

    fn panel_prefixes(&self) -> &'static [&'static str] {
        &["/ndi"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["ndi.css"]
    }

    fn routes(&self) -> axum::Router {
        match self.host.get() {
            Some(host) if self.live => routes::router(host.clone(), Arc::clone(&self.slot)),
            _ => axum::Router::new(),
        }
    }

    fn signs(&self) -> &'static [relay_core::finds::Sign] {
        finds::SIGNS
    }

    fn attach(&self, host: &Host) {
        let _ = self.host.set(host.clone());
    }

    fn start(&self, host: Host, settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            if !self.live {
                return Ok(());
            }
            let service = Arc::new(Service::new(host.clone(), settings));
            let watching = Arc::clone(&service);
            host.provide(MANIFEST.id, &format!("{}{}", relay_core::caps::SCHEDULE_USERS_PREFIX, MANIFEST.id), Arc::new(relay_core::caps::ScheduleUsers(Box::new(move |named: String| {
                let service = Arc::clone(&watching);
                Box::pin(async move { service.schedule_users(&named) })
            }))));
            host.provide(MANIFEST.id, relay_core::ndi::NDI, Arc::new(relay_core::ndi::NdiCap(Arc::new(hooks::Hooks(Arc::downgrade(&service))))));
            let sources = Arc::downgrade(&service);
            let known: pool::Known = Arc::new(move |name| sources.upgrade()?.source(name));
            host.provide(MANIFEST.id, relay_core::caps::PTZ_NDI, Arc::new(ptz::capability(known)));
            let shown = Arc::downgrade(&service);
            host.provide(MANIFEST.id, relay_core::caps::PANEL_VIDEO, Arc::new(relay_core::caps::PanelVideo(Box::new(move || shown.upgrade().map_or_default(|s| s.panel_videos())))));
            let gear = Arc::downgrade(&service);
            host.provide(MANIFEST.id, hooks::GEAR_NDI, Arc::new(relay_core::caps::GearFeed(Box::new(move || {
                let s = gear.upgrade()?;
                Some(serde_json::json!({"channels": [{"items": s.gear_list()}]}))
            }))));
            let path = Arc::downgrade(&service);
            host.provide(MANIFEST.id, &format!("{}{}", relay_core::caps::TRACE_PREFIX, MANIFEST.id), Arc::new(relay_core::caps::TraceSource {
                permission: "ndi.view",
                hops: Box::new(move || {
                    let service = path.upgrade();
                    Box::pin(async move {
                        let Some(s) = service else { return Vec::new() };
                        let routes = match s.router() {
                            Some(r) => r.snapshot().await["routes"].as_array().cloned().unwrap_or_default(),
                            None => Vec::new(),
                        };
                        let multiviews = s.settings()["multiviews"].as_array().cloned().unwrap_or_default();
                        trace::hops(&s.sources(), &routes, &multiviews)
                    })
                }),
            }));
            let (defs, data) = (Arc::downgrade(&service), Arc::downgrade(&service));
            host.provide(MANIFEST.id, &format!("{}{}", relay_core::caps::BOARD_WIDGETS, MANIFEST.id), Arc::new(relay_core::caps::BoardWidgets {
                definitions: Box::new(move || defs.upgrade().map_or_default(|s| widgets::definitions(&s.sources()))),
                data: Box::new(move |items: &[Value]| data.upgrade().map_or(Value::Null, |s| s.board_data(items))),
            }));
            // On a blocking thread: it writes the SDK's config file and loads the NDI library.
            let starting = Arc::clone(&service);
            // A missing runtime is not a failed start: the module stays up to say so on its page and in its health.
            let started = tokio::task::spawn_blocking(move || starting.start()).await;
            if let Ok(mut s) = self.slot.lock() {
                *s = Some(Arc::clone(&service));
            }
            commands::offer(&host);
            started.map(drop).map_err(|_| AppError::new(relay_core::error::ErrorCode::Unavailable).because("NDI did not start"))
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let service = self.slot.lock().ok().and_then(|mut s| s.take());
            if let Some(host) = self.host.get() {
                host.withdraw_all(commands::OWNER);
            }
            if let Some(service) = service {
                service.stop().await;
            }
        })
    }

    fn health(&self) -> Health {
        let Some(service) = self.slot.lock().ok().and_then(|s| s.clone()) else { return Health::idle() };
        service.health()
    }
}

/// Nothing to say about a state that is not running.
pub(crate) const NOT_RUNNING: Health = Health::new(HealthState::Warn, "Off");

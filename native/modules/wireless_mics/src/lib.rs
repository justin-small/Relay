//! Wireless mics (`app/modules/wireless_mics`, #153; ported in #677), slice 1: shows battery, signal, audio and mute for Shure wireless receivers, and lists manual
//! mics and in-ear packs, each tied to a Planning Center position. A module (#157): switched on and off at run time; while off it holds no connection and adds no
//! route or page.
//!
//! UNPROVEN ON HARDWARE: the Shure client was written from Shure's command strings and tested against a fake receiver; no Shure receiver has been available.
//! It joins Planning Center and imports nothing of it: the positions come from core's directory (`core.directory`) and who is scheduled from the rundown
//! (`plan.rundown_now`), both asked at the moment of need, so it works with Planning Center off (manual gear and receivers still show, with no names).

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "wireless_mics";

pub mod bench;
pub mod finds;
pub mod routes;
pub mod service;
pub mod settings;
pub mod shure;
pub mod trace;
pub mod web;

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use axum::Router;
use relay_core::caps::{DeviceList, GearFeed, Readiness, TraceSource, WirelessReadings, DANTE_ROUTING, DIRECTORY_CHANGED, READINESS_PREFIX, TRACE_PREFIX, WIRELESS_READINGS};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::Value;

use crate::routes::Ctx;

pub const MANIFEST: Manifest = Manifest {
    id: "wireless_mics",
    name: "Wireless mics",
    version: "0.1.0",
    summary: "Shows battery, signal, audio and mute for Shure wireless receivers, and lists manual mics and in-ear packs, each tied to a Planning Center position. Unproven on real receivers.",
    settings_key: KEY,
    guide: "",
    uses: &["planning_center", "dante"],
    route_prefixes: &["/api/admin/wireless-mics"],
    renamed_from: "",
    section: "Sound",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "wireless_mics.view", label: "See the wireless mics' battery, signal and positions", group: "Wireless mics", min_role: "viewer" },
    Permission { id: "wireless_mics.manage", label: "Change the receivers, manual mics and positions", group: "Wireless mics", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "wirelessmics",
    title: "Wireless mics",
    template: "wireless_mics.html",
    icon: r#"<rect x="6" y="1.5" width="4" height="7" rx="2"/><path d="M4 7.5a4 4 0 0 0 8 0M8 11.5v3"/>"#,
    permission: "",
    tab_of: "",
}];

#[derive(Default)]
pub struct WirelessMics {
    ctx: OnceLock<Ctx>,
    host: Mutex<Option<Host>>,
}

impl WirelessMics {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Module for WirelessMics {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "wireless_mics", label: "Wireless mic receivers (TCP)", media: false, exclusive: false }]
    }

    fn defaults(&self) -> Value {
        settings::defaults()
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn clean(&self, raw: &Value) -> Value {
        settings::clean_settings(raw)
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["wireless_mics.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["wireless_mics.css"]
    }

    fn routes(&self) -> Router {
        match self.ctx.get() {
            Some(c) => routes::router(c.clone()),
            None => Router::new(),
        }
    }

    fn signs(&self) -> &'static [relay_core::finds::Sign] {
        finds::SIGNS
    }

    fn adopt(&self, settings: &Value, found: &relay_core::finds::Found) -> Result<relay_core::finds::Adopt, &'static str> {
        finds::adopt(settings, found)
    }

    fn attach(&self, host: &Host) {
        let _ = self.ctx.set(Ctx { host: host.clone(), service: service::Wireless::new(host.clone()), bench: Arc::default() });
        *self.host.lock().unwrap_or_else(PoisonError::into_inner) = Some(host.clone());
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return Ok(()) };
            commands::offer(&host, MANIFEST.id, "wireless_mics.status", Command::get("Wireless mics", "Each wireless mic: who or what position has it, battery and signal.", "wireless_mics.view", "/api/admin/wireless-mics"));
            // A position was renamed in Planning Center: bring the saved names up to date. Registered here, not in `attach`, because `stop` withdraws it.
            let service = Arc::clone(&c.service);
            host.listen(MANIFEST.id, DIRECTORY_CHANGED, Arc::new(move |_: &str| service.refresh_saved()));
            c.service.start().await;
            let service = Arc::clone(&c.service);
            host.provide(MANIFEST.id, &format!("gear.{}", MANIFEST.id), Arc::new(GearFeed(Box::new(move || Some(trace::connectors(&service.settings()))))));
            let service = Arc::clone(&c.service);
            host.provide(MANIFEST.id, WIRELESS_READINGS, Arc::new(WirelessReadings(Box::new(move || service.readings()))));
            let service = Arc::clone(&c.service);
            host.provide(MANIFEST.id, &format!("{READINESS_PREFIX}{}", MANIFEST.id), Arc::new(Readiness { label: "Wireless mics", check: Box::new(move || service.ready()) }));
            let (service, lookup) = (Arc::clone(&c.service), host.clone());
            let hops = Box::new(move || -> BoxFuture<'static, Vec<Value>> {
                let dante = lookup.using::<DeviceList>(DANTE_ROUTING).map_or_default(|d| (d.0)());
                let hops = trace::hops(&service.settings(), &service.cards(), &dante);
                Box::pin(async move { hops })
            });
            host.provide(MANIFEST.id, &format!("{TRACE_PREFIX}{}", MANIFEST.id), Arc::new(TraceSource { permission: "wireless_mics.view", hops }));
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let host = self.host.lock().unwrap_or_else(PoisonError::into_inner).clone();
            if let Some(h) = host {
                h.withdraw_all(MANIFEST.id);
            }
            if let Some(c) = self.ctx.get() {
                c.service.stop().await;
            }
        })
    }

    fn has_test(&self) -> bool {
        true
    }

    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move { self.ctx.get().map_or_else(|| serde_json::json!({"ok": false, "detail": "Not running."}), |c| c.service.test()) })
    }

    /// Its port went away, came back or was re-chosen: connect again through where it goes now.
    fn network_changed(&self) {
        if let Some(c) = self.ctx.get() {
            let service = Arc::clone(&c.service);
            tokio::spawn(async move { service.restart().await });
        }
    }

    fn health(&self) -> Health {
        self.ctx.get().map_or_else(Health::idle, |c| c.service.health())
    }
}

use relay_core::commands::{self, Command};

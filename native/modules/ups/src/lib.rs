//! UPS monitoring (`app/modules/ups`, #710). Relay asks each UPS over SNMP how it is doing and says so: on the module's
//! page, as health, on the network map, and by flashing an alert button when the mains go, the battery runs low or the
//! UPS stops answering. It only reads; it never shuts anything down or changes a UPS.
//!
//! SNMP v2c only, with the standard UPS-MIB (RFC 1628) and APC's `PowerNet` variables (`reading.rs`). Traffic leaves by
//! the `ups` traffic class's network port.

pub mod finds;
pub mod reading;
pub mod routes;
pub mod service;
pub mod settings;

use std::sync::{Arc, OnceLock};

use axum::Router;
use relay_core::caps::GearFeed;
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::Value;

use crate::service::Service;

pub const KEY: &str = "ups";

pub const MANIFEST: Manifest = Manifest {
    id: "ups",
    name: "UPS monitoring",
    version: "1.1.0",
    summary: "Watches each UPS over SNMP and alerts when it runs on battery.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#ups-monitoring",
    uses: &[],
    route_prefixes: &["/api/admin/ups"],
    renamed_from: "",
    section: "Network",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "ups.view", label: "See how each UPS is doing", group: "UPS monitoring", min_role: "viewer" },
    Permission { id: "ups.manage", label: "Change which UPSs are watched", group: "UPS monitoring", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "ups",
    title: "UPS",
    template: "ups.html",
    icon: r#"<rect x="3" y="4" width="10" height="9" rx="1"/><path d="M6 4V2.5M10 4V2.5M8.6 6 7 9h2l-1.6 3"/>"#,
    permission: "",
    tab_of: "",
}];

#[derive(Default)]
pub struct Ups {
    service: OnceLock<Arc<Service>>,
}

impl Ups {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn service(&self) -> Option<&Arc<Service>> {
        self.service.get()
    }
}

impl Module for Ups {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "ups", label: "UPS monitoring (SNMP)", media: false, exclusive: false }]
    }

    fn defaults(&self) -> Value {
        settings::defaults()
    }

    fn secret_settings(&self) -> &'static [&'static str] {
        &["community"]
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
        &["ups.js"]
    }

    fn network_map_adds(&self) -> &'static str {
        "Each UPS Relay watches."
    }

    fn routes(&self) -> Router {
        self.service.get().map_or_else(Router::new, |s| routes::router(Arc::clone(s)))
    }

    fn signs(&self) -> &'static [relay_core::finds::Sign] {
        finds::SIGNS
    }

    fn adopt(&self, settings: &Value, found: &relay_core::finds::Found) -> Result<relay_core::finds::Adopt, &'static str> {
        finds::adopt(settings, found)
    }

    fn attach(&self, host: &Host) {
        let _ = self.service.set(Service::new(host.clone()));
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            commands::offer(&host, MANIFEST.id, "ups.status", Command::get("UPS status", "Each UPS: mains or battery, charge and runtime.", "ups.view", "/api/admin/ups"));
            if let Some(service) = self.service.get() {
                let feed = Arc::clone(service);
                host.provide(MANIFEST.id, "gear.ups", Arc::new(GearFeed(Box::new(move || Some(feed.gear())))));
                service.start();
            }
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(service) = self.service.get() {
                service.stop().await;
            }
        })
    }

    fn has_test(&self) -> bool {
        true
    }

    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            match self.service.get() {
                Some(s) => s.test().await,
                None => serde_json::json!({"ok": false, "detail": "Not running."}),
            }
        })
    }

    fn health(&self) -> Health {
        self.service.get().map_or_else(Health::idle, |s| s.health())
    }
}

use relay_core::commands::{self, Command};

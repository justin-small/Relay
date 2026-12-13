//! Network discovery (`app/modules/network_discovery`, #709). On a timer, or when asked, Relay sends an SNMP question to
//! every address in the ranges the operator set, asks those that answer for their ports' addresses and LLDP neighbours,
//! and adds them to the network map with when each was last seen.
//!
//! It reads only, stays inside private address ranges, and does nothing until a range is set. Traffic leaves by the
//! `network_discovery` traffic class's network port.

pub mod found;
pub mod routes;
pub mod scope;
pub mod service;
pub mod settings;

use std::sync::{Arc, OnceLock};

use axum::Router;
use relay_core::caps::GearFeed;
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::Value;

use crate::service::Service;

pub const KEY: &str = "network_discovery";

pub const MANIFEST: Manifest = Manifest {
    id: "network_discovery",
    name: "Network discovery",
    version: "1.0.0",
    summary: "Finds switches and other SNMP devices in the ranges you set and adds them to the network map.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#network-discovery",
    uses: &[],
    route_prefixes: &["/api/admin/discovery"],
    renamed_from: "",
    section: "Network",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "network_discovery.view", label: "See what discovery found", group: "Network discovery", min_role: "operator" },
    Permission { id: "network_discovery.manage", label: "Change what is searched", group: "Network discovery", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "discovery",
    title: "Discovery",
    template: "network_discovery.html",
    icon: r#"<circle cx="7" cy="7" r="4.5"/><path d="m10.5 10.5 3 3M7 4.5V7l2 1"/>"#,
    permission: "",
    tab_of: "",
}];

#[derive(Default)]
pub struct NetworkDiscovery {
    service: OnceLock<Arc<Service>>,
}

impl NetworkDiscovery {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn service(&self) -> Option<&Arc<Service>> {
        self.service.get()
    }
}

impl Module for NetworkDiscovery {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "network_discovery", label: "Network discovery (SNMP)", media: false, exclusive: false }]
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

    fn public(&self, stored: &Value) -> Value {
        settings::public(stored)
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["network_discovery.js"]
    }

    fn network_map_adds(&self) -> &'static str {
        "SNMP devices and their LLDP neighbours."
    }

    fn routes(&self) -> Router {
        self.service.get().map_or_else(Router::new, |s| routes::router(Arc::clone(s)))
    }

    fn attach(&self, host: &Host) {
        let _ = self.service.set(Service::new(host.clone()));
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            commands::offer(&host, MANIFEST.id, "network_discovery.status", Command::get("Network discovery", "The devices discovery found on the network.", "network_discovery.view", "/api/admin/discovery"));
            if let Some(service) = self.service.get() {
                let feed = Arc::clone(service);
                host.provide(MANIFEST.id, "gear.network_discovery", Arc::new(GearFeed(Box::new(move || feed.gear()))));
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

    fn health(&self) -> Health {
        self.service.get().map_or_else(Health::idle, |s| s.health())
    }
}

use relay_core::commands::{self, Command};

//! Network discovery (`app/modules/network_discovery`, #709), two ways to see what is on the network.
//!
//! Find devices ([`scan`]): one press looks at the networks this computer is on, says what each device is, and adds the ones the
//! operator picks to the module that works with them. What the modules can recognise is their own business
//! ([`relay_core::finds`]); this one names none of them.
//!
//! The SNMP search ([`service`]): on a timer, or when asked, Relay sends an SNMP question to every address in the ranges the
//! operator set, asks those that answer for their ports' addresses and LLDP neighbours, and adds them to the network map with
//! when each was last seen.
//!
//! Both read only, stay inside private address ranges, and send nothing until the button is pressed or a range is set. Traffic
//! leaves by the `network_discovery` traffic class's network port.

pub mod ask;
pub mod finding;
pub mod found;
pub mod general;
pub mod makers;
pub mod routes;
pub mod scan;
pub mod scope;
pub mod service;
pub mod settings;

use std::sync::{Arc, OnceLock};

use axum::Router;
use relay_core::caps::GearFeed;
use relay_core::commands::{self, Command};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::Value;

use crate::scan::Finder;
use crate::service::Service;

pub const KEY: &str = "network_discovery";

pub const MANIFEST: Manifest = Manifest {
    id: "network_discovery",
    name: "Network discovery",
    version: "1.1.0",
    summary: "Finds the devices on your network, says what each one is, and adds the ones you pick to the module that works with them.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#network-discovery",
    uses: &[],
    route_prefixes: &["/api/admin/discovery"],
    renamed_from: "",
    section: "Network",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "network_discovery.view", label: "See what discovery found", group: "Network discovery", min_role: "operator" },
    Permission { id: "network_discovery.manage", label: "Find and add devices, and change what is searched", group: "Network discovery", min_role: "admin" },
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
    finder: OnceLock<Arc<Finder>>,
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
        &[relay_core::Traffic { id: "network_discovery", label: "Network discovery", media: false, exclusive: false }]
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
        &["network_discovery.js", "find_devices.js"]
    }

    fn signs(&self) -> &'static [relay_core::finds::Sign] {
        general::SIGNS
    }

    fn network_map_adds(&self) -> &'static str {
        "SNMP devices and their LLDP neighbours."
    }

    fn routes(&self) -> Router {
        match (self.service.get(), self.finder.get()) {
            (Some(s), Some(f)) => routes::router(Arc::clone(s)).merge(finding::router(Arc::clone(f))),
            _ => Router::new(),
        }
    }

    fn attach(&self, host: &Host) {
        let _ = self.service.set(Service::new(host.clone()));
        let _ = self.finder.set(Finder::new(host.clone()));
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
            if let Some(finder) = self.finder.get() {
                finder.stop().await;
            }
        })
    }

    fn health(&self) -> Health {
        self.service.get().map_or_else(Health::idle, |s| s.health())
    }
}

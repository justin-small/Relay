//! ProdMesh RTA (`app/modules/prodmesh_rta`, #149; ported in #684): connects to a remote ProdMesh analyser over a WebSocket and shows its sound level,
//! loudness and 31-band spectrum on boards and the status feed next to Relay's own meter. A module (#157): switched on and off at run time; while off it
//! contacts nothing and adds no route or page.
//!
//! Relay connects to an analyser someone already runs. Hosting the analyser inside Relay is not built: it needs ProdMesh's source and licence, which are
//! not in this repository. The connection leaves through the `prodmesh_rta` traffic class's network port (`client.rs`), the messages are read tolerantly
//! (`message.rs`), and the readings go to core's metering seam (`core.metering`, [`relay_core::caps::MeteringCap`]).

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "prodmesh_rta";

pub mod client;
pub mod message;
pub mod routes;
pub mod service;
pub mod settings;
pub mod web;

use std::sync::{Mutex, OnceLock, PoisonError};

use axum::Router;
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::Value;

use crate::client::Timing;
use crate::routes::Ctx;
use crate::service::Service;

pub const MANIFEST: Manifest = Manifest {
    id: "prodmesh_rta",
    name: "ProdMesh RTA",
    version: "1.0.0",
    summary: "Shows a remote ProdMesh analyser's level, loudness and 31-band spectrum next to Relay's own meter.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#sound-level",
    uses: &[],
    route_prefixes: &["/api/admin/prodmesh-rta"],
    renamed_from: "",
    section: "Sound",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "prodmesh_rta.view", label: "See the ProdMesh analyser's connection and readings", group: "ProdMesh RTA", min_role: "viewer" },
    Permission { id: "prodmesh_rta.manage", label: "Change the ProdMesh analyser's address", group: "ProdMesh RTA", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "prodmeshrta",
    title: "ProdMesh RTA",
    template: "prodmesh_rta.html",
    icon: r#"<path d="M2 13V9M5 13V5M8 13V7M11 13V3M14 13V8"/>"#,
    permission: "",
    tab_of: "",
}];

pub struct ProdMeshRta {
    ctx: OnceLock<Ctx>,
    timing: Mutex<Timing>,
}

impl Default for ProdMeshRta {
    fn default() -> Self {
        Self::new()
    }
}

impl ProdMeshRta {
    pub fn new() -> Self {
        Self { ctx: OnceLock::new(), timing: Mutex::new(Timing::default()) }
    }

    /// With shorter waits (a test makes the backoff and the silence limit milliseconds, not seconds).
    #[must_use]
    pub fn with_timing(self, timing: Timing) -> Self {
        *self.timing.lock().unwrap_or_else(PoisonError::into_inner) = timing;
        self
    }

    pub fn service(&self) -> Option<&std::sync::Arc<Service>> {
        self.ctx.get().map(|c| &c.service)
    }
}

impl Module for ProdMeshRta {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "prodmesh_rta", label: "ProdMesh RTA (WebSocket)", media: false, exclusive: false }]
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
        &["prodmesh_rta.js"]
    }

    fn routes(&self) -> Router {
        match self.ctx.get() {
            Some(c) => routes::router(c.clone()),
            None => Router::new(),
        }
    }

    fn attach(&self, host: &Host) {
        let timing = self.timing.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let _ = self.ctx.set(Ctx { host: host.clone(), service: Service::new(host.clone(), timing) });
    }

    /// Relay stopping, or a source an earlier run left: off the meters.
    fn detach(&self, host: &Host) {
        match self.ctx.get() {
            Some(c) => c.service.unregister(),
            None => Service::new(host.clone(), Timing::default()).unregister(),
        }
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            commands::offer(&host, MANIFEST.id, "prodmesh_rta.status", Command::get("ProdMesh analyser", "The analyser's connection and readings.", "prodmesh_rta.view", "/api/admin/prodmesh-rta"));
            if let Some(c) = self.ctx.get() {
                c.service.start();
            }
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            // Switched off: its source leaves the meters, and it offers nothing.
            if let Some(c) = self.ctx.get() {
                c.service.stop().await;
                c.service.unregister();
                c.host.withdraw_all(MANIFEST.id);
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
            let service = std::sync::Arc::clone(&c.service);
            tokio::spawn(async move { service.restart().await });
        }
    }

    fn health(&self) -> Health {
        self.ctx.get().map_or_else(Health::idle, |c| c.service.health())
    }
}

use relay_core::commands::{self, Command};

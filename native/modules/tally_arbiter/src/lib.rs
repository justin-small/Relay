//! Tally Arbiter (`app/modules/tally_arbiter`, #244; ported in #672): follows a Tally Arbiter server's tally, for every switcher Relay does not speak itself
//! (ATEM, OBS, vMix and others), and shows it on Relay's camera screens. A module (#157): switched on and off at run time; while off it contacts nothing and
//! adds no route or page.
//!
//! Relay joins the server as a listener client over Socket.IO (`proto.rs`, `listener.rs`) through the `tally_arbiter` traffic class's network port, and
//! publishes the cameras into core's shared tally (`core.tally`, [`relay_core::caps::TallyCap`]) while connected. For a Blackmagic ATEM the ATEM module needs
//! no extra server.

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "tally_arbiter";

pub mod finds;
pub mod listener;
pub mod proto;
pub mod routes;
pub mod service;
pub mod settings;
pub mod web;

use std::sync::{Mutex, OnceLock, PoisonError};

use axum::Router;
use relay_core::caps::{TallyCap, TALLY};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::Value;

use crate::listener::Timing;
use crate::routes::Ctx;
use crate::service::Service;

pub const MANIFEST: Manifest = Manifest {
    id: "tally_arbiter",
    name: "Tally Arbiter",
    version: "1.1.0",
    summary: "Shows the tally Tally Arbiter serves (ATEM, OBS, vMix and others) on Relay's camera screens.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#cameras-and-tally",
    uses: &[],
    route_prefixes: &["/api/admin/tally-arbiter"],
    renamed_from: "",
    section: "Crew",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "tally_arbiter.view", label: "See Tally Arbiter's connection and cameras", group: "Tally Arbiter", min_role: "viewer" },
    Permission { id: "tally_arbiter.manage", label: "Change Tally Arbiter's address", group: "Tally Arbiter", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "tallyarbiter",
    title: "Tally Arbiter",
    template: "tally_arbiter.html",
    icon: r#"<circle cx="8" cy="8" r="5"/><circle cx="8" cy="8" r="1.6"/>"#,
    permission: "",
    tab_of: "",
}];

pub struct TallyArbiter {
    ctx: OnceLock<Ctx>,
    timing: Mutex<Timing>,
}

impl Default for TallyArbiter {
    fn default() -> Self {
        Self::new()
    }
}

impl TallyArbiter {
    pub fn new() -> Self {
        Self { ctx: OnceLock::new(), timing: Mutex::new(Timing::default()) }
    }

    /// With shorter waits (a test makes the refresh and the backoff milliseconds, not seconds).
    #[must_use]
    pub fn with_timing(self, timing: Timing) -> Self {
        *self.timing.lock().unwrap_or_else(PoisonError::into_inner) = timing;
        self
    }

    pub fn service(&self) -> Option<&std::sync::Arc<Service>> {
        self.ctx.get().map(|c| &c.service)
    }
}

impl Module for TallyArbiter {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "tally_arbiter", label: "Tally Arbiter (WebSocket)", media: false, exclusive: false }]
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
        &["tally_arbiter.js"]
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
        let timing = self.timing.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let _ = self.ctx.set(Ctx { host: host.clone(), service: Service::new(host.clone(), timing) });
    }

    /// Switched off: nothing of this module's stays on the camera screens.
    fn detach(&self, host: &Host) {
        if let Some(t) = host.using::<TallyCap>(TALLY) {
            t.0.clear(service::SOURCE);
        }
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            commands::offer(&host, MANIFEST.id, "tally_arbiter.status", Command::get("Tally Arbiter", "Tally Arbiter's connection and which cameras are live.", "tally_arbiter.view", "/api/admin/tally-arbiter"));
            if let Some(c) = self.ctx.get() {
                c.service.start().await;
            }
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                c.service.stop().await;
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

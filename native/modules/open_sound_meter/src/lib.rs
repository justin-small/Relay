//! Open Sound Meter (`app/modules/open_sound_meter`, #149; ported in #675): hears the sound level an Open Sound Meter install broadcasts over UDP (multicast
//! or plain) and shows it on boards and the status feed next to Relay's own meter. A module (#157): switched on and off at run time; while off it listens
//! to nothing and adds no route or page.
//!
//! Open Sound Meter is a free measurement tool many churches already run on a laptop with a measurement mic. This module decides nothing itself:
//! calibration, weighting and the packet's shape are the sender's (`packet.rs` reads them tolerantly). It publishes through core's metering seam
//! (`core.metering`, [`relay_core::caps::MeteringCap`]) and listens through the `open_sound_meter` traffic class's network port.

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "open_sound_meter";

pub mod packet;
pub mod routes;
pub mod service;
pub mod settings;
pub mod web;

use std::sync::OnceLock;
use std::time::Duration;

use axum::Router;
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::Value;

use crate::routes::Ctx;
use crate::service::Service;

pub const MANIFEST: Manifest = Manifest {
    id: "open_sound_meter",
    name: "Open Sound Meter",
    version: "1.0.0",
    summary: "Shows the level Open Sound Meter measures in the room, next to Relay's own meter.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#sound-level",
    uses: &[],
    route_prefixes: &["/api/admin/open-sound-meter"],
    renamed_from: "",
    section: "Sound",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "open_sound_meter.view", label: "See what Open Sound Meter reports", group: "Open Sound Meter", min_role: "viewer" },
    Permission { id: "open_sound_meter.manage", label: "Change where Open Sound Meter is heard", group: "Open Sound Meter", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "opensoundmeter",
    title: "Open Sound Meter",
    template: "open_sound_meter.html",
    icon: r#"<path d="M2 11l2-5 2 8 2-10 2 9 2-4 2 3"/>"#,
    permission: "",
    tab_of: "",
}];

#[derive(Default)]
pub struct OpenSoundMeter {
    ctx: OnceLock<Ctx>,
    fresh: Option<Duration>,
}

impl OpenSoundMeter {
    pub fn new() -> Self {
        Self::default()
    }

    /// With readings that go out of date sooner (a test does not wait five seconds).
    #[must_use]
    pub fn with_fresh(self, fresh: Duration) -> Self {
        Self { fresh: Some(fresh), ..self }
    }

    pub fn service(&self) -> Option<&std::sync::Arc<Service>> {
        self.ctx.get().map(|c| &c.service)
    }
}

impl Module for OpenSoundMeter {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "open_sound_meter", label: "Open Sound Meter (UDP)", media: false, exclusive: false }]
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
        &["open_sound_meter.js"]
    }

    fn routes(&self) -> Router {
        match self.ctx.get() {
            Some(c) => routes::router(c.clone()),
            None => Router::new(),
        }
    }

    fn attach(&self, host: &Host) {
        let _ = self.ctx.set(Ctx { host: host.clone(), service: Service::new(host.clone(), self.fresh.unwrap_or(service::FRESH)) });
    }

    /// Relay stopping, or a source an earlier run left: off the meters.
    fn detach(&self, host: &Host) {
        match self.ctx.get() {
            Some(c) => c.service.unregister(),
            None => Service::new(host.clone(), service::FRESH).unregister(),
        }
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            commands::offer(&host, MANIFEST.id, "open_sound_meter.status", Command::get("Open Sound Meter", "What Open Sound Meter reports.", "open_sound_meter.view", "/api/admin/open-sound-meter"));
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

    /// Its port went away, came back or was re-chosen: listen again on where it goes now.
    fn network_changed(&self) {
        if let Some(c) = self.ctx.get() {
            c.service.restart();
        }
    }

    fn health(&self) -> Health {
        self.ctx.get().map_or_else(Health::idle, |c| c.service.health())
    }
}

use relay_core::commands::{self, Command};

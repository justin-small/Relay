//! Art-Net and sACN (#934): a console-agnostic view of the lighting network. It watches chosen universes (sources, loss, priority conflicts),
//! captures them as snapshots, and sends a snapshot, house lights or blackout when a person confirms it. A module (#157): switched on and off at run
//! time; off, it listens to nothing, sends nothing and adds no route or page. Everything goes through the `dmx` traffic class's network port.

// axum's `Response` is the error half of route helpers.

pub const KEY: &str = "dmx";

pub mod board;
pub mod finds;
pub mod monitor;
pub mod output;
pub mod packet;
pub mod routes;
pub mod service;
pub mod settings;
pub mod web;

use std::sync::{Arc, OnceLock};

use axum::Router;
use relay_core::caps::{BoardBuildings, BoardPress, BoardWidgets, Pressing, BOARD_BUILDINGS, BOARD_PRESS, BOARD_WIDGETS};
use relay_core::commands::{self, Command};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::{json, Value};

use crate::routes::Ctx;
use crate::service::Service;

pub const MANIFEST: Manifest = Manifest {
    id: "dmx",
    name: "Art-Net and sACN",
    version: "1.0.0",
    summary: "Watches the lighting network, and brings up house lights or blacks out even when the console cannot.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#art-net-and-sacn",
    uses: &[],
    route_prefixes: &["/api/admin/dmx"],
    renamed_from: "",
    section: "Show",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "dmx.view", label: "See what the lighting network is sending", group: "Art-Net and sACN", min_role: "viewer" },
    Permission { id: "dmx.control", label: "Capture snapshots and recall house lights or blackout", group: "Art-Net and sACN", min_role: "operator" },
    Permission { id: "dmx.manage", label: "Choose the universes and how looks are sent", group: "Art-Net and sACN", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "dmx",
    title: "DMX network",
    template: "dmx.html",
    icon: r#"<path d="M3 3v10M8 3v10M13 3v10M1.5 10h3M6.5 5h3M11.5 8h3"/>"#,
    permission: "",
    tab_of: "",
}];

#[derive(Default)]
pub struct Dmx {
    ctx: OnceLock<Ctx>,
}

impl Dmx {
    pub fn new() -> Self {
        Self::default()
    }

    /// The service, once attached.
    pub fn ctx(&self) -> Option<&Ctx> {
        self.ctx.get()
    }
}

impl Module for Dmx {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "dmx", label: "Lighting network (Art-Net and sACN)", media: false, exclusive: false }]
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
        &["dmx.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["dmx.css"]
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
        let _ = self.ctx.set(Ctx { host: host.clone(), service: Service::new(host.clone()) });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return Ok(()) };
            commands::offer(&host, MANIFEST.id, "dmx.status", Command::get("DMX network", "What the lighting network is sending.", "dmx.view", "/api/admin/dmx"));
            let (defs, data) = (Arc::clone(&c.service), Arc::clone(&c.service));
            host.provide(
                MANIFEST.id,
                &format!("{BOARD_WIDGETS}{}", MANIFEST.id),
                Arc::new(BoardWidgets { definitions: Box::new(move || board::widgets(&defs)), data: Box::new(move |items: &[Value]| board::data(&data, items)) }),
            );
            let placed = Arc::clone(&c.service);
            host.provide(
                MANIFEST.id,
                &format!("{BOARD_BUILDINGS}{}", MANIFEST.id),
                Arc::new(BoardBuildings(Box::new(move |item: &Value| {
                    let what = item["props"]["action"].as_str().filter(|a| !a.is_empty())?;
                    placed.buildings_of((what != "release").then_some(what))
                }))),
            );
            let pressed = c.clone();
            host.provide(
                MANIFEST.id,
                &format!("{BOARD_PRESS}{}", MANIFEST.id),
                Arc::new(BoardPress(Box::new(move |p: Pressing| {
                    let c = pressed.clone();
                    Box::pin(async move { board::press(&c, p).await })
                }))),
            );
            c.service.start();
            Ok(())
        })
    }

    /// Releases the universes: sACN receivers are told the streams ended, and nothing more is sent or heard.
    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                c.host.withdraw_all(MANIFEST.id);
                c.service.stop().await;
            }
        })
    }

    fn has_test(&self) -> bool {
        true
    }

    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return json!({"ok": false, "detail": "Not running."}) };
            let health = c.service.health();
            json!({"ok": health.state == relay_core::HealthState::Ok, "detail": health.detail})
        })
    }

    fn network_changed(&self) {
        if let Some(c) = self.ctx.get() {
            c.service.restart();
        }
    }

    fn health(&self) -> Health {
        self.ctx.get().map_or_else(Health::idle, |c| c.service.health())
    }
}

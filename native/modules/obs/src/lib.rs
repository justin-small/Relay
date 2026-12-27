//! OBS Studio (#250; ported from `app/modules/obs` in #668): scene, streaming and recording state, output statistics, scene switching (also through
//! studio mode, a tablet screen and slide tags), start and stop of the stream, recording and replay buffer, audio meters and mute, a preview on the admin
//! page, health alerts, tally, and closed captions into the stream (#140), over obs-websocket 5. A module (#157): switched on and off at run time; while off
//! it contacts OBS never and adds no route, page or stream entry.
//!
//! One held connection per OBS computer (a stream PC and a record PC, say) does all of it, and each publishes its own entry in the shared stream status
//! that the status view shows. Relay only ever talks out to the address the operator typed, through the `obs` traffic class's network port.

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "obs";

mod commands;
pub mod finds;
pub mod machine;
mod panel;
pub mod proto;
pub mod routes;
pub mod service;
pub mod settings;
pub mod trace;
pub mod web;

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use axum::Router;
use relay_core::caps::{ScreenPage, PANEL_PAGES, SCREEN_PAGE_PREFIX, TagAction, TagActionFn, STREAM_STARTED, STREAM_STOPPED, TAG_ACTION};
use relay_core::commands::{Arg, Command, Risk};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, HealthState, Host, Manifest, Module, Permission};
use serde_json::{json, Value};

use crate::machine::Timing;
use crate::routes::{Ctx, Guard};
use crate::service::Service;

pub const MANIFEST: Manifest = Manifest {
    id: "obs",
    name: "OBS Studio",
    version: "1.2.0",
    summary: "Shows whether OBS is streaming and recording and how healthy it is, switches scenes, and sends captions into the stream.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#obs-studio",
    uses: &[],
    route_prefixes: &["/api/admin/obs", "/obs"],
    renamed_from: "",
    section: "Show",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "obs.view", label: "See OBS's scene, outputs and preview", group: "OBS Studio", min_role: "viewer" },
    Permission { id: "obs.control", label: "Switch OBS scenes, start and stop the stream and recording, and mute audio", group: "OBS Studio", min_role: "operator" },
    Permission { id: "obs.manage", label: "Set up OBS computers, captions and scene screens", group: "OBS Studio", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "obs",
    title: "OBS Studio",
    template: "obs.html",
    icon: r#"<circle cx="8" cy="8" r="5.5"/><circle cx="8" cy="8" r="1.5"/>"#,
    permission: "",
    tab_of: "",
}];

pub struct Obs {
    ctx: OnceLock<Ctx>,
    timing: Mutex<Timing>,
}

impl Default for Obs {
    fn default() -> Self {
        Self::new()
    }
}

impl Obs {
    pub fn new() -> Self {
        Self { ctx: OnceLock::new(), timing: Mutex::new(Timing::default()) }
    }

    /// With shorter waits (a test makes the poll and the backoff milliseconds, not seconds).
    #[must_use]
    pub fn with_timing(self, timing: Timing) -> Self {
        *self.timing.lock().unwrap_or_else(PoisonError::into_inner) = timing;
        self
    }

    /// The service and the scene screen's limits, once attached.
    pub fn ctx(&self) -> Option<&Ctx> {
        self.ctx.get()
    }
}

/// What automation rules (#933) may do with OBS while it is on.
fn offer_automation(host: &Host, service: &Arc<Service>) {
    let names = Arc::clone(service);
    let scenes = move || {
        let mut all: Vec<String> = names.machines().iter().flat_map(|m| m.scenes()).collect();
        all.sort_unstable();
        all.dedup();
        all
    };
    relay_core::automation::offer_trigger(host, MANIFEST.id, "obs.scene", relay_core::automation::Trigger { label: "OBS switches to a scene", values: Box::new(scenes) });
    let service = Arc::clone(service);
    let run: Box<TagActionFn> = Box::new(move |value| {
        let service = Arc::clone(&service);
        Box::pin(async move {
            let name = value.unwrap_or_default();
            let name = name.trim();
            if name.is_empty() {
                return Err("Name the OBS scene.".to_owned());
            }
            service.switch_scene(name, "automation").await.map(|()| format!("OBS switched to {name}."))
        })
    });
    let scene = Command::call("Switch OBS to a scene", "Switch every connected OBS computer that has the scene to it.", "obs.control", Risk::Confirm, run).arg(Arg::text("scene", "Scene name"));
    relay_core::commands::offer(host, MANIFEST.id, "obs.scene", scene.reads("/api/admin/obs"));
    commands::offer(host);
}

impl Module for Obs {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "obs", label: "OBS Studio (obs-websocket)", media: false, exclusive: false }]
    }

    fn network_map_adds(&self) -> &'static str {
        "Marks the computers it controls as running OBS Studio."
    }

    fn defaults(&self) -> Value {
        settings::default_settings()
    }

    fn public(&self, s: &Value) -> Value {
        settings::public(s)
    }

    fn secret_settings(&self) -> &'static [&'static str] {
        &["passwords"]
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
        &["obs.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["obs.css"]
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
        let _ = self.ctx.set(Ctx { host: host.clone(), service: Service::new(host.clone(), timing), guard: Arc::new(Guard::default()) });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return Ok(()) };
            // A slide-note tag `obs=<scene>`: every connected computer that has the scene switches to it.
            let service = Arc::clone(&c.service);
            // `/screen?obs=...` goes on to this module's own screen page.
            host.provide(MANIFEST.id, &format!("{SCREEN_PAGE_PREFIX}obs"), Arc::new(ScreenPage("/obs/screen")));
            host.provide(
                MANIFEST.id,
                &format!("{TAG_ACTION}obs"),
                Arc::new(TagAction(Box::new(move |value: Option<String>| {
                    let service = Arc::clone(&service);
                    Box::pin(async move {
                        let name = value.unwrap_or_default();
                        let name = name.trim();
                        if name.is_empty() {
                            return Err("Name the scene after obs=, like [relay:obs=Message].".to_owned());
                        }
                        service.switch_scene(name, "a ProPresenter slide tag").await.map(|()| format!("OBS switched to {name}."))
                    })
                }))),
            );
            offer_automation(&host, &c.service);
            // Each computer's scenes as a page on the touch panels.
            host.provide(MANIFEST.id, &format!("{PANEL_PAGES}obs"), Arc::new(panel::pages(&c.service)));
            // The computers it controls, for the network map, and their scenes as video channels (`gear.obs`).
            let service = Arc::clone(&c.service);
            host.provide(
                MANIFEST.id,
                relay_core::caps::GEAR_OBS,
                Arc::new(relay_core::caps::GearFeed(Box::new(move || {
                    let machines = service.settings()["machines"].as_array().cloned().unwrap_or_default();
                    let devices: Vec<Value> = machines
                        .iter()
                        .filter_map(|m| {
                            let host = m["host"].as_str().filter(|h| !h.is_empty())?;
                            let mut d = relay_core::caps::map_address(host);
                            d["name"] = serde_json::json!(m["name"].as_str().unwrap_or(""));
                            d["kind"] = serde_json::json!("computer");
                            d["tags"] = serde_json::json!(["OBS Studio"]);
                            let live = service.machines().into_iter().find(|x| Some(x.id()) == m["id"].as_str());
                            d["offline"] = serde_json::json!(live.is_some_and(|x| !x.is_connected()));
                            Some(d)
                        })
                        .collect();
                    Some(serde_json::json!({ "devices": devices, "channels": service.channel_groups(), "ports": service.connector_groups() }))
                }))),
            );
            let service = Arc::clone(&c.service);
            let hops = Box::new(move || -> BoxFuture<'static, Vec<Value>> {
                let service = Arc::clone(&service);
                Box::pin(async move { service.hops().await })
            });
            host.provide(MANIFEST.id, &format!("{}{}", relay_core::caps::TRACE_PREFIX, MANIFEST.id), Arc::new(relay_core::caps::TraceSource { permission: "obs.view", hops }));
            // The event each computer is set to stream to, for a module that knows which one is expected (#1224).
            let service = Arc::clone(&c.service);
            let now = Box::new(move || service.machines().iter().map(|m| m.encoder()).collect());
            host.provide(MANIFEST.id, &format!("{}{}", relay_core::caps::ENCODERS, MANIFEST.id), Arc::new(relay_core::caps::EncoderFeed { permission: "obs.view", now }));
            // Relay's Start and Stop: each computer begins, and later ends, what it is set to begin with them.
            let service = Arc::clone(&c.service);
            host.listen(MANIFEST.id, STREAM_STARTED, Arc::new(move |_: &str| service.stream_started()));
            let service = Arc::clone(&c.service);
            host.listen(MANIFEST.id, STREAM_STOPPED, Arc::new(move |_: &str| service.stream_stopped()));
            c.service.start().await;
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                c.service.stop().await; // also clears each computer's stream status and tally
                c.host.withdraw_all(MANIFEST.id);
            }
        })
    }

    fn has_test(&self) -> bool {
        true
    }

    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return json!({"ok": false, "detail": "Not running."}) };
            routes::test_all(c).await
        })
    }

    fn network_changed(&self) {
        if let Some(c) = self.ctx.get() {
            let service = Arc::clone(&c.service);
            tokio::spawn(async move { service.reconnect().await });
        }
    }

    fn health(&self) -> Health {
        let Some(c) = self.ctx.get() else { return Health::idle() };
        let (level, detail) = c.service.health();
        Health::owned(
            match level {
                "error" => HealthState::Error,
                "warn" => HealthState::Warn,
                "ok" => HealthState::Ok,
                _ => HealthState::Idle,
            },
            detail,
        )
    }
}

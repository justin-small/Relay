//! Ableton Live: see what Live is doing (tempo, transport, the song's markers, scenes and mixer) and tell it to play,
//! stop, jump to a marker, fire a scene or open a Set. A module: switched on and off at run time; while off it asks nothing,
//! and adds no route, page or command.
//!
//! Live has no network API, so everything goes through a Relay Helper on the computer that runs it (capability `ableton`,
//! `docs/helper.md`); Relay opens no connection to Live. What Live offers and how it was proved: `docs/ableton-spike.md`.

pub mod routes;
pub mod section;
pub mod service;
pub mod settings;

use std::sync::{Arc, OnceLock};

use axum::Router;
use relay_core::commands::{self, Arg, Command, Risk};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::Value;

use crate::service::Service;

pub const KEY: &str = "ableton";

pub const MANIFEST: Manifest = Manifest {
    id: "ableton",
    name: "Ableton Live",
    version: "1.0.0",
    summary: "Shows Ableton Live's tempo, transport and song markers, and plays, stops, jumps to a marker or fires a scene.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#ableton-live",
    uses: &[],
    route_prefixes: &["/api/admin/ableton"],
    renamed_from: "",
    section: "Show",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "ableton.view", label: "See what Ableton Live is doing and its song markers", group: "Ableton Live", min_role: "viewer" },
    Permission { id: "ableton.control", label: "Play and stop Live, jump to a marker, fire a scene, change the mixer, open and quit Live", group: "Ableton Live", min_role: "operator" },
    Permission { id: "ableton.manage", label: "Change how Relay watches Live", group: "Ableton Live", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "ableton",
    title: "Ableton Live",
    template: "ableton.html",
    icon: r#"<path d="M3 3v10M6 3v10M9 3v10M12 3v10M2 6h12M2 10h12"/>"#,
    permission: "",
    tab_of: "",
}];

#[derive(Default)]
pub struct Ableton {
    service: OnceLock<Arc<Service>>,
}

impl Ableton {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn service(&self) -> Option<&Arc<Service>> {
        self.service.get()
    }
}

const CONTROL: &str = "ableton.control";
const ROUTE: &str = "/api/admin/ableton/control";

/// What Relay's command list may do with Live: each is the admin page's own route.
fn offer(host: &Host) {
    let on = |id: &str, command: Command| commands::offer(host, MANIFEST.id, id, command.reads("/api/admin/ableton"));
    on("ableton.status", Command::get("Ableton status", "Whether Live is open, its tempo, whether it is playing, and which part of the song it is in.", "ableton.view", "/api/admin/ableton"));
    let control = |label, about, op: &str| Command::post(label, about, CONTROL, Risk::Confirm, ROUTE).with("op", op);
    on("ableton.play", control("Play", "Start Ableton Live playing.", "play"));
    on("ableton.stop", control("Stop", "Stop Ableton Live.", "stop"));
    on("ableton.stop_all", control("Stop all clips", "Stop every clip in Live's Session view.", "stop_all"));
    on("ableton.tempo", control("Set the tempo", "Set Live's tempo in beats per minute.", "set_tempo").arg(Arg::number("bpm", "Beats per minute", 20.0, 999.0)));
    on("ableton.scene", control("Fire a scene", "Launch a scene, counting from 0 at the top.", "fire_scene").arg(Arg::integer("index", "The scene's number, 0 is the first", 0, 9999)));
    on("ableton.jump", control("Jump to a marker", "Move Live's playhead to a marker by its name, like Chorus or Bridge.", "jump_to_cue").arg(Arg::text("name", "The marker's name")));
    on("ableton.marker", control("Add a marker", "Add a named marker at a position in beats.", "add_cue").arg(Arg::text("name", "The marker's name")).arg(Arg::number("time", "Where, in beats from the start", 0.0, 1_000_000.0)));
}

impl Module for Ableton {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn defaults(&self) -> Value {
        settings::defaults()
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
        &["ableton.js"]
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
            offer(&host);
            if let Some(service) = self.service.get() {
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

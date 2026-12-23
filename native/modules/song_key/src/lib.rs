//! Song key out (#151): the moment a song goes live, send its key to the front-of-house rig, as OSC and as MIDI on a port of
//! this computer or over an rtpMIDI session. A module (#157): switched on and off at run time; while off it sends nothing.
//!
//! The key comes from the followed Planning Center plan (`plan.link`); ProPresenter's presentation names which of its songs is up
//! before LIVE moves. A wrong key is audible, so a key is sent once per song and one that cannot be read is not guessed.

pub const KEY: &str = "song_key";

mod commands;
pub mod key;
pub mod midiport;
pub mod routes;
pub mod rtp;
pub mod service;
pub mod settings;
pub mod wire;

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::Router;
use relay_core::caps::PRESENTATION_UP;
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::Value;

use crate::midiport::{Ports, System};
use crate::routes::Ctx;
use crate::rtp::Timing;
use crate::service::Service;

pub const MANIFEST: Manifest = Manifest {
    id: "song_key",
    name: "Song key out",
    version: "1.0.0",
    summary: "Sends the live song's key to the front-of-house rig as MIDI or OSC.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#song-key-out",
    uses: &["planning_center", "propresenter"],
    route_prefixes: &["/api/admin/song-key"],
    renamed_from: "",
    section: "Sound",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "song_key.view", label: "See which song keys were sent", group: "Song key out", min_role: "viewer" },
    Permission { id: "song_key.control", label: "Send a song key by hand", group: "Song key out", min_role: "operator" },
    Permission { id: "song_key.manage", label: "Change where song keys are sent", group: "Song key out", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "songkey",
    title: "Song key out",
    template: "song_key.html",
    icon: r#"<path d="M6 12V3l7-1v9"/><circle cx="4" cy="12" r="2"/><circle cx="11" cy="11" r="2"/>"#,
    permission: "",
    tab_of: "",
}];

pub struct SongKey {
    ctx: OnceLock<Ctx>,
    ports: Arc<dyn Ports>,
    poll: Option<Duration>,
    timing: Timing,
}

impl Default for SongKey {
    fn default() -> Self {
        Self { ctx: OnceLock::new(), ports: Arc::new(System), poll: None, timing: Timing::default() }
    }
}

impl SongKey {
    pub fn new() -> Self {
        Self::default()
    }

    /// Other MIDI ports and shorter waits, for tests.
    pub fn with(ports: Arc<dyn Ports>, poll: Duration, timing: Timing) -> Self {
        Self { ctx: OnceLock::new(), ports, poll: Some(poll), timing }
    }

    pub fn service(&self) -> Option<&Arc<Service>> {
        self.ctx.get().map(|c| &c.service)
    }
}

impl Module for SongKey {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "song_key", label: "Song key out (OSC and rtpMIDI)", media: false, exclusive: false }]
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
        &["song_key.js"]
    }

    fn routes(&self) -> Router {
        self.ctx.get().map_or_else(Router::new, |c| routes::router(c.clone()))
    }

    fn attach(&self, host: &Host) {
        let service = Service::new(host.clone(), Arc::clone(&self.ports), self.poll, self.timing);
        // Attached once; a second call keeps the first.
        drop(self.ctx.set(Ctx { host: host.clone(), service }));
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                c.service.start();
                commands::offer(&host);
                let service = Arc::clone(&c.service);
                // One worker reading the latest name, so two quick presentations cannot finish out of order. It ends when the listener is withdrawn.
                let (latest, mut names) = tokio::sync::watch::channel(String::new());
                tokio::spawn(async move {
                    while names.changed().await.is_ok() {
                        let name = names.borrow_and_update().clone();
                        service.presentation(&name).await;
                    }
                });
                host.listen(
                    MANIFEST.id,
                    PRESENTATION_UP,
                    Arc::new(move |name: &str| drop(latest.send(name.to_owned()))),
                );
            }
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                c.host.withdraw_all(MANIFEST.id);
                c.service.stop().await;
            }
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

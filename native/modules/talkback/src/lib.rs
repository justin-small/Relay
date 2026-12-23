//! Talkback (`app/modules/talkback`, #93; ported in #680): the crew's talkback mic, transcribed on a session of its own. A module (#157): switched on and off
//! at run time; while off it adds no route, page or session.
//!
//! A bus lane carries the mic; this module listens to it through core's transcription seam (`core.transcription`,
//! [`relay_core::caps::Transcription`]), keeps the text, and tells other modules about it (`talkback.lines`). It is separate from the caption feed: it starts and
//! stops on its own, fails on its own, and its text never reaches the transcription or translation feeds, a recording or an export. It is billed as a second
//! stream of audio seconds, shown next to the main feed's.
//!
//! There can be more than one Talkback lane (#842), for example production, audio and camera party lines. Each has its own audio input, session, transcript,
//! status and cost; they start, stop and fail on their own.

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "talkback";

pub mod access;
pub mod alerts;
mod commands;
pub mod cues;
pub mod feed;
pub mod follow;
pub mod heard;
pub mod member;
pub mod outward;
pub mod ring;
pub mod roster;
pub mod routes;
pub mod service;
pub mod settings;
pub mod speakers;
pub mod talk;
pub mod viewer;
pub mod voice;
pub mod web;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use axum::http::HeaderMap;
use axum::response::Response;
use axum::Router;
use relay_core::caps::{PanelTalk, PANEL_TALK};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, CrewTab, Health, Host, Manifest, Module, Permission};
use serde_json::Value;

use crate::routes::Ctx;
use crate::service::Service;

pub const MANIFEST: Manifest = Manifest {
    id: "talkback",
    name: "Talkback",
    version: "1.0.0",
    summary: "Transcribes the crew's talkback mic on a session of its own, apart from the caption feed.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#talkback",
    uses: &[],
    route_prefixes: &["/api/admin/talkback", "/talkback"],
    renamed_from: "",
    section: "Sound",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: member::PERMISSION, label: "Read the talkback lanes they are a member of", group: "Talkback", min_role: "member" },
    Permission { id: "talkback.view", label: "See the talkback text and what it costs", group: "Talkback", min_role: "operator" },
    Permission { id: "talkback.control", label: "Start, stop and restart talkback transcription", group: "Talkback", min_role: "operator" },
    Permission { id: "talkback.manage", label: "Choose the talkback lanes, backends, members, guest PINs and keyword alerts", group: "Talkback", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "talkback",
    title: "Talkback",
    template: "talkback.html",
    icon: r#"<path d="M3 3h10v7H8l-3 3v-3H3z"/>"#,
    permission: "",
    tab_of: "",
}];

const TABS: &[CrewTab] = &[CrewTab { id: "talkback", title: "Talkback", template: "crew.html", permission: member::PERMISSION }];

#[derive(Default)]
pub struct Talkback {
    ctx: OnceLock<Ctx>,
    /// Where the saved names, voice prints and voice model are; the server's data folder unless a test says otherwise.
    folder: Option<std::path::PathBuf>,
}

impl Talkback {
    pub fn new() -> Self {
        Self::default()
    }

    /// Talkback that keeps its names, voice prints and voice model in `folder`.
    pub fn in_folder(folder: &std::path::Path) -> Self {
        Self { ctx: OnceLock::new(), folder: Some(folder.to_path_buf()) }
    }

    pub fn service(&self) -> Option<&std::sync::Arc<Service>> {
        self.ctx.get().map(|c| &c.service)
    }
}

impl Module for Talkback {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn defaults(&self) -> Value {
        settings::defaults()
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn secret_settings(&self) -> &'static [&'static str] {
        // `pin_hash` is the one PIN of before #843, still opened so it can move to the lanes.
        &["lane_pins", "pin_hash"]
    }

    fn clean(&self, raw: &Value) -> Value {
        settings::clean_settings(raw)
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["talkback.js"]
    }

    fn crew_tabs(&self) -> &'static [CrewTab] {
        TABS
    }

    fn crew_scripts(&self) -> &'static [&'static str] {
        &["viewer.js"]
    }

    fn crew_styles(&self) -> &'static [&'static str] {
        &["viewer.css"]
    }

    /// Members read over HTTPS only: never on the plain-HTTP viewer port.
    fn panel_prefixes(&self) -> &'static [&'static str] {
        &["/talkback/member"]
    }

    fn routes(&self) -> Router {
        match self.ctx.get() {
            Some(c) => routes::router(c.clone()).merge(viewer::router(c.clone())).merge(member::router(c.clone())).merge(talk::router(c.clone())),
            None => Router::new(),
        }
    }

    fn streams(&self) -> &'static [&'static str] {
        &[feed::STREAM]
    }

    /// `/stream?stream=talkback[&lane=<id>]`: the lane's lines and who said them, for a reader who gave the PIN (#97).
    fn stream(&self, name: &str, query: &BTreeMap<String, String>, headers: &HeaderMap) -> Option<Response> {
        let c = self.ctx.get()?;
        (name == feed::STREAM).then(|| feed::stream(&c.service, query, headers))
    }

    /// What a later screen needs to show the text: the newest lines, and a way to hear each new one.
    fn attach(&self, host: &Host) {
        let service = match &self.folder {
            Some(dir) => Service::in_folder(host.clone(), dir),
            None => Service::new(host.clone()),
        };
        let _ = self.ctx.set(Ctx { host: host.clone(), service });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, _host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                c.service.provide();
                c.service.bind();
                // Lanes that follow the schedule start and stop with its services (#841).
                c.service.follow(std::sync::Arc::new(follow::wall));
                commands::offer(&c.host);
                // What a panel may talk into (#827).
                let service = std::sync::Arc::downgrade(&c.service);
                let lanes = PanelTalk(Box::new(move || {
                    let lanes = service.upgrade().map_or_else(Vec::new, |s| s.entries());
                    Value::Array(lanes.iter().map(|l| serde_json::json!({"lane": l.id, "name": l.name})).collect())
                }));
                c.host.provide(commands::OWNER, PANEL_TALK, std::sync::Arc::new(lanes));
            }
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                c.host.withdraw_all(commands::OWNER);
                c.service.shutdown().await;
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

    fn health(&self) -> Health {
        self.ctx.get().map_or_else(Health::idle, |c| c.service.health())
    }
}

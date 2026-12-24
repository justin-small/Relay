//! Spotify and Apple Music (#1135): see what is playing and play, pause, skip, set the volume and start a playlist, on the
//! computer that plays the music. Relay reaches the apps through the Relay Helper's `music` capability there, so this module
//! talks to nothing itself: no account, web API or socket. Off, it adds no route or page.

mod commands;
mod panel;
mod players;
mod routes;

use std::sync::{Arc, OnceLock};

use axum::Router;
use relay_core::caps::PANEL_PAGES;
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Host, Manifest, Module, Permission};
use serde_json::Value;

pub const MANIFEST: Manifest = Manifest {
    id: "music",
    name: "Spotify and Apple Music",
    version: "1.0.0",
    summary: "Plays, pauses, skips and starts playlists in Spotify or Apple Music on a Mac running the Relay Helper.",
    settings_key: "music",
    guide: "https://github.com/justin-small/relay#spotify-and-apple-music",
    uses: &[],
    route_prefixes: &["/api/admin/music"],
    renamed_from: "",
    section: "Sound",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "music.view", label: "See what Spotify and Apple Music are playing", group: "Music players", min_role: "viewer" },
    Permission { id: "music.control", label: "Play, pause, skip, set the volume and start playlists in Spotify and Apple Music", group: "Music players", min_role: "operator" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "music",
    title: "Music players",
    template: "music.html",
    icon: r#"<path d="M6 12V3.5l7-1.5v8.5"/><circle cx="4.5" cy="12" r="1.8"/><circle cx="11.5" cy="10.5" r="1.8"/>"#,
    permission: "",
    tab_of: "",
}];

#[derive(Default)]
pub struct Music {
    players: OnceLock<Arc<players::Players>>,
}

impl Music {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl Module for Music {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["music.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["music.css"]
    }

    fn routes(&self) -> Router {
        self.players.get().map_or_else(Router::new, |p| routes::router(Arc::clone(p)))
    }

    fn attach(&self, host: &Host) {
        let _ = self.players.set(Arc::new(players::Players::new(host.clone())));
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            commands::offer(&host);
            if let Some(p) = self.players.get() {
                host.provide(MANIFEST.id, &format!("{PANEL_PAGES}{}", MANIFEST.id), Arc::new(panel::pages(p)));
            }
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(p) = self.players.get() {
                p.host.withdraw_all(MANIFEST.id);
            }
        })
    }
}

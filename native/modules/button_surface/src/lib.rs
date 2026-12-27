//! Panel buttons (#223): the operator's buttons on a caption panel. A press goes to Relay, and Relay presses a Bitfocus
//! Companion button (its HTTP remote control) or POSTs a webhook. A module (#157): switched on and off at run time; while
//! off it offers no buttons and adds no route or page.
//!
//! Core draws nothing of its own: the module offers `panel.buttons` ([`relay_core::caps::PanelButtons`]), core's
//! `buttons` feed sends that to the panels, and the press comes back to this module's route. Everything sent leaves
//! through the `button_surface` traffic class's network port (`Host::net()`).

pub const KEY: &str = "button_surface";

mod commands;
pub mod finds;
pub mod http;
pub mod press;
pub mod routes;
pub mod settings;

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::Router;
use relay_core::caps::{PanelButtons, OFFERED_CHANGED, PANEL_BUTTONS};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, HealthState, Host, Manifest, Module, Permission};
use serde_json::{json, Value};

use crate::press::Presser;
use crate::routes::Ctx;

pub const MANIFEST: Manifest = Manifest {
    id: "button_surface",
    name: "Panel buttons",
    version: "1.0.0",
    summary: "Puts your own buttons on a caption panel. Each one presses a Bitfocus Companion button or calls a webhook.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#panel-buttons",
    uses: &[],
    route_prefixes: &["/api/admin/button-surface", "/api/panels"],
    renamed_from: "",
    section: "Show",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "button_surface.view", label: "See the panel buttons and where they go", group: "Panel buttons", min_role: "viewer" },
    Permission { id: "button_surface.manage", label: "Change the panel buttons, and press one from the admin page", group: "Panel buttons", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "buttonsurface",
    title: "Panel buttons",
    template: "admin.html",
    icon: r#"<rect x="2" y="2" width="5" height="5" rx="1"/><rect x="9" y="2" width="5" height="5" rx="1"/><rect x="2" y="9" width="5" height="5" rx="1"/><rect x="9" y="9" width="5" height="5" rx="1"/>"#,
    permission: "",
    tab_of: "",
}];

pub struct ButtonSurface {
    ctx: OnceLock<Ctx>,
    timeout: Duration,
}

impl Default for ButtonSurface {
    fn default() -> Self {
        Self::new()
    }
}

impl ButtonSurface {
    pub fn new() -> Self {
        Self { ctx: OnceLock::new(), timeout: http::TIMEOUT }
    }

    /// With another wait for a press (a test's dead address).
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

impl Module for ButtonSurface {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "button_surface", label: "Companion and webhook button presses", media: false, exclusive: false }]
    }

    fn defaults(&self) -> Value {
        settings::defaults()
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn clean(&self, raw: &Value) -> Value {
        settings::clean_stored(raw)
    }

    /// The addresses can carry a token, so the general settings answer has the buttons' names only.
    fn public(&self, settings: &Value) -> Value {
        json!({"buttons": settings::offered(settings)})
    }

    fn configured(&self, settings: &Value) -> bool {
        !settings::offered(settings).is_empty()
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["buttonsurface.js"]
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
        let _ = self.ctx.set(Ctx { host: host.clone(), presser: Presser::new(host.clone(), self.timeout) });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                let presser = Arc::clone(&c.presser);
                host.provide(MANIFEST.id, PANEL_BUTTONS, Arc::new(PanelButtons(Box::new(move || settings::offered(&presser.settings())))));
                host.announce(OFFERED_CHANGED, "");
                commands::offer(&host);
            }
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                c.host.withdraw_all(MANIFEST.id);
                c.host.announce(OFFERED_CHANGED, "");
            }
        })
    }

    fn health(&self) -> Health {
        let Some(c) = self.ctx.get() else { return Health::idle() };
        if settings::offered(&c.presser.settings()).is_empty() {
            return Health::idle();
        }
        match c.presser.last_error() {
            "" => Health::new(HealthState::Ok, ""),
            error => Health::new(HealthState::Warn, error),
        }
    }
}

//! Alert events out (`app/modules/alert_events`, #219; ported in #682): tell other products when an alert or stage message is sent or an alert is
//! acknowledged. A webhook (POST JSON), OSC over UDP, and a state read for Bitfocus Companion's variables and feedbacks. A module (#157): switched on and
//! off at run time; while off it listens to nothing, holds no task and adds no route or page.
//!
//! Core's alerts only keep a list of listeners (`core.alert_events`, [`relay_core::caps::AlertEvents`]); this module adds one when it starts and removes it
//! when it stops. Everything it sends leaves through the `alert_events` traffic class's network port (`Host::net()`).

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "alert_events";

pub mod events;
pub mod http;
pub mod routes;
pub mod service;
pub mod web;

use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use axum::Router;
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::{json, Value};

use crate::routes::Ctx;
use crate::service::Service;

pub const MANIFEST: Manifest = Manifest {
    id: "alert_events",
    name: "Alert events out",
    version: "1.1.0",
    summary: "Sends a webhook or an OSC message when an alert or stage message is sent or an alert is acknowledged, and shows alert state to Bitfocus Companion.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#alert-events-out",
    uses: &[],
    route_prefixes: &["/api/admin/alert-events"],
    renamed_from: "",
    section: "Crew",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "alert_events.view", label: "See where alert events are sent and the alert state for Companion", group: "Alert events", min_role: "viewer" },
    Permission { id: "alert_events.manage", label: "Change where alert events are sent, and send a test", group: "Alert events", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "alertevents",
    title: "Alert events",
    template: "admin.html",
    icon: r#"<path d="M2 8h3l2-5 2 10 2-5h3"/>"#,
    permission: "",
    tab_of: "",
}];

pub struct AlertEvents {
    ctx: OnceLock<Ctx>,
    timeout: Mutex<Duration>,
}

impl Default for AlertEvents {
    fn default() -> Self {
        Self::new()
    }
}

impl AlertEvents {
    pub fn new() -> Self {
        Self { ctx: OnceLock::new(), timeout: Mutex::new(http::TIMEOUT) }
    }

    /// With another wait for a send (a test's dead address).
    #[must_use]
    pub fn with_timeout(self, timeout: Duration) -> Self {
        *self.timeout.lock().unwrap_or_else(PoisonError::into_inner) = timeout;
        self
    }

    pub fn service(&self) -> Option<&Arc<Service>> {
        self.ctx.get().map(|c| &c.service)
    }
}

impl Module for AlertEvents {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "alert_events", label: "Alert webhooks and OSC messages", media: false, exclusive: false }]
    }

    fn defaults(&self) -> Value {
        events::defaults()
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn clean(&self, raw: &Value) -> Value {
        events::clean_stored(raw)
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["alertevents.js"]
    }

    fn routes(&self) -> Router {
        match self.ctx.get() {
            Some(c) => routes::router(c.clone()),
            None => Router::new(),
        }
    }

    fn attach(&self, host: &Host) {
        let timeout = *self.timeout.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = self.ctx.set(Ctx { host: host.clone(), service: Service::new(host.clone(), timeout) });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            commands::offer(&host, MANIFEST.id, "alert_events.status", Command::get("Alert events", "Where alerts are also sent, and whether it got there.", "alert_events.view", "/api/admin/alert-events/state"));
            if let Some(c) = self.ctx.get() {
                c.service.start();
            }
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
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
            let errors = c.service.deliver(&c.service.settings(), &events::test_event()).await;
            json!({"ok": errors.is_empty(), "detail": errors.first().copied().unwrap_or("A test event was sent.")})
        })
    }

    fn health(&self) -> Health {
        self.ctx.get().map_or_else(Health::idle, |c| c.service.health())
    }
}

use relay_core::commands::{self, Command};

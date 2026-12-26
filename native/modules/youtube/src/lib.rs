//! YouTube (`app/modules/youtube`, #252, #411; ported in #673): whether the church's channel is live, since when and how many are watching, in the shared
//! stream status the status view shows; its live streams scheduled ahead of time (weekly rules and Planning Center plans, bound to a stream key); and each
//! stream's link written into the Planning Center Publishing episodes the operator linked. Relay signs in to the channel with the Connect button (through
//! relay-cloud, or a device code with the church's own Google app). A module (#157): switched on and off at run time; while off it asks Google nothing,
//! holds no task and adds no route, page or name.
//!
//! Every call to Google and relay-cloud leaves through the `youtube` traffic class's network port (`Host::net()`).

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "youtube";

pub mod account;
mod commands;
pub mod expected;
pub mod http;
pub mod routes;
pub mod schedule;
pub mod service;
pub mod settings;
pub mod web;

use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use axum::Router;
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, HealthState, Host, Manifest, Module, Permission};
use serde_json::{json, Value};

use crate::account::{Account, Client, Endpoints};
use crate::routes::Ctx;
use crate::schedule::Planner;
use crate::service::{Service, Waits, CLOUD_SCOPE, DEVICE_SCOPE};

/// Seconds since 1970, with the fraction.
pub fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

pub const MANIFEST: Manifest = Manifest {
    id: "youtube",
    name: "YouTube",
    version: "1.2.0",
    summary: "Shows whether the church's YouTube channel is live and how many are watching, schedules its live streams ahead of time, and puts each stream's link in Planning Center Publishing.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#youtube",
    uses: &["planning_center"],
    route_prefixes: &["/api/admin/youtube"],
    renamed_from: "",
    section: "Show",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "youtube.view", label: "See whether YouTube is live and how many are watching", group: "YouTube", min_role: "viewer" },
    Permission { id: "youtube.publish", label: "Send the live stream's link to Planning Center now", group: "YouTube", min_role: "operator" },
    Permission { id: "youtube.manage", label: "Connect the YouTube channel, schedule its live streams and link them to Planning Center", group: "YouTube", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "youtube",
    title: "YouTube",
    template: "youtube.html",
    icon: r#"<rect x="1.5" y="3.5" width="13" height="9" rx="2.5"/><path d="M6.5 6v4l3.5-2z"/>"#,
    permission: "",
    tab_of: "",
}];

/// What a test turns down or points elsewhere: where Google and relay-cloud are, the request timeout, and how often the planner looks.
#[derive(Clone, Debug)]
pub struct Tuning {
    pub ends: Endpoints,
    pub timeout: Duration,
    pub planner_every_s: f64,
    pub waits: Waits,
}

impl Default for Tuning {
    fn default() -> Self {
        Self { ends: Endpoints::default(), timeout: crate::http::TIMEOUT, planner_every_s: schedule::EVERY_S, waits: Waits::default() }
    }
}

pub struct YouTube {
    ctx: OnceLock<Ctx>,
    tuning: Mutex<Tuning>,
}

impl Default for YouTube {
    fn default() -> Self {
        Self::new()
    }
}

impl YouTube {
    pub fn new() -> Self {
        Self { ctx: OnceLock::new(), tuning: Mutex::new(Tuning::default()) }
    }

    /// With other addresses and waits (a test's fake Google).
    #[must_use]
    pub fn with_tuning(self, tuning: Tuning) -> Self {
        *self.tuning.lock().unwrap_or_else(PoisonError::into_inner) = tuning;
        self
    }

    pub fn service(&self) -> Option<&Arc<Service>> {
        self.ctx.get().map(|c| &c.service)
    }

    pub fn planner(&self) -> Option<&Arc<Planner>> {
        self.ctx.get().map(|c| &c.planner)
    }
}

impl Module for YouTube {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "youtube", label: "YouTube (Google sign-in, live status and scheduling)", media: false, exclusive: false }]
    }

    fn defaults(&self) -> Value {
        settings::defaults()
    }

    fn public(&self, s: &Value) -> Value {
        settings::public(s)
    }

    fn secret_settings(&self) -> &'static [&'static str] {
        &["account", "client_secret"]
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
        &["youtube.js", "ytschedule.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["youtube.css", "ytschedule.css"]
    }

    fn routes(&self) -> Router {
        match self.ctx.get() {
            Some(c) => routes::router(c.clone()),
            None => Router::new(),
        }
    }

    fn attach(&self, host: &Host) {
        let tuning = self.tuning.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let provider = account::provider(&tuning.ends, tuning.timeout);
        let http = http::Http::new(host.net().clone(), tuning.ends.plain, tuning.timeout);
        // The church's own Google app, when it set one ("TVs and Limited Input devices" client, device sign-in). Otherwise empty: Relay's own app, through
        // relay-cloud (docs/reference/oauth-apps.md).
        let (h1, h2) = (host.clone(), host.clone());
        let account = Account::new(
            host.clone(),
            provider,
            Box::new(move || {
                let s = settings::clean_settings(&h1.settings(KEY).unwrap_or_default());
                Client { id: s["client_id"].as_str().unwrap_or("").to_owned(), secret: s["client_secret"].as_str().unwrap_or("").to_owned() }
            }),
            Box::new(move || {
                let s = settings::clean_settings(&h2.settings(KEY).unwrap_or_default());
                vec![if s["client_id"].as_str().is_some_and(|i| !i.is_empty()) { DEVICE_SCOPE } else { CLOUD_SCOPE }.to_owned()]
            }),
        );
        let service = Service::new(host.clone(), Arc::clone(&account), http, tuning.ends.api, tuning.waits);
        let planner = Planner::new(host.clone(), Arc::clone(&service), tuning.planner_every_s, tuning.waits.retry_s);
        let (s, p) = (Arc::clone(&service), Arc::clone(&planner));
        account.set_on_change(Some(Arc::new(move || {
            s.clear_wait();
            s.poke();
            p.poke();
        })));
        let _ = self.ctx.set(Ctx { host: host.clone(), service, planner });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, _host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                c.service.start();
                c.planner.start();
                commands::offer(&c.host);
            }
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                c.host.withdraw_all(commands::OWNER);
                c.planner.stop().await;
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
            if !c.service.account.connected() {
                return json!({"ok": false, "detail": "Not connected. Press Connect on the YouTube page."});
            }
            c.service.check().await;
            let (level, detail) = c.service.health();
            json!({"ok": level == "ok" || level == "idle", "detail": detail})
        })
    }

    fn health(&self) -> Health {
        let Some(c) = self.ctx.get() else { return Health::idle() };
        let (mut level, mut detail) = c.service.health();
        // Scheduling and links fail on their own: their first problem is a warning here too (#1063).
        if level != "warn" && c.service.account.connected() {
            if let Some(problem) = c.planner.problem() {
                (level, detail) = ("warn", problem);
            }
        }
        Health::owned(
            match level {
                "ok" => HealthState::Ok,
                "warn" => HealthState::Warn,
                "error" => HealthState::Error,
                _ => HealthState::Idle,
            },
            detail,
        )
    }
}

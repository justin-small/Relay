//! UniFi (#358, #356; ported from `app/modules/unifi` in #678): reads the church's UniFi Network console, read-only, with an API key (and a local user for the
//! live event stream). Internet health with 30 days of history, the gear's ports, PoE and firmware, Wi-Fi quality, NDI and Dante traffic from the console's
//! flows, its change log, and who is on the network (joins, roams, leaves), which the crew page uses to check people in. A module (#157): switched on and off
//! at run time; while off it reads nothing, holds no connection and adds no route, page or name.
//!
//! Every connection leaves through the `unifi` traffic class's network port (`Host::net()`): the console's HTTPS API, its event stream, and Relay's own
//! probes of the gateway and an outside address. It only ever sends GETs, plus the console's report and log queries (POSTs that change nothing) and the local
//! user's sign-in.

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "unifi";

pub mod controller;
pub mod finds;
pub mod history;
pub mod presence;
pub mod readings;
pub mod routes;
pub mod service;
pub mod settings;
pub mod web;

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use axum::Router;
use relay_core::caps::{GearFeed, Presence as PresenceTrait, PresenceCap, GEAR_UNIFI, PRESENCE};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, HealthState, Host, Manifest, Module, Permission};
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::routes::Ctx;
use crate::service::{Service, Tuning};

pub const MANIFEST: Manifest = Manifest {
    id: "unifi",
    name: "UniFi",
    version: "1.2.0",
    summary: "Reads the church's UniFi network, read-only: internet health, switch ports and PoE, Wi-Fi, NDI and Dante traffic, firmware, the console's change log, and who is on the network.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#unifi",
    uses: &[],
    route_prefixes: &["/api/admin/unifi"],
    renamed_from: "",
    section: "Building",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "unifi.view", label: "See who is on the church network and when they joined", group: "UniFi", min_role: "viewer" },
    Permission { id: "unifi.manage", label: "Connect Relay to the UniFi controller and trust its certificate", group: "UniFi", min_role: "admin" },
];

/// Tabs of the core Network page, after its own (Racks, Map, Ports and notes, This computer, Find and add).
const PAGES: &[AdminPage] = &[
    AdminPage { id: "unifi", title: "Internet", template: "unifi_internet.html", icon: "", permission: "", tab_of: "network" },
    AdminPage { id: "unifi_wifi", title: "Wi-Fi and who's on", template: "unifi_wifi.html", icon: "", permission: "", tab_of: "network" },
    AdminPage { id: "unifi_av", title: "NDI and Dante", template: "unifi_av.html", icon: "", permission: "", tab_of: "network" },
    AdminPage { id: "unifi_console", title: "UniFi console", template: "unifi_console.html", icon: "", permission: "", tab_of: "network" },
];

pub struct UniFi {
    ctx: OnceLock<Ctx>,
    tuning: Mutex<Tuning>,
}

impl Default for UniFi {
    fn default() -> Self {
        Self::new()
    }
}

impl UniFi {
    pub fn new() -> Self {
        Self { ctx: OnceLock::new(), tuning: Mutex::new(Tuning::default()) }
    }

    /// With other waits (a test turns the stream's waits and the request timeout down).
    #[must_use]
    pub fn with_tuning(self, tuning: Tuning) -> Self {
        *self.tuning.lock().unwrap_or_else(PoisonError::into_inner) = tuning;
        self
    }

    /// The service, once attached.
    pub fn service(&self) -> Option<&Arc<Service>> {
        self.ctx.get().map(|c| &c.service)
    }
}

/// Who is on the network, for the crew page's Wi-Fi check-in.
struct Who(Arc<Service>);

impl PresenceTrait for Who {
    fn online(&self) -> Vec<Value> {
        self.0.online()
    }

    fn by_ip(&self, ip: &str) -> Option<Value> {
        self.0.by_ip(ip)
    }
}

impl Module for UniFi {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "unifi", label: "UniFi controller", media: false, exclusive: false }]
    }

    fn network_map_adds(&self) -> &'static str {
        "Switches, access points and the gateway, which port each device is on, link speed, PoE and errors, and which devices carry NDI or Dante by the console's traffic flows."
    }

    fn defaults(&self) -> Value {
        json!({"host": "", "port": 443, "site": "default", "api_key": "", "fingerprint": "", "username": "", "password": "", "probe_target": "1.1.1.1", "poll_s": 30, "away_s": 300})
    }

    fn public(&self, s: &Value) -> Value {
        settings::public(s)
    }

    fn secret_settings(&self) -> &'static [&'static str] {
        &["api_key", "password"]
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
        &["unifi.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["unifi.css"]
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
        let tuning = self.tuning.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let _ = self.ctx.set(Ctx { host: host.clone(), service: Service::new(host.clone(), tuning) });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return Ok(()) };
            commands::offer(&host, MANIFEST.id, "unifi.status", Command::get("Church network", "Who and what is on the UniFi network, and the internet's state.", "unifi.view", "/api/admin/unifi"));
            // The internet history lives in relay.db. Without it it is not kept, and the rest still works.
            match host.using::<SqlitePool>(relay_core::screens::DB) {
                Some(pool) => if let Ok(()) = history::migrate(&pool).await { c.service.use_database(Some((*pool).clone())) } else {
                    tracing::warn!("unifi: its table could not be made, so the internet history is not kept");
                    c.service.use_database(None);
                },
                None => c.service.use_database(None),
            }
            // What the module offers the rest of Relay while it is on: who is on the network (the crew's Wi-Fi check-in) and its gear for the network map.
            host.provide(MANIFEST.id, PRESENCE, Arc::new(PresenceCap(Arc::new(Who(Arc::clone(&c.service))))));
            let feed = Arc::clone(&c.service);
            host.provide(MANIFEST.id, GEAR_UNIFI, Arc::new(GearFeed(Box::new(move || feed.readable().then(|| json!({"devices": feed.map_devices()}))))));
            c.service.start();
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                c.service.stop().await;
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
            c.service.check().await;
            let (level, detail) = c.service.health();
            // The test is of the connection: a warning about a device does not fail it.
            json!({"ok": matches!(level, "ok" | "warn") && c.service.readable(), "detail": detail})
        })
    }

    fn network_changed(&self) {
        if let Some(c) = self.ctx.get() {
            c.service.poke();
        }
    }

    fn pills(&self) -> Vec<Value> {
        self.ctx.get().map_or_default(|c| c.service.pill())
    }

    fn health(&self) -> Health {
        let Some(c) = self.ctx.get() else { return Health::idle() };
        let (level, detail) = c.service.health();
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

use relay_core::commands::{self, Command};

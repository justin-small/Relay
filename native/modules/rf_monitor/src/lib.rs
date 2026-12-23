//! RF monitor (`app/modules/rf_monitor`, #360): watches the wireless mics' frequencies with an RTL-SDR plugged into this
//! computer, or into a Raspberry Pi over `rtl_tcp`. It says how strong each mic's carrier is, raises an alert when one
//! drops out or an unknown carrier appears, sweeps a band to show the spectrum and suggest clean frequencies, and keeps a
//! baseline of each room. It measures level and presence only: nothing is demodulated, so it cannot hear a transmission.
//!
//! The radio and the maths are `relay-rf` (pure Rust: `rtl-sdr-rs` over `nusb`, `rustfft`); this crate is the module
//! around it. An SDR sees about 2.4 MHz at a time, so mics spread over a wider band are read by hopping, and a mic can be
//! missed for a moment; a sweep takes the SDR over for about ten seconds, during which the meters wait.

pub mod crosscheck;
pub mod reader;
pub mod routes;
pub mod service;
pub mod settings;
pub mod store;
pub mod watch;
pub mod widgets;

use std::sync::{Arc, OnceLock};

use axum::Router;
use relay_core::caps::{BoardWidgets, GearFeed, BOARD_WIDGETS};
use relay_core::commands::{self, Command};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::Value;

use crate::service::{Service, TRAFFIC};

pub const KEY: &str = "rf_monitor";

pub const MANIFEST: Manifest = Manifest {
    id: "rf_monitor",
    name: "RF monitor",
    version: "1.0.0",
    summary: "Watches the wireless mic frequencies with an RTL-SDR and alerts when one drops out.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#rf-monitor",
    uses: &["crew", "wireless_mics"],
    route_prefixes: &["/api/admin/rf-monitor"],
    renamed_from: "",
    section: "Sound",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "rf_monitor.view", label: "See the wireless mics' RF levels and sweeps", group: "RF monitor", min_role: "viewer" },
    Permission { id: "rf_monitor.control", label: "Run a sweep or the pre-service RF check", group: "RF monitor", min_role: "operator" },
    Permission { id: "rf_monitor.manage", label: "Change which mics and SDRs the RF monitor watches", group: "RF monitor", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "rf_monitor",
    title: "RF monitor",
    template: "rf_monitor.html",
    icon: r#"<path d="M3 13V9M6.5 13V6M10 13V8.5M13.5 13V3.5"/><path d="M2 2.5c2 0 3.5 1.5 3.5 3.5"/>"#,
    permission: "",
    tab_of: "",
}];

#[derive(Default)]
pub struct RfMonitor {
    service: OnceLock<Arc<Service>>,
}

impl RfMonitor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn service(&self) -> Option<&Arc<Service>> {
        self.service.get()
    }

    /// Hold a service made by hand, as `attach` holds the one it makes: a test's, with a radio played on this computer.
    pub fn use_service(&self, service: Arc<Service>) {
        let _ = self.service.set(service);
    }
}

impl Module for RfMonitor {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: TRAFFIC, label: "RF monitor (a remote SDR over rtl_tcp)", media: false, exclusive: false }]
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

    fn configured(&self, settings: &Value) -> bool {
        settings["devices"].as_array().is_some_and(|d| !d.is_empty())
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["rf_monitor.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["rf_monitor.css"]
    }

    fn network_map_adds(&self) -> &'static str {
        "A remote SDR (a dongle on a Raspberry Pi) the RF monitor reads."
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
            commands::offer(&host, MANIFEST.id, "rf_monitor.status", Command::get("RF monitor", "Each wireless mic's carrier level over the noise floor, and whether it has dropped out.", "rf_monitor.view", "/api/admin/rf-monitor"));
            commands::offer(
                &host,
                MANIFEST.id,
                "rf_monitor.preflight",
                Command::post("Pre-service RF check", "Reads every mic on the roster now and says which have a good carrier. Only reads; nothing in the room changes.", "rf_monitor.control", relay_core::commands::Risk::Safe, "/api/admin/rf-monitor/preflight").reads("/api/admin/rf-monitor"),
            );
            if let Some(service) = self.service.get() {
                let feed = Arc::clone(service);
                host.provide(MANIFEST.id, "gear.rf_monitor", Arc::new(GearFeed(Box::new(move || Some(feed.gear())))));
                let board = Arc::clone(service);
                host.provide(
                    MANIFEST.id,
                    &format!("{BOARD_WIDGETS}{}", MANIFEST.id),
                    Arc::new(BoardWidgets { definitions: Box::new(widgets::definitions), data: Box::new(move |items: &[Value]| widgets::data(items, &board.meters())) }),
                );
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
                Some(s) => s.test(),
                None => serde_json::json!({"ok": false, "detail": "Not running."}),
            }
        })
    }

    fn network_changed(&self) {
        if let Some(service) = self.service.get() {
            service.network_changed();
        }
    }

    fn health(&self) -> Health {
        self.service.get().map_or_else(Health::idle, |s| s.health())
    }
}

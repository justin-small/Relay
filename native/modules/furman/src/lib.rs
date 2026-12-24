//! Furman Contractor Series `SmartSequencer`s (CN-1800S, CN-2400S; `app/modules/furman`, #1142). Relay talks to the chain's
//! primary over a saved serial connection (usually a serial server): it finds the sequencers, shows and switches their
//! outlets, reads voltage, current and power, and raises an alert button on a protection fault, a force off, a key switch
//! out of REMOTE or a lost link.
//!
//! The command set is Furman's "Contractor Series Command Set / Protocol Specifications", rev. 2-10-14 (`proto.rs`).
//! RS-232 at 19200 8N1; the primary needs DIP switch 8 on and its key switch in REMOTE.

pub mod proto;
pub mod routes;
pub mod service;
pub mod settings;
pub mod unit;

use std::sync::{Arc, OnceLock};

use axum::Router;
use relay_core::caps::GearFeed;
use relay_core::commands::{self, Arg, Command, Risk};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::Value;

use crate::service::Service;

pub const KEY: &str = "furman";

pub const MANIFEST: Manifest = Manifest {
    id: "furman",
    name: "Furman power sequencers",
    version: "1.0.0",
    summary: "Sequences Furman Contractor Series outlets on and off and watches their power.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#furman-power-sequencers",
    uses: &[],
    route_prefixes: &["/api/admin/furman"],
    renamed_from: "",
    section: "Building",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "furman.view", label: "See the power sequencers", group: "Furman power sequencers", min_role: "viewer" },
    Permission { id: "furman.control", label: "Switch power on and off with the sequencers", group: "Furman power sequencers", min_role: "operator" },
    Permission { id: "furman.manage", label: "Choose the sequencers' connection and number the chain", group: "Furman power sequencers", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "furman",
    title: "Power",
    template: "furman.html",
    icon: r#"<path d="M8 2v5M5 4a5 5 0 1 0 6 0"/>"#,
    permission: "",
    tab_of: "",
}];

#[derive(Default)]
pub struct Furman {
    service: OnceLock<Arc<Service>>,
}

impl Furman {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn service(&self) -> Option<&Arc<Service>> {
        self.service.get()
    }
}

fn offer(host: &Host) {
    let id = MANIFEST.id;
    commands::offer(host, id, "furman.status", Command::get("Power sequencer status", "Each Furman sequencer: outlets, voltage, current, power and faults.", "furman.view", "/api/admin/furman"));
    let unit = || Arg::integer("unit", "The sequencer's number (0 is the primary); leave out for the whole chain", 0, i64::from(proto::UNIT_MAX)).optional();
    for (name, label, about, action) in [
        ("furman.sequence_on", "Sequence power on", "Switches the outlets on one after another.", "sequence_on"),
        ("furman.sequence_off", "Sequence power off", "Switches the outlets off in reverse order.", "sequence_off"),
        ("furman.all_off", "Switch all power outlets off", "Switches every switched outlet off at once.", "all_off"),
    ] {
        commands::offer(host, id, name, Command::post(label, about, "furman.control", Risk::Confirm, "/api/admin/furman/control").with("action", action).arg(unit()).reads("/api/admin/furman"));
    }
}

impl Module for Furman {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "furman", label: "Furman power sequencers", media: false, exclusive: false }]
    }

    fn defaults(&self) -> Value {
        settings::defaults()
    }

    fn clean(&self, raw: &Value) -> Value {
        settings::clean(raw)
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["furman.js"]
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
                let feed = Arc::clone(service);
                host.provide(MANIFEST.id, "gear.furman", Arc::new(GearFeed(Box::new(move || feed.gear()))));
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

    fn network_changed(&self) {
        if let (Some(service), Ok(runtime)) = (self.service.get().map(Arc::clone), tokio::runtime::Handle::try_current()) {
            runtime.spawn(async move { service.reconnect().await });
        }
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

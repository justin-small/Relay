//! Blackmagic (#243, #386, #432, #433; ported from `app/modules/blackmagic` in #670): one module for the Blackmagic gear a church runs.
//!
//! An ATEM switcher (tally on the camera screens; cut, take, fade and macros from the booth), a HyperDeck recorder (record, stop, play, the clip and the time
//! left) and a Videohub router (the routing table with labels, route changes, saved route presets, locks). Any number of each, every one with its own
//! connection and status; the page finds Blackmagic gear on the LAN (mDNS, and a probe of the subnet when asked) so nobody has to type an address.
//!
//! The switcher speaks the ATEM network protocol (UDP 9910, `atem.rs`); a HyperDeck (TCP 9993) and a Videohub (TCP 9990) speak Blackmagic's text protocols
//! (`hyperdeck.rs`, `videohub.rs`). Everything leaves through the `blackmagic` traffic class's network port (`Host::net()`). A switcher's tally goes into core's
//! shared tally state, which the tally screens read. A module (#157): switched on and off at run time; while off it sends nothing, listens to nothing and adds
//! no route or page.


pub const KEY: &str = "blackmagic";
/// The traffic class (and so the network port) every connection uses.
pub const TRAFFIC: &str = "blackmagic";

pub mod atem;
pub mod book;
mod commands;
pub mod discovery;
pub mod drawings;
pub mod finds;
pub mod hyperdeck;
pub mod routes;
pub mod service;
pub mod settings;
pub mod textlink;
pub mod timing;
pub mod videohub;
pub mod web;

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use axum::Router;
use relay_core::caps::{GearFeed, GearRename, TagActionFn, TraceSource, GEAR_BLACKMAGIC, GEAR_RENAME_PREFIX, TRACE_PREFIX};
use relay_core::commands::{Arg, Command, Risk};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, HealthState, Host, Manifest, Module, Permission};
use serde_json::{json, Value};

use crate::routes::Ctx;
use crate::service::{Finder, Service};
use crate::timing::Timing;

pub const MANIFEST: Manifest = Manifest {
    id: "blackmagic",
    name: "Blackmagic",
    version: "2.1.0",
    summary: "Works with Blackmagic ATEM switchers (tally on camera screens; cut, take, fade and macros), HyperDeck recorders (record, stop, play, clip and time left) and Videohub routers (routing, labels, presets). Finds Blackmagic gear on the network.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#cameras-and-tally",
    uses: &[],
    route_prefixes: &["/api/admin/blackmagic"],
    renamed_from: "atem",
    section: "Show",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "blackmagic.view", label: "See Blackmagic devices' connection, inputs, tally, recording and routing", group: "Blackmagic", min_role: "viewer" },
    Permission { id: "blackmagic.control", label: "Cut, take and run macros on an ATEM, record and play on a HyperDeck, change routes and presets on a Videohub", group: "Blackmagic", min_role: "operator" },
    Permission { id: "blackmagic.manage", label: "Add, change and remove Blackmagic devices, look for them on the network, rename Videohub labels, lock Videohub outputs, save presets", group: "Blackmagic", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "blackmagic",
    title: "Blackmagic",
    template: "blackmagic.html",
    icon: r#"<rect x="2" y="4" width="12" height="8" rx="1"/><path d="M5 7h2M9 7h2M5 9.5h6"/>"#,
    permission: "",
    tab_of: "",
}];

pub struct Blackmagic {
    ctx: OnceLock<Ctx>,
    timing: Mutex<Timing>,
    finder: Mutex<Option<Finder>>,
}

impl Default for Blackmagic {
    fn default() -> Self {
        Self::new()
    }
}

impl Blackmagic {
    pub fn new() -> Self {
        Self { ctx: OnceLock::new(), timing: Mutex::new(Timing::default()), finder: Mutex::new(None) }
    }

    /// With shorter waits (a test makes them milliseconds, not seconds).
    #[must_use]
    pub fn with_timing(self, timing: Timing) -> Self {
        *self.timing.lock().unwrap_or_else(PoisonError::into_inner) = timing;
        self
    }

    /// With answers for the search of the network (a test's, since multicast DNS cannot be heard on loopback).
    #[must_use]
    pub fn with_finder(self, finder: Finder) -> Self {
        *self.finder.lock().unwrap_or_else(PoisonError::into_inner) = Some(finder);
        self
    }

    /// The service, once attached.
    pub fn ctx(&self) -> Option<&Ctx> {
        self.ctx.get()
    }
}

fn text<'a>(d: &'a Value, key: &str) -> &'a str {
    d[key].as_str().unwrap_or("")
}

fn or<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    if value.is_empty() { fallback } else { value }
}

/// `word`, and what the device says it is.
fn connected_to(d: &Value, word: &str) -> String {
    match text(d, "product") {
        "" => word.to_owned(),
        product => format!("{word} to {product}"),
    }
}

/// What automation rules (#933) may do with the switchers while it is on: run a macro, `3` on the only ATEM or `Name=3` on one of several.
fn offer_automation(host: &Host, service: &Arc<Service>) {
    let (names, service) = (Arc::clone(service), Arc::clone(service));
    let run: Box<TagActionFn> = Box::new(move |value| {
        let service = Arc::clone(&service);
        Box::pin(async move { run_macro(&service, value.as_deref().unwrap_or("")) })
    });
    let arg = Arg::text("macro", "Macro number, or Switcher=number").choices(Box::new(move || {
        switchers(&names).into_iter().map(|d| format!("{}=1", d["name"].as_str().unwrap_or(""))).map(|v| (v.clone(), v)).collect()
    }));
    let command = Command::call("Run an ATEM macro", "Run an ATEM switcher macro by its number.", "blackmagic.control", Risk::Confirm, run).arg(arg);
    relay_core::commands::offer(host, MANIFEST.id, "blackmagic.macro", command.reads("/api/admin/blackmagic"));
    commands::offer(host);
}

fn switchers(service: &Service) -> Vec<Value> {
    service.devices_cfg().into_iter().filter(|d| d["kind"] == "atem").collect()
}

fn run_macro(service: &Service, value: &str) -> Result<String, String> {
    let (name, number) = value.rsplit_once('=').unwrap_or(("", value));
    let number: u16 = number.trim().parse().ok().filter(|n| (1..=100).contains(n)).ok_or("Give the macro's number, 1 to 100.")?;
    let all = switchers(service);
    let found: Vec<&Value> = all.iter().filter(|d| name.trim().is_empty() || relay_core::text::same_name(d["name"].as_str().unwrap_or(""), name)).collect();
    let [one] = found.as_slice() else { return Err("Say which switcher, like Studio=3.".to_owned()) };
    let device = service.device(&one["id"]).ok_or("That switcher is not in the list.")?;
    // The desk counts macros from 1; the protocol from 0.
    if service.macro_(&device, number - 1, "run") {
        Ok(format!("ATEM macro {number} started."))
    } else {
        Err("The switcher is not connected.".to_owned())
    }
}

impl Module for Blackmagic {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "blackmagic", label: "Blackmagic device control (ATEM over UDP, HyperDeck and Videohub over TCP)", media: false, exclusive: false }]
    }

    fn network_map_adds(&self) -> &'static str {
        "Names each Blackmagic device it is connected to."
    }

    fn defaults(&self) -> Value {
        settings::default_settings()
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn clean(&self, raw: &Value) -> Value {
        settings::clean_config(raw)
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["bmdraw.js", "blackmagic.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["blackmagic.css"]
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

    fn adopt(&self, _settings: &Value, found: &relay_core::finds::Found) -> Result<relay_core::finds::Adopt, &'static str> {
        Ok(finds::adopt(found))
    }

    fn attach(&self, host: &Host) {
        let timing = self.timing.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let service = Service::new(host.clone(), timing);
        if let Some(f) = self.finder.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            service.set_finder(f);
        }
        let _ = self.ctx.set(Ctx { host: host.clone(), service });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return Ok(()) };
            // Offered only while on, and taken back by `stop`: the devices for the network map, and the connectors and video channels of each connected one.
            let service = Arc::clone(&c.service);
            host.provide(MANIFEST.id, GEAR_BLACKMAGIC, Arc::new(GearFeed(Box::new(move || Some(service.gear_list())))));
            // The signal path crosses from a connector to the signal on it, which only this module can say.
            let signal = Arc::clone(&c.service);
            let hops = Box::new(move || -> BoxFuture<'static, Vec<Value>> {
                let hops = signal.trace_hops();
                Box::pin(async move { hops })
            });
            host.provide(MANIFEST.id, &format!("{TRACE_PREFIX}{}", MANIFEST.id), Arc::new(TraceSource { permission: "blackmagic.view", hops }));
            // A rename on the Network page goes to the Videohub's own labels.
            let (can, rename) = (Arc::clone(&c.service), Arc::clone(&c.service));
            host.provide(
                MANIFEST.id,
                &format!("{GEAR_RENAME_PREFIX}{}", MANIFEST.id),
                Arc::new(GearRename { can: Box::new(move |k| can.can_rename(k)), rename: Box::new(move |k, n| rename.rename(k, n)) }),
            );
            offer_automation(&host, &c.service);
            c.service.start().await;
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

    fn has_test(&self) -> bool {
        true
    }

    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return json!({"ok": false, "detail": "Not running."}) };
            let live = c.service.live();
            if live.is_empty() {
                return json!({"ok": false, "detail": "Add a device first."});
            }
            let parts: Vec<String> = live
                .iter()
                .map(|d| {
                    let how = if d["connected"] == json!(true) { connected_to(d, "connected") } else { or(text(d, "error"), "not connected yet").to_owned() };
                    format!("{}: {how}", text(d, "name"))
                })
                .collect();
            json!({"ok": live.iter().all(|d| d["connected"] == json!(true)), "detail": format!("{}.", parts.join("; "))})
        })
    }

    fn network_changed(&self) {
        // Its port went away, came back or was re-chosen: open every connection again through where it goes now.
        if let Some(c) = self.ctx.get() {
            let service = Arc::clone(&c.service);
            tokio::spawn(async move { service.restart().await });
        }
    }

    fn health(&self) -> Health {
        let Some(c) = self.ctx.get() else { return Health::idle() };
        let live = c.service.live();
        if live.is_empty() {
            return Health::new(HealthState::Warn, "Not set up: add a device");
        }
        let down: Vec<&Value> = live.iter().filter(|d| d["connected"] != json!(true)).collect();
        if down.is_empty() {
            return match live.as_slice() {
                [only] => Health::owned(HealthState::Ok, connected_to(only, "Connected")),
                _ => Health::owned(HealthState::Ok, format!("All {} devices connected", live.len())),
            };
        }
        let state = if down.iter().any(|d| !text(d, "error").is_empty()) { HealthState::Error } else { HealthState::Warn };
        Health::owned(state, down.iter().map(|d| format!("{}: {}", text(d, "name"), or(text(d, "error"), "connecting"))).collect::<Vec<_>>().join("; "))
    }
}

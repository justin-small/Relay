//! Audio Mixers (`app/modules/audio_mixers`, #150, #486; ported in #676): mirrors and controls the sound desks, Allen & Heath Avantis, dLive, GLD, Qu and SQ,
//! Behringer X32 / Midas M32 and WING, and Yamaha CL, QL, TF and DM, several at once. A module (#157): switched on and off at run time; while off it adds no
//! route, page, connection or capability.
//!
//! Each desk's channel names, colours, mutes, faders and scene are mirrored on one model (`models`, `mirror`). Its inputs and mixes are core audio channels (so
//! Planning Center's board and the Network page see them), a mix's sends are core routes, a watchdog notifies one chosen person when the desk drifts from a
//! saved baseline, and the next service's mic names from Planning Center go to the desk after a preview and a confirm. Moving a desk always needs
//! `audio_mixers.control`; nothing moves a desk on its own. Every driver is built from the published protocols and is untested until someone runs it against the
//! real desk (`models::TESTED`).

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "audio_mixers";

pub mod ah;
pub mod behringer;
pub mod bench;
pub mod board;
pub mod channel;
mod channel_read;
mod commands;
pub mod drivers;
pub mod finds;
pub mod mirror;
pub mod models;
pub mod osc;
pub mod pairing;
pub mod panel;
mod panel_routes;
pub mod routes;
pub mod service;
pub mod settings;
pub mod showfile;
pub mod trace;
pub mod walk;
pub mod web;
pub mod wing_meters;
pub mod yamaha;

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use axum::http::HeaderMap;
use axum::response::Response;
use axum::Router;
use relay_core::caps::{PanelDesks, PANEL_DESKS};
use tokio::sync::Semaphore;
use relay_core::caps::{BoardPress, BoardWidgets, Pressing, BOARD_PRESS, GearFeed, GearRename, NoSoundSteps, PatchList, BOARD_WIDGETS, GEAR_AUDIO_MIXERS, GEAR_RENAME_PREFIX, NOSOUND_AUDIO_MIXERS, PATCH_PREFIX};
use relay_core::caps::{TagActionFn, TraceSource, TRACE_PREFIX};
use relay_core::commands::{Arg, Command, Risk};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::{json, Value};

use crate::drivers::Tuning;
use crate::routes::Ctx;
use crate::service::Service;

pub const MANIFEST: Manifest = Manifest {
    id: "audio_mixers",
    name: "Audio Mixers",
    version: "1.0.0",
    summary: "Mirrors and controls your sound desks (Allen & Heath, Behringer, Midas, Yamaha): channel names, mutes, faders and scenes on screens and boards, a watchdog for unexpected changes, and mic names from Planning Center.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#audio-mixers",
    uses: &["planning_center", "crew", "dante"],
    route_prefixes: &["/api/admin/audio_mixers", "/mixer"],
    renamed_from: "",
    section: "Sound",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "audio_mixers.view", label: "See the sound desks' channels, mutes, faders and scenes", group: "Audio Mixers", min_role: "viewer" },
    Permission { id: "audio_mixers.control", label: "Mute, move faders, rename channels, recall scenes and send mic names to the sound desks", group: "Audio Mixers", min_role: "operator" },
    Permission { id: "audio_mixers.manage", label: "Set up the sound desks, the watchdog and its baseline", group: "Audio Mixers", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "audio_mixers",
    title: "Audio Mixers",
    template: "audio_mixers.html",
    icon: r#"<path d="M4 3v10M8 3v10M12 3v10"/><rect x="2.5" y="5" width="3" height="2" rx=".5"/><rect x="6.5" y="9" width="3" height="2" rx=".5"/><rect x="10.5" y="6" width="3" height="2" rx=".5"/>"#,
    permission: "",
    tab_of: "",
}];

pub struct AudioMixers {
    ctx: OnceLock<Ctx>,
    tuning: Tuning,
    /// One permit per panel following a desk.
    panels: Arc<Semaphore>,
}

impl Default for AudioMixers {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioMixers {
    pub fn new() -> Self {
        Self::with_tuning(Tuning::default())
    }

    /// Shorter waits, for a test that runs a desk's connection for real.
    pub fn with_tuning(tuning: Tuning) -> Self {
        Self { ctx: OnceLock::new(), tuning, panels: Arc::new(Semaphore::new(panel::STREAMS_MAX)) }
    }

    pub fn service(&self) -> Option<&Arc<Service>> {
        self.ctx.get().map(|c| &c.service)
    }

    /// What the module offers the rest of Relay while it is on: the gear and channels, a rename on the Network page, the patch read from a show file,
    /// the "No sound?" step, the routes of a mix and the board's widgets.
    fn offer(host: &Host, s: &Arc<Service>) {
        let id = MANIFEST.id;
        let feed = Arc::clone(s);
        host.provide(id, GEAR_AUDIO_MIXERS, Arc::new(GearFeed(Box::new(move || Some(feed.gear_list())))));
        let (can, rename) = (Arc::clone(s), Arc::clone(s));
        host.provide(id, &format!("{GEAR_RENAME_PREFIX}{id}"), Arc::new(GearRename { can: Box::new(move |k: &str| can.can_rename(k)), rename: Box::new(move |k: &str, n: &str| rename.rename(k, n)) }));
        let patches = Arc::clone(s);
        host.provide(id, &format!("{PATCH_PREFIX}{id}"), Arc::new(PatchList(Box::new(move || patches.patch_list()))));
        let (walk, h) = (Arc::clone(s), host.clone());
        host.provide(id, NOSOUND_AUDIO_MIXERS, Arc::new(NoSoundSteps { order: 20, steps: Box::new(move |audio: &Value| walk::run(&h, &walk, audio)) }));
        let (press, h) = (Arc::clone(s), host.clone());
        host.provide(id, &format!("{BOARD_PRESS}{id}"), Arc::new(BoardPress(Box::new(move |p: Pressing| {
            let (service, host) = (Arc::clone(&press), h.clone());
            Box::pin(async move {
                match board::press(&service, &p.item, &p.body) {
                    Ok((action, said)) => {
                        host.note(&p.parts, &action, &said, "", None).await;
                        serde_json::json!({"ok": true})
                    }
                    Err(why) => serde_json::json!({"ok": false, "error": why}),
                }
            })
        }))));
        let (defs, data) = (Arc::clone(s), Arc::clone(s));
        host.provide(id, &format!("{BOARD_WIDGETS}{id}"), Arc::new(BoardWidgets { definitions: Box::new(move || board::definitions(&defs)), data: Box::new(move |items: &[Value]| board::data(&data, items)) }));
    }
}

/// Owns what is offered to automation rules, apart from what stays offered while the module is off.
const AUTOMATION_OWNER: &str = "audio_mixers.automation";
/// Who offers the signal path its hops, withdrawn when the module stops.
const TRACE_OWNER: &str = "audio_mixers.trace";
/// Who offers the panels their desks, withdrawn when the module stops.
const PANEL_OWNER: &str = "audio_mixers.panel";
/// The panels' read-only view of the desks (`/stream?stream=desk`).
pub const DESK_STREAM: &str = "desk";

/// What automation rules (#933) may do with the desks while the module is on.
fn offer_automation(host: &Host, service: &Arc<Service>) {
    let known = Arc::clone(service);
    let scenes = move || known.desks().iter().flat_map(|d| d.mirror.scene_numbers().into_iter().map(|n| format!("{}={n}", d.cfg.name))).collect();
    relay_core::automation::offer_trigger(host, AUTOMATION_OWNER, "audio_mixers.scene", relay_core::automation::Trigger { label: "A sound desk recalls a scene", values: Box::new(scenes) });
    let (names, service) = (Arc::clone(service), Arc::clone(service));
    let run: Box<TagActionFn> = Box::new(move |value| {
        let service = Arc::clone(&service);
        Box::pin(async move { recall(&service, value.as_deref().unwrap_or("")) })
    });
    let arg = Arg::text("scene", "Scene number, or Desk=number").choices(Box::new(move || names.desks().iter().map(|d| format!("{}=1", d.cfg.name)).map(|v| (v.clone(), v)).collect()));
    let command = Command::call("Recall a mixer scene", "Recall a saved scene on a sound desk by its number.", "audio_mixers.control", Risk::Confirm, run).arg(arg);
    relay_core::commands::offer(host, AUTOMATION_OWNER, "audio_mixers.scene", command.reads("/api/admin/audio_mixers"));
    commands::offer(host);
}

fn recall(service: &Arc<Service>, value: &str) -> Result<String, String> {
    let (name, number) = value.rsplit_once('=').unwrap_or(("", value));
    let number: i64 = number.trim().parse().map_err(|_| "Give the scene's number.".to_owned())?;
    let found: Vec<_> = service.desks().into_iter().filter(|d| name.trim().is_empty() || relay_core::text::same_name(&d.cfg.name, name)).collect();
    let [desk] = found.as_slice() else { return Err("Say which desk, like FOH=3.".to_owned()) };
    let said = service.control(desk.id(), "scene", None, &Value::from(number));
    if said.is_empty() {
        Ok(format!("{} recalled scene {number}.", desk.cfg.name))
    } else {
        Err(said)
    }
}

impl Module for AudioMixers {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "audio_mixers", label: "Audio mixers (MIDI, OSC, RCP)", media: false, exclusive: false }]
    }

    fn network_map_adds(&self) -> &'static str {
        "Adds the sound desks it controls."
    }

    fn defaults(&self) -> Value {
        settings::defaults()
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn clean(&self, raw: &Value) -> Value {
        settings::clean_settings(raw)
    }

    fn public(&self, settings: &Value) -> Value {
        settings::public(settings)
    }

    /// A paired panel's requests carry its key and move a desk: on the HTTPS operator port only.
    fn panel_prefixes(&self) -> &'static [&'static str] {
        &["/mixer"]
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["audio_mixers.js", "audio_mixers_channel.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["audio_mixers.css"]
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
        let ctx = Ctx {
            host: host.clone(),
            service: Service::new(host.clone(), self.tuning.clone()),
            bench: Arc::default(),
            readings: Arc::default(),
            pending: Arc::default(),
            mixing: Arc::default(),
            following: Arc::new(Semaphore::new(panel::STREAMS_MAX)),
        };
        let _ = self.ctx.set(ctx);
    }

    fn detach(&self, host: &Host) {
        if let Some(c) = self.ctx.get() {
            c.service.withdraw_routes();
        }
        host.withdraw_all(MANIFEST.id);
    }

    fn streams(&self) -> &'static [&'static str] {
        &[DESK_STREAM]
    }

    fn stream(&self, name: &str, query: &BTreeMap<String, String>, headers: &HeaderMap) -> Option<Response> {
        let c = self.ctx.get().filter(|_| name == DESK_STREAM)?;
        if let Some(refusal) = panel::local_only(headers) {
            return Some(refusal);
        }
        let Ok(permit) = Arc::clone(&self.panels).try_acquire_owned() else {
            return Some(panel::full());
        };
        Some(panel::follow(Arc::clone(&c.service), query, permit))
    }

    fn start(&self, _host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                Self::offer(&c.host, &c.service);
                let service = Arc::downgrade(&c.service);
                let desks = PanelDesks(Box::new(move || service.upgrade().map_or(Value::Null, |s| panel::offers(&s))));
                c.host.provide(PANEL_OWNER, PANEL_DESKS, Arc::new(desks));
                c.service.register_routes();
                let service = Arc::downgrade(&c.service);
                let hops = Box::new(move || -> BoxFuture<'static, Vec<Value>> {
                    let hops = service.upgrade().map_or_default(|s| trace::hops(&s));
                    Box::pin(async move { hops })
                });
                c.host.provide(TRACE_OWNER, &format!("{TRACE_PREFIX}{}", MANIFEST.id), Arc::new(TraceSource { permission: "audio_mixers.view", hops }));
                offer_automation(&c.host, &c.service);
                c.service.start().await;
            }
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                c.host.withdraw_all(AUTOMATION_OWNER);
                c.host.withdraw_all(PANEL_OWNER);
                c.host.withdraw_all(TRACE_OWNER);
                c.service.withdraw_routes();
                c.pending.clear();
                c.service.stop().await;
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

    fn status(&self) -> serde_json::Map<String, Value> {
        let Some(c) = self.ctx.get() else { return serde_json::Map::new() };
        let desks = c.service.desks();
        if desks.is_empty() {
            return serde_json::Map::new();
        }
        let shown: Vec<Value> = desks
            .iter()
            .map(|d| json!({"name": d.cfg.name, "connected": d.driver.connected(), "scene": d.mirror.scene(), "scene_name": d.mirror.scene_name()}))
            .collect();
        let mics: Vec<String> = c.service.mic_lines().into_iter().take(24).collect();
        [("audio_mixers".to_owned(), json!({"desks": shown, "mics": mics}))].into_iter().collect()
    }

    fn pills(&self) -> Vec<Value> {
        let Some(c) = self.ctx.get() else { return Vec::new() };
        let n: usize = c.service.desks().iter().map(|d| c.service.differences(d).len()).sum();
        if n == 0 { Vec::new() } else { vec![json!({"id": "audio_mixers", "text": format!("Desk changed ({n})"), "href": "#audio_mixers"})] }
    }

    fn health(&self) -> Health {
        self.ctx.get().map_or_else(Health::idle, |c| c.service.health())
    }

    /// Every desk leaves by the network port its traffic class goes out by: connect again.
    fn network_changed(&self) {
        if let Some(c) = self.ctx.get() {
            let service = Arc::clone(&c.service);
            tokio::spawn(async move { service.restart().await });
        }
    }
}

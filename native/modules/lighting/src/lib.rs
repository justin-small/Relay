//! Lighting cues (#377, #378, #381, #382, #383, #421; ported from `app/modules/lighting` in #671): fires a lighting program's cues (walk-in, worship, message)
//! from cue pages, without the lighting PC.
//!
//! One module, any of four programs (up to eight of them at once), each behind the same cue interface (`backend.rs`): Chroma-Q Vista and Lightkey over OSC
//! (UDP), QLC+ over its web API (WebSocket) and ShowXpress / TheLightingController over its Live API (TCP). A cue page is a grid of buttons an operator, a
//! tablet screen (no sign-in: the link's per-page key is its whole authority), a board or a ProPresenter slide tag fires, once, never retried. A module
//! (#157): switched on and off at run time; while off it sends nothing, listens to nothing and adds no route or page. Everything leaves through the
//! `lighting` traffic class's network port (`Host::net()`).

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "lighting";

pub mod backend;
pub mod builder;
mod commands;
pub mod finds;
pub mod layout;
pub mod lightkey;
pub mod osc;
pub mod qlcplus;
pub mod routes;
pub mod service;
pub mod settings;
pub mod tlc;
pub mod vista;
pub mod web;

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use axum::Router;
use relay_core::caps::{page_ref, PanelPages, PANEL_PAGES, ScreenPage,SCREEN_PAGE_PREFIX, BoardBuildings, BoardPress, BoardWidgets, Pressing, BOARD_BUILDINGS, BOARD_PRESS, TagAction, TagActionFn, BOARD_WIDGETS, TAG_ACTION};
use relay_core::commands::{Arg, Command, Risk};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, HealthState, Host, Manifest, Module, Permission};
use serde_json::{json, Value};

use crate::backend::Timing;
use crate::routes::{cue_buildings, do_cue, fire, Ctx, Guard};
use crate::service::Service;
use crate::settings::{is_slider, CUE_STYLE};

pub const MANIFEST: Manifest = Manifest {
    id: "lighting",
    name: "Lighting cues",
    version: "1.3.0",
    summary: "Fires a lighting program's cues (walk-in, worship, message) from cue pages, without the lighting PC.",
    settings_key: KEY,
    guide: "/docs/lighting",
    uses: &[],
    route_prefixes: &["/api/admin/lighting", "/lighting"],
    renamed_from: "",
    section: "Show",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "lighting.view", label: "See the lighting cue pages", group: "Lighting", min_role: "viewer" },
    Permission { id: "lighting.control", label: "Fire lighting cues", group: "Lighting", min_role: "operator" },
    Permission { id: "lighting.manage", label: "Choose the lighting program and edit the cue pages", group: "Lighting", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "lighting",
    title: "Lighting",
    template: "lighting.html",
    icon: r#"<circle cx="8" cy="6" r="3"/><path d="M6.5 10.5h3M7 13h2"/>"#,
    permission: "",
    tab_of: "",
}];

pub struct Lighting {
    ctx: OnceLock<Ctx>,
    timing: Mutex<Timing>,
}

impl Default for Lighting {
    fn default() -> Self {
        Self::new()
    }
}

impl Lighting {
    pub fn new() -> Self {
        Self { ctx: OnceLock::new(), timing: Mutex::new(Timing::default()) }
    }

    /// With shorter waits (a test makes them milliseconds, not seconds).
    #[must_use]
    pub fn with_timing(self, timing: Timing) -> Self {
        *self.timing.lock().unwrap_or_else(PoisonError::into_inner) = timing;
        self
    }

    /// The service and the screen's limits, once attached.
    pub fn ctx(&self) -> Option<&Ctx> {
        self.ctx.get()
    }
}

/// A cue button for boards: one palette entry per cue on a cue page (only those may be fired from a screen).
fn widgets(service: &Service) -> Vec<Value> {
    let mut seen: Vec<(String, Value, Value)> = Vec::new();
    for p in service.settings()["pages"].as_array().into_iter().flatten() {
        for c in p["cues"].as_array().into_iter().flatten().filter(|c| !is_slider(c)) {
            let id = c["id"].as_str().unwrap_or("").to_owned();
            if !seen.iter().any(|(s, _, _)| *s == id) {
                seen.push((id, c["name"].clone(), c["style"].clone()));
            }
        }
    }
    let style = json!({"shape": CUE_STYLE.shape, "bg": CUE_STYLE.bg, "fg": CUE_STYLE.fg, "pressed": CUE_STYLE.pressed, "icon": CUE_STYLE.icon});
    vec![json!({"type": "lighting.cue", "name": "Lighting cue", "group": "Lighting", "kind": "button", "w": 2, "h": 1, "style": style,
        "press_permission": "lighting.control",
        "fields": [{"key": "cue", "label": "Cue (from a cue page)", "type": "select", "options": seen.iter().map(|(id, name, _)| json!([id, name])).collect::<Vec<_>>()},
                   {"key": "_", "type": "note", "label": "A press is sent once and never retried. Pressing needs someone signed in who may fire lighting cues."}],
        "presets": seen.iter().map(|(id, name, style)| json!({"name": name, "props": {"cue": id}, "style": style})).collect::<Vec<_>>()})]
}

/// What each cue button on a board shows now, from what the programs last reported (a board reads this without waiting for a program).
fn board_data(service: &Service, items: &[Value]) -> Value {
    let lit = service.cached_states();
    if lit.is_empty() {
        return json!({});
    }
    // Every cue button is answered: a board keeps the mark of one left out, so leaving an unknown one out would hold a stale light.
    Value::Object(items.iter().map(|i| (i["id"].as_str().unwrap_or("").to_owned(), json!({"lit": i["props"]["cue"].as_str().is_some_and(|c| lit.get(c) == Some(&true))}))).collect())
}

/// The cue page a panel's page id names.
fn panel_page(service: &Service, page: &str) -> Option<Value> {
    service.settings()["pages"].as_array()?.iter().find(|p| page_ref(MANIFEST.id, p["id"].as_str().unwrap_or("")) == page).cloned()
}

/// The panel's colour for a cue's: the nearest of the five it draws.
fn panel_colour(bg: &str) -> &'static str {
    let channel = |at: usize| bg.get(at..at + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0);
    let (r, g, b) = (channel(1), channel(3), channel(5));
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    if high - low < 48 {
        ""
    } else if b == high {
        "blue"
    } else if r == high && g > r / 2 {
        "amber"
    } else if r == high {
        "red"
    } else {
        "green"
    }
}

/// A cue page's buttons for a panel (#380), in reading order, with what the programs last said is on.
async fn panel_buttons(service: &Service, page: &str) -> Option<Vec<Value>> {
    let found = panel_page(service, page)?;
    let lit = service.states().await;
    let mut cues: Vec<&Value> = found["cues"].as_array().into_iter().flatten().filter(|c| !is_slider(c)).collect();
    cues.sort_by_key(|c| (c["y"].as_i64(), c["x"].as_i64()));
    Some(
        cues.iter()
            .map(|c| {
                let id = c["id"].as_str().unwrap_or("");
                let label = c["style"]["label"].as_str().filter(|l| !l.is_empty()).or_else(|| c["name"].as_str()).unwrap_or("");
                let mut button = json!({"id": page_ref(MANIFEST.id, id), "label": label, "colour": panel_colour(c["style"]["bg"].as_str().unwrap_or(""))});
                if let Some(on) = lit.get(id) {
                    button["on"] = json!(on);
                }
                button
            })
            .collect(),
    )
}

/// A panel's press: only a cue on the page it names, once.
async fn panel_press(c: &Ctx, page: &str, button: &str, panel: &str) -> Result<(), &'static str> {
    let found = panel_page(&c.service, page).ok_or("unknown_button")?;
    let cue = found["cues"].as_array().into_iter().flatten().filter_map(|c| c["id"].as_str()).find(|id| page_ref(MANIFEST.id, id) == button).ok_or("unknown_button")?;
    match do_cue(c, "press", &json!(cue), None, true, None, false, &format!("the panel {panel}")).await {
        Ok(()) => Ok(()),
        Err((status, _)) if status < 500 => Err("refused"),
        Err(_) => Err("unreachable"),
    }
}

fn panel_pages(c: &Ctx) -> PanelPages {
    let (list, read, press) = (Arc::clone(&c.service), Arc::clone(&c.service), c.clone());
    PanelPages {
        list: Box::new(move || {
            list.settings()["pages"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| (page_ref(MANIFEST.id, p["id"].as_str().unwrap_or("")), format!("Lighting: {}", p["name"].as_str().unwrap_or(""))))
                .collect()
        }),
        read: Box::new(move |page| {
            let service = Arc::clone(&read);
            Box::pin(async move { panel_buttons(&service, &page).await })
        }),
        press: Box::new(move |page, button, panel| {
            let c = press.clone();
            Box::pin(async move { panel_press(&c, &page, &button, &panel).await })
        }),
    }
}

/// A press on a board's cue button (core checks `lighting.control` before it asks).
pub async fn board_press(c: &Ctx, item: &Value, request: Option<&axum::http::request::Parts>) -> Value {
    let Some(cue) = item["props"]["cue"].as_str().filter(|c| !c.is_empty()) else { return json!({"ok": false, "error": "Choose the cue for this button."}) };
    let r = fire(c, cue, request, false, "").await;
    if r["ok"] == json!(true) {
        r
    } else {
        json!({"ok": false, "error": "The lighting program did not take that press."})
    }
}

/// What automation rules (#933) may do with the lighting program while it is on.
fn offer_automation(host: &Host, ctx: &Ctx) {
    let ctx = ctx.clone();
    let run: Box<TagActionFn> = Box::new(move |value| {
        let ctx = ctx.clone();
        Box::pin(async move {
            let name = value.unwrap_or_default();
            let name = name.trim();
            if name.is_empty() {
                return Err("Name the lighting cue.".to_owned());
            }
            let r = fire(&ctx, name, None, true, "automation").await;
            if r["ok"] == json!(true) {
                Ok(format!("Lighting cue {name} fired."))
            } else {
                Err(r["error"].as_str().filter(|e| !e.is_empty()).unwrap_or("The cue was not fired.").to_owned())
            }
        })
    });
    let command = Command::call("Fire a lighting cue", "Fire the lighting cue of this name on a cue page.", "lighting.control", Risk::Confirm, run).arg(Arg::text("cue", "Cue name"));
    relay_core::commands::offer(host, MANIFEST.id, "lighting.cue", command.reads("/api/admin/lighting"));
    commands::offer(host);
}

impl Module for Lighting {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "lighting", label: "Lighting program control (QLC+ web API)", media: false, exclusive: false }]
    }

    fn defaults(&self) -> Value {
        settings::default_settings()
    }

    fn public(&self, s: &Value) -> Value {
        settings::public(s)
    }

    /// Python lists `programs` here, a list config cannot seal; the sealed `passwords` string is stored as it is, as Python stores it.
    fn secret_settings(&self) -> &'static [&'static str] {
        &["programs"]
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
        &["lighting.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["lighting.css"]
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
        let timing = self.timing.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let _ = self.ctx.set(Ctx { host: host.clone(), service: Service::new(host.clone(), timing), guard: Arc::new(Guard::default()) });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return Ok(()) };
            host.provide(MANIFEST.id, &format!("{PANEL_PAGES}{}", MANIFEST.id), Arc::new(panel_pages(c)));
            // The saved settings, not the cleaned ones: the building core keeps on a page is only there.
            let placed = host.clone();
            host.provide(MANIFEST.id, &format!("{BOARD_BUILDINGS}{}", MANIFEST.id), Arc::new(BoardBuildings(Box::new(move |item: &Value| cue_buildings(&placed.settings(KEY)?, item["props"]["cue"].as_str()?)))));
            let press = c.clone();
            host.provide(MANIFEST.id, &format!("{BOARD_PRESS}{}", MANIFEST.id), Arc::new(BoardPress(Box::new(move |p: Pressing| {
                let c = press.clone();
                Box::pin(async move { board_press(&c, &p.item, Some(&p.parts)).await })
            }))));
            // Offered only while on, and taken back by `stop`. A slide-note tag `light=<cue name>` fires the cue of that name on a cue page.
            let ctx = c.clone();
            // `/screen?lighting=...` goes on to this module's own screen page.
            host.provide(MANIFEST.id, &format!("{SCREEN_PAGE_PREFIX}lighting"), Arc::new(ScreenPage("/lighting/screen")));
            host.provide(
                MANIFEST.id,
                &format!("{TAG_ACTION}light"),
                Arc::new(TagAction(Box::new(move |value: Option<String>| {
                    let ctx = ctx.clone();
                    Box::pin(async move {
                        let name = value.unwrap_or_default();
                        let name = name.trim();
                        if name.is_empty() {
                            return Err("Name the cue after light=, like [relay:light=Walk-in].".to_owned());
                        }
                        let r = fire(&ctx, name, None, true, "a ProPresenter slide tag").await;
                        if r["ok"] == json!(true) {
                            Ok(format!("Lighting cue {name} fired."))
                        } else {
                            Err(r["error"].as_str().filter(|e| !e.is_empty()).unwrap_or("The cue was not fired.").to_owned())
                        }
                    })
                }))),
            );
            offer_automation(&host, c);
            let (defs, data) = (Arc::clone(&c.service), Arc::clone(&c.service));
            host.provide(
                MANIFEST.id,
                &format!("{BOARD_WIDGETS}{}", MANIFEST.id),
                Arc::new(BoardWidgets { definitions: Box::new(move || widgets(&defs)), data: Box::new(move |items: &[Value]| board_data(&data, items)) }),
            );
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

    fn network_changed(&self) {
        // Its port went away, came back or was re-chosen: connect again through where it goes now.
        if let Some(c) = self.ctx.get() {
            let service = Arc::clone(&c.service);
            tokio::spawn(async move { service.restart().await });
        }
    }

    fn has_test(&self) -> bool {
        true
    }

    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return json!({"ok": false, "detail": "Not running."}) };
            routes::run_test(c, "").await
        })
    }

    fn health(&self) -> Health {
        let Some(c) = self.ctx.get() else { return Health::idle() };
        let programs = c.service.programs();
        if programs.is_empty() {
            return Health::new(HealthState::Warn, "Not set up: choose the lighting program");
        }
        let missing: Vec<&str> = programs.iter().filter(|p| !c.service.is_open(p["id"].as_str().unwrap_or(""))).map(|p| p["name"].as_str().unwrap_or("")).collect();
        if !missing.is_empty() {
            return Health::owned(HealthState::Error, format!("Not available in this version of Relay: {}", missing.join(", ")));
        }
        // With several, each complaint and state says whose it is.
        let several = programs.len() > 1;
        let (mut waiting, mut silent) = (Vec::new(), Vec::new());
        for p in &programs {
            let (id, name) = (p["id"].as_str().unwrap_or(""), p["name"].as_str().unwrap_or(""));
            let error = c.service.error_of(id);
            if !error.is_empty() {
                return Health::owned(HealthState::Warn, if several { format!("{name}: {error}") } else { error });
            }
            if !c.service.answers(id) {
                silent.push(name);
            } else if !c.service.reached(id) {
                waiting.push(name);
            }
        }
        if !waiting.is_empty() {
            return Health::owned(HealthState::Warn, format!("Not reached yet: {}", waiting.join(", ")));
        }
        if !silent.is_empty() {
            // Nothing can show these are there, so they are never called ready.
            return Health::owned(HealthState::Ok, format!("Sending to {}, which cannot answer", silent.join(", ")));
        }
        match programs.len() {
            1 => Health::new(HealthState::Ok, "Ready"),
            n => Health::owned(HealthState::Ok, format!("{n} programs ready")),
        }
    }
}

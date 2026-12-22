//! REAPER (#413; ported from `app/modules/reaper` in #669): start and stop recording, markers, any REAPER action, track arm and mute, and alarms that guard
//! the recording, over REAPER's OSC control surface. A module (#157): switched on and off at run time; while off it sends REAPER nothing, listens on no
//! port and adds no route, page or board widget.
//!
//! Auto-record follows the service (the stream on air, Start, a schedule window, or any of them), a marker is dropped for each new ProPresenter
//! presentation and, if wanted, each stage message, and ProPresenter slide tags (`[relay:reaper=record]`) drive it through `tag.action.reaper`, and
//! any module through `reaper.recording`. One UDP socket per REAPER computer, on the `reaper` traffic class's network port.


pub const KEY: &str = "reaper";
/// What must outlive a restart of Relay, apart from the settings the page saves.
const RUN_KEY: &str = "reaper_run";

pub mod client;
mod commands;
pub mod machine;
pub mod osc;
pub mod projects;
pub mod routes;
pub mod service;
pub mod settings;
pub mod web;

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use axum::Router;
use relay_core::caps::{BoardPress, BoardWidgets, Pressing, BOARD_PRESS, GearFeed, RecordingCap, TagAction, BOARD_WIDGETS, GEAR_REAPER, MESSAGE_SENT, PRESENTATION_UP, RECORDING, TAG_ACTION};
use relay_core::caps::TagActionFn;
use relay_core::commands::{Arg, Command, Risk};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, HealthState, Host, Manifest, Module, Permission};
use serde_json::{json, Value};

use crate::client::Timing;
use crate::routes::Ctx;
use crate::service::Service;

pub const MANIFEST: Manifest = Manifest {
    id: "reaper",
    name: "REAPER",
    version: "1.0.0",
    summary: "Starts and stops REAPER recording with the service, drops a marker for each song, and warns when a track is not armed or goes silent.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#reaper",
    uses: &[],
    route_prefixes: &["/api/admin/reaper"],
    renamed_from: "",
    section: "Show",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "reaper.view", label: "See whether REAPER is recording, its tracks and alarms", group: "REAPER", min_role: "viewer" },
    Permission { id: "reaper.control", label: "Start and stop REAPER recording, add markers, run actions and arm or mute tracks", group: "REAPER", min_role: "operator" },
    Permission { id: "reaper.manage", label: "Set up REAPER computers, auto-record and alarms", group: "REAPER", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "reaper",
    title: "REAPER",
    template: "reaper.html",
    icon: r#"<circle cx="8" cy="8" r="5.5"/><circle cx="8" cy="8" r="2.5" fill="currentColor"/>"#,
    permission: "",
    tab_of: "",
}];

const REC_STYLE: (&str, &str, &str) = ("#3a1214", "#ffffff", "#d1242f");
const STOP_STYLE: (&str, &str, &str) = ("#22252b", "#ffffff", "#5b6070");
const MARK_STYLE: (&str, &str, &str) = ("#1d2a3a", "#ffffff", "#2f81f7");

fn style(colors: (&str, &str, &str), label: &str) -> Value {
    json!({"bg": colors.0, "fg": colors.1, "pressed": colors.2, "shape": "rounded", "icon": "", "label": label})
}

/// The widgets REAPER offers to Boards (`board_widgets`).
pub fn widgets() -> Vec<Value> {
    let ctl = "reaper.control";
    vec![
        json!({"type": "reaper.record", "name": "Record", "group": "REAPER", "kind": "button", "w": 2, "h": 1, "style": style(REC_STYLE, "Record"), "press_permission": ctl,
            "fields": [{"key": "_", "type": "note", "label": "Starts recording on every REAPER computer that answers; lit while recording. A computer already recording is left alone."}]}),
        json!({"type": "reaper.stop", "name": "Stop recording", "group": "REAPER", "kind": "button", "w": 2, "h": 1, "style": style(STOP_STYLE, "Stop"), "press_permission": ctl, "fields": []}),
        json!({"type": "reaper.marker", "name": "Marker", "group": "REAPER", "kind": "button", "w": 2, "h": 1, "style": style(MARK_STYLE, "Marker"), "press_permission": ctl,
            "fields": [{"key": "name", "label": "Marker name (blank: unnamed)", "type": "text"}],
            "presets": [
                {"name": "Sermon", "props": {"name": "Sermon"}, "style": style(MARK_STYLE, "Sermon")},
                {"name": "Offering", "props": {"name": "Offering"}, "style": style(MARK_STYLE, "Offering")},
            ]}),
        json!({"type": "reaper.action", "name": "REAPER action", "group": "REAPER", "kind": "button", "w": 2, "h": 1, "style": style(STOP_STYLE, "Action"), "press_permission": ctl,
            "fields": [{"key": "action", "label": "Action number (REAPER: Actions list, Command ID)", "type": "text"}]}),
        json!({"type": "reaper.status", "name": "Recording status", "group": "REAPER", "kind": "lines", "w": 3, "h": 2, "style": {"label": "REAPER"}, "fields": []}),
        json!({"type": "reaper.meters", "name": "Armed track meters", "group": "REAPER", "kind": "lines", "w": 3, "h": 3, "style": {"label": "Tracks"}, "fields": []}),
    ]
}

/// Every so often, make any coming service's missing project. An existing one is never touched.
async fn make_projects(c: Ctx) {
    let mut every = tokio::time::interval(projects::EVERY);
    loop {
        every.tick().await;
        let settings = projects::clean(&c.service.settings()["projects"]);
        let error = if settings["auto"] == true {
            projects::sync(&c.host, settings["days"].as_i64().unwrap_or(1)).await.err().unwrap_or_default()
        } else {
            String::new()
        };
        *c.projects_error.lock().unwrap_or_else(PoisonError::into_inner) = error;
    }
}

pub struct Reaper {
    ctx: OnceLock<Ctx>,
    timing: Mutex<Timing>,
    /// Makes the coming services' projects while the operator has that on (#711).
    projects: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Default for Reaper {
    fn default() -> Self {
        Self::new()
    }
}

impl Reaper {
    pub fn new() -> Self {
        Self { ctx: OnceLock::new(), timing: Mutex::new(Timing::default()), projects: Mutex::new(None) }
    }

    /// With shorter waits (a test makes the tick and the retry milliseconds, not seconds).
    #[must_use]
    pub fn with_timing(self, timing: Timing) -> Self {
        *self.timing.lock().unwrap_or_else(PoisonError::into_inner) = timing;
        self
    }

    /// The service, once attached.
    pub fn ctx(&self) -> Option<&Ctx> {
        self.ctx.get()
    }
}

impl Module for Reaper {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "reaper", label: "REAPER (OSC)", media: false, exclusive: false }]
    }

    fn network_map_adds(&self) -> &'static str {
        "Marks the computers it records on as running REAPER."
    }

    fn defaults(&self) -> Value {
        settings::default_settings()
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
        &["reaper.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["reaper.css"]
    }

    fn routes(&self) -> Router {
        match self.ctx.get() {
            Some(c) => routes::router(c.clone()),
            None => Router::new(),
        }
    }

    fn attach(&self, host: &Host) {
        let timing = self.timing.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let _ = self.ctx.set(Ctx { projects_error: Arc::default(), host: host.clone(), service: Service::new(host.clone(), timing) });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return Ok(()) };
            // Offered only while on, and taken back by `stop`.
            let service = Arc::clone(&c.service);
            host.provide(
                MANIFEST.id,
                &format!("{TAG_ACTION}reaper"),
                Arc::new(TagAction(Box::new(move |value: Option<String>| {
                    let service = Arc::clone(&service);
                    Box::pin(async move { tag(&service, value.as_deref().unwrap_or("")).await })
                }))),
            );
            offer_automation(&host, &c.service);
            let service = Arc::clone(&c.service);
            host.provide(
                MANIFEST.id,
                RECORDING,
                Arc::new(RecordingCap(Box::new(move |command: String, value: String, source: String| {
                    let service = Arc::clone(&service);
                    Box::pin(async move { service.control(&command, &value, &source).await })
                }))),
            );
            let service = Arc::clone(&c.service);
            host.provide(MANIFEST.id, GEAR_REAPER, Arc::new(GearFeed(Box::new(move || Some(service.gear_list())))));
            let (defs, service) = (widgets, Arc::clone(&c.service));
            let press = Arc::clone(&service);
            host.provide(MANIFEST.id, &format!("{BOARD_PRESS}{}", MANIFEST.id), Arc::new(BoardPress(Box::new(move |p: Pressing| {
                let service = Arc::clone(&press);
                Box::pin(async move {
                    match service.board_press(p.item["type"].as_str().unwrap_or(""), &p.item["props"], Some(&p.parts)).await {
                        Ok(_) => serde_json::json!({"ok": true}),
                        Err(why) => serde_json::json!({"ok": false, "error": why}),
                    }
                })
            }))));
            host.provide(MANIFEST.id, &format!("{BOARD_WIDGETS}{}", MANIFEST.id), Arc::new(BoardWidgets { definitions: Box::new(defs), data: Box::new(move |items: &[Value]| service.board_data(items)) }));
            // A new presentation and a stage message each add a marker.
            let service = Arc::clone(&c.service);
            host.listen(MANIFEST.id, PRESENTATION_UP, Arc::new(move |name: &str| service.presentation(name)));
            let service = Arc::clone(&c.service);
            host.listen(MANIFEST.id, MESSAGE_SENT, Arc::new(move |text: &str| service.stage_message(text)));
            c.service.start().await;
            let task = tokio::spawn(make_projects(c.clone()));
            if let Some(old) = self.projects.lock().unwrap_or_else(PoisonError::into_inner).replace(task) {
                old.abort();
            }
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(task) = self.projects.lock().unwrap_or_else(PoisonError::into_inner).take() {
                task.abort();
            }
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
            let machines = c.service.machines();
            if machines.is_empty() {
                return json!({"ok": false, "detail": "Add a REAPER computer first."});
            }
            let (mut ok, mut detail) = (true, Vec::new());
            for m in &machines {
                let got = routes::test_machine(m, c.service.test_wait()).await;
                ok &= got["ok"] == json!(true);
                detail.push(got["detail"].as_str().unwrap_or("").to_owned());
            }
            json!({"ok": ok, "detail": detail.join(" ")})
        })
    }

    fn network_changed(&self) {
        if let Some(c) = self.ctx.get() {
            let service = Arc::clone(&c.service);
            tokio::spawn(async move { service.restart().await });
        }
    }

    fn pills(&self) -> Vec<Value> {
        let recording = self.ctx.get().is_some_and(|c| c.service.recording());
        if recording { vec![json!({"id": "reaper", "text": "REC", "href": "#reaper"})] } else { Vec::new() }
    }

    fn health(&self) -> Health {
        let Some(c) = self.ctx.get() else { return Health::idle() };
        let (level, detail) = c.service.health();
        Health::owned(
            match level {
                "error" => HealthState::Error,
                "warn" => HealthState::Warn,
                "ok" => HealthState::Ok,
                _ => HealthState::Idle,
            },
            detail,
        )
    }
}

/// What automation rules (#933) may do with REAPER while it is on, in the words of its slide tag.
fn offer_automation(host: &Host, service: &Arc<Service>) {
    let service = Arc::clone(service);
    let run: Box<TagActionFn> = Box::new(move |value| {
        let service = Arc::clone(&service);
        Box::pin(async move { command(&service, value.as_deref().unwrap_or(""), "automation").await })
    });
    let arg = Arg::text("command", "record, stop, marker=Name or action=40157").choices(Box::new(|| ["record", "stop", "marker"].map(|v| (v.to_owned(), v.to_owned())).to_vec()));
    let told = Command::call("Tell REAPER", "Tell every REAPER computer to record, stop, drop a marker or run an action.", "reaper.control", Risk::Confirm, run).arg(arg);
    relay_core::commands::offer(host, MANIFEST.id, "reaper.command", told.reads("/api/admin/reaper"));
    commands::offer(host);
}

/// The slide tag `[relay:reaper=...]`: `record`, `stop`, `marker`, `marker=Sermon` or `action=40157`.
async fn tag(service: &Service, value: &str) -> Result<String, String> {
    command(service, value, "a ProPresenter slide tag").await
}

async fn command(service: &Service, value: &str, source: &str) -> Result<String, String> {
    let (command, rest) = value.trim().split_once('=').unwrap_or((value.trim(), ""));
    let command = command.trim().to_lowercase();
    let said = match command.as_str() {
        "record" => "REAPER is recording.",
        "stop" => "REAPER stopped recording.",
        "marker" => "REAPER marker added.",
        "action" => "REAPER action sent.",
        _ => return Err("Say what REAPER should do, like [relay:reaper=record], [relay:reaper=stop] or [relay:reaper=marker=Sermon].".to_owned()),
    };
    service.control(&command, rest.trim(), source).await.map(|_| said.to_owned())
}

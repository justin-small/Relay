//! Planning Center Services (#80, #81, #122; ported from `app/modules/planning_center` in #666): today's plan and its LIVE state on panels,
//! panels that move LIVE on, and the rundown on /screen. A module (#157): switched on and off at run time; while off it contacts Planning
//! Center never and adds no route, page or feed.
//!
//! Signed in with a Personal Access Token saved on its admin page. The token is stored whole (sealed) in config.json under `planning_center`
//! but only whether one is saved ever reaches the browser. While on it provides [`relay_core::caps::PLAN`] and the signage source `pc_text`.

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "planning_center";

pub mod chart;
pub mod client;
mod commands;
pub mod control;
pub mod feed;
pub mod follower;
pub mod plan;
pub mod publishing;
pub mod report;
pub mod routes;
pub mod rundown;
pub mod settings;
pub mod signagesync;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use axum::http::HeaderMap;
use axum::response::Response;
use axum::Router;
use relay_core::caps::{PlanSongs, PLAN_SONGS, ItemLeft,PlanItemLeftCap, PLAN_ITEM_LEFT, PlanApi,PlanCheckins, CUE_HEARD, PLAN_API,PLAN_CHECKINS, FEED_REFRESH, DriveResult, LinkTrack, PlanCap, PlanLink, RundownNow, PLAN, PLAN_LINK, RUNDOWN_NOW};
use relay_core::future::BoxFuture;
use relay_core::screens::SIGNAGE_SOURCE;
use relay_core::{AdminPage, AppError, CrewTab, Health, HealthState, Host, Manifest, Module, Permission};
use serde_json::{json, Value};

use crate::client::{Client, Services};
use crate::control::Control;
use crate::feed::ServiceFeed;
use crate::follower::{Follower, MakeClient};
use crate::routes::Ctx;
use crate::signagesync::{Memory, PlanSync};

/// Announced (to `Host::listen`) when the followed plans change: the directory reads the teams again, crew and the ProPresenter link follow.
pub use relay_core::caps::{DIRECTORY_CHANGED, OFFERED_CHANGED, PLAN_CHANGED};

pub const SERVICE_STREAM: &str = "service";
/// The rundown for /screen (#148): names, mics and notes, so only while the operator has it on, and never through the remote access tunnel.
pub const RUNDOWN_STREAM: &str = "rundown";

pub const MANIFEST: Manifest = Manifest {
    id: "planning_center",
    name: "Planning Center",
    version: "1.5.0",
    summary: "Shows today's service plan and its LIVE item on caption panels, lets chosen panels move Services LIVE on, and puts the full rundown (clock times, teams, song leaders and mics) on /screen.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#planning-center-services-live",
    uses: &["signage"],
    route_prefixes: &["/api/admin/planning-center", "/api/crew/planning-center", "/api/panels"],
    renamed_from: "",
    section: "Show",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "planning_center.view", label: "See the Planning Center setup and plan", group: "Planning Center", min_role: "viewer" },
    Permission { id: "planning_center.chart", label: "See chord charts and lyrics on crew pages", group: "Planning Center", min_role: "viewer" },
    Permission { id: "planning_center.control", label: "Choose which plan Relay follows today", group: "Planning Center", min_role: "operator" },
    Permission { id: "planning_center.manage", label: "Change the Planning Center setup", group: "Planning Center", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage { id: "planningcenter", title: "Planning Center", template: "admin.html", icon: r#"<path d="M3 13V6l5-4 5 4v7zM6.5 13V9h3v4"/>"#, permission: "", tab_of: "" }];

struct Parts {
    ctx: Ctx,
    plan: Arc<PlanCap>,
    memory: Arc<Memory>,
}

pub struct PlanningCenter {
    parts: OnceLock<Parts>,
    maker: Mutex<Option<MakeClient>>,
    memory: Mutex<Option<Arc<Memory>>>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl Default for PlanningCenter {
    fn default() -> Self {
        Self::new()
    }
}

impl PlanningCenter {
    pub fn new() -> Self {
        Self { parts: OnceLock::new(), maker: Mutex::new(None), memory: Mutex::new(None), tasks: Mutex::new(Vec::new()) }
    }

    /// With the client the caller builds for a saved token, in place of the real one: a test's, answering from a table.
    pub fn with_client(maker: MakeClient) -> Self {
        let me = Self::new();
        *me.maker.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(maker);
        me
    }

    /// Keep the signage sync's memory in `memory` instead of the state folder.
    pub fn with_memory(self, memory: Arc<Memory>) -> Self {
        *self.memory.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(memory);
        self
    }

    /// The parts the routes and tests reach: the follower, the Service feed, the presses and the signage sync.
    pub fn ctx(&self) -> Option<&Ctx> {
        self.parts.get().map(|p| &p.ctx)
    }
}

/// The titles of the followed plans' items of one kind: the headers, or everything else.
fn titles(f: &Follower, headers: bool) -> Vec<String> {
    let mut out: Vec<String> = f
        .followed()
        .iter()
        .filter_map(|st| f.state(st, None))
        .flat_map(|s| s["items"].as_array().cloned().unwrap_or_default())
        .filter(|i| (i["type"] == "header") == headers)
        .map(|i| plan::s(&i, "title"))
        .filter(|t| !t.is_empty())
        .collect();
    out.dedup();
    out
}

fn offer_triggers(host: &Host, follower: &Arc<Follower>) {
    for (kind, label, headers) in [("plan.item", "Planning Center LIVE moves to an item", false), ("plan.section", "Planning Center LIVE enters a section", true)] {
        let follower = Arc::clone(follower);
        relay_core::automation::offer_trigger(host, MANIFEST.id, kind, relay_core::automation::Trigger { label, values: Box::new(move || titles(&follower, headers)) });
    }
}

/// Report the live item and section of each followed service type when they move. The first look at a type only remembers, so a
/// restart in the middle of a service fires nothing.
fn live_moves(host: &Host, f: &Follower, seen: &mut BTreeMap<String, (String, String)>) {
    for st in f.followed() {
        let Some(state) = f.state(&st, None) else { continue };
        let current = plan::s(&state["timers"], "current_item");
        let (mut section, mut found) = (String::new(), None);
        for item in state["items"].as_array().into_iter().flatten() {
            if item["type"] == "header" {
                section = plan::s(item, "title");
            }
            if !current.is_empty() && plan::s(item, "id") == current {
                found = Some(plan::s(item, "title"));
                break;
            }
        }
        if found.is_none() {
            section = String::new();
        }
        let Some(before) = seen.insert(st, (current.clone(), section.clone())) else { continue };
        let Some(title) = found else { continue };
        if before.1 != section && !section.is_empty() {
            relay_core::automation::event(host, "plan.section", &section);
        }
        if before.0 != current {
            relay_core::automation::event(host, "plan.item", &title);
        }
    }
}

impl Module for PlanningCenter {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "planning_center", label: "Planning Center (over the internet)", media: false, exclusive: false }]
    }

    fn defaults(&self) -> Value {
        settings::clean_stored(&json!({}))
    }

    fn public(&self, s: &Value) -> Value {
        routes::public(s)
    }

    fn secret_settings(&self) -> &'static [&'static str] {
        &["secret"]
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn clean(&self, raw: &Value) -> Value {
        settings::clean_stored(raw)
    }

    fn configured(&self, settings: &Value) -> bool {
        ["app_id", "secret"].iter().all(|k| settings[*k].as_str().is_some_and(|v| !v.is_empty()))
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn crew_tabs(&self) -> &'static [CrewTab] {
        &[CrewTab { id: "pcchart", title: "Chart", template: "crew.html", permission: "planning_center.chart" }]
    }

    fn crew_scripts(&self) -> &'static [&'static str] {
        &["pccrew.js"]
    }

    fn crew_styles(&self) -> &'static [&'static str] {
        &["pccrew.css"]
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["planningcenter.js", "pcrundown.js", "pcchannels.js", "pcsignage.js", "pcreport.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["planningcenter.css"]
    }

    fn routes(&self) -> Router {
        match self.parts.get() {
            Some(p) => routes::router(p.ctx.clone()),
            None => Router::new(),
        }
    }

    fn streams(&self) -> &'static [&'static str] {
        &[SERVICE_STREAM, RUNDOWN_STREAM]
    }

    fn stream(&self, name: &str, query: &BTreeMap<String, String>, headers: &HeaderMap) -> Option<Response> {
        let c = &self.parts.get()?.ctx;
        match name {
            SERVICE_STREAM => Some(routes::service_stream(c, query)),
            RUNDOWN_STREAM => Some(routes::rundown_stream(c, query, headers)),
            _ => None,
        }
    }

    fn attach(&self, host: &Host) {
        let maker: MakeClient = self.maker.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().unwrap_or_else(|| {
            let net = host.net().clone();
            shared_client(net)
        });
        let memory = self.memory.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().unwrap_or_else(|| Arc::new(Memory::new()));
        let follower = Follower::new(host.clone(), Arc::clone(&maker));
        let feed = ServiceFeed::new(host.clone(), Arc::clone(&follower));
        let control = Control::new(host.clone(), Arc::clone(&follower), Arc::clone(&feed));
        let sync = PlanSync::new(host.clone(), Arc::clone(&follower), Arc::clone(&maker), Arc::clone(&memory));
        let ctx = Ctx { host: host.clone(), follower, feed, control, sync, make_client: maker, sheets: Arc::default(), report: Arc::default() };
        // The timing report is written from what the follower holds, each time that changes (#816).
        let report = Arc::downgrade(&ctx.report);
        ctx.follower.on_change(Arc::new(move || {
            if let Some(report) = report.upgrade() {
                report.changed.notify_one();
            }
        }));
        let (f1, f2, f3, f4, f5, f6) = (std::sync::Arc::clone(&ctx.follower), std::sync::Arc::clone(&ctx.follower), std::sync::Arc::clone(&ctx.follower), std::sync::Arc::clone(&ctx.follower), std::sync::Arc::clone(&ctx.follower), std::sync::Arc::clone(&ctx.follower));
        let feed = Arc::clone(&ctx.feed);
        let zoned = std::sync::Arc::clone(&ctx.follower);
        let plan = Arc::new(PlanCap {
            zone: Box::new(move || zoned.zone().name),
            service_types: Box::new(move || settings::followed(&f1.settings())),
            offered: Box::new(move || feed.offered()),
            label: Box::new(move || plan_label(&f2)),
            starts_at: Box::new(move || starts_at(&f3)),
            times: Box::new(move |from, to| service_times(&f4, from, to)),
            people: Box::new(move || people(&f5)),
            teams: Box::new(move || teams(&f6)),
        });
        // Whoever listens (the directory, crew, the ProPresenter link) hears when the followed plans change (#666).
        let announce = host.clone();
        ctx.follower.on_change(Arc::new(move || announce.announce(PLAN_CHANGED, "")));
        // Automation rules hear the live item and section move (#933).
        let (moved, follower, seen) = (host.clone(), Arc::downgrade(&ctx.follower), Mutex::new(BTreeMap::new()));
        ctx.follower.on_change(Arc::new(move || {
            if let Some(follower) = follower.upgrade() {
                live_moves(&moved, &follower, &mut seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
            }
        }));
        // A service type followed or dropped reaches open panel pickers at once: the server listens and pushes the panels' status.
        let announce = host.clone();
        ctx.feed.set_on_offered_change(Some(Arc::new(move || announce.announce(OFFERED_CHANGED, ""))));
        let _ = self.parts.set(Parts { ctx, plan, memory });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let Some(p) = self.parts.get() else { return Ok(()) };
            p.memory.load().await;
            offer_triggers(&host, &p.ctx.follower);
            // What core and other modules ask for by name (#523), offered only while the module is on.
            host.provide(MANIFEST.id, PLAN, Arc::clone(&p.plan));
            let follower = Arc::clone(&p.ctx.follower);
            host.provide(MANIFEST.id, relay_core::caps::PLAN_BUILDING_TIMES, Arc::new(relay_core::caps::PlanBuildingTimesCap(Box::new(move |building, from, to| building_times(&follower, building, from, to)))));
            let follower = Arc::clone(&p.ctx.follower);
            host.provide(MANIFEST.id, relay_core::caps::PLAN_ANSWERED, Arc::new(relay_core::caps::PlanAnsweredCap(Box::new(move || follower.answered()))));
            let follower = Arc::clone(&p.ctx.follower);
            host.provide(MANIFEST.id, relay_core::caps::PLAN_LIVE, Arc::new(relay_core::caps::PlanLiveCap(Box::new(move || {
                let now = crate::follower::now();
                follower.tracks().iter().any(|t| crate::plan::running(t.live.as_ref(), now))
            }))));
            // The time left of what is LIVE, for the panels' speaker timer (#222).
            let follower = Arc::clone(&p.ctx.follower);
            host.provide(MANIFEST.id, PLAN_ITEM_LEFT, Arc::new(PlanItemLeftCap(Box::new(move |st: &str| item_left(&follower, st)))));
            // The connected account's plans and Publishing, for the YouTube module's scheduled streams (#673).
            host.provide(MANIFEST.id, PLAN_API, Arc::new(PlanApi(Arc::new(publishing::Publishing::new(host.clone(), Arc::clone(&p.ctx.make_client))))));
            // Check-Ins reads for parent paging (#681), under the same token.
            host.provide(MANIFEST.id, PLAN_CHECKINS, Arc::new(PlanCheckins(Arc::new(publishing::Publishing::new(host.clone(), Arc::clone(&p.ctx.make_client))))));
            // What ProPresenter says of itself (which plan item it has up) changed: the Service feed is sent again.
            let feed = Arc::clone(&p.ctx.feed);
            host.listen(MANIFEST.id, FEED_REFRESH, Arc::new(move |_: &str| feed.refresh()));
            // The plan's songs with their lyrics, for ProPresenter's song files (#631).
            let follower = Arc::clone(&p.ctx.follower);
            host.provide(
                MANIFEST.id,
                PLAN_SONGS,
                Arc::new(PlanSongs(Box::new(move |st: String, plan: String| {
                    let follower = Arc::clone(&follower);
                    Box::pin(async move {
                        let client = follower.client().ok_or("Planning Center is not connected.")?;
                        let got = client.call(client::Op::Songs { st, plan }).await.map_err(|_| "Planning Center did not answer.")?;
                        Ok(got.as_array().cloned().unwrap_or_default())
                    })
                }))),
            );
            // What ProPresenter's link needs: the followed plans with their items and LIVE state, and the means to move LIVE (never taking control).
            let (f1, f2, c1) = (Arc::clone(&p.ctx.follower), Arc::clone(&p.ctx.follower), Arc::clone(&p.ctx.control));
            host.provide(
                MANIFEST.id,
                PLAN_LINK,
                Arc::new(PlanLink {
                    connected: Box::new(move || {
                        let st = f1.settings();
                        !plan::s(&st, "app_id").is_empty() && !plan::s(&st, "secret").is_empty()
                    }),
                    tracks: Box::new(move || link_tracks(&f2)),
                    drive: Box::new(move |st: String, order: Vec<String>, targets: Vec<String>, back: bool| {
                        let c = Arc::clone(&c1);
                        Box::pin(async move { c.drive(&st, &order, &targets, back).await }) as relay_core::future::BoxFuture<'static, DriveResult>
                    }),
                }),
            );
            // The rundown as it stands, for the crew page's plan (titles and times only: the people, mics and notes stay on the production team's screen).
            let rundown = p.ctx.clone();
            host.provide(MANIFEST.id, RUNDOWN_NOW, Arc::new(RundownNow(Box::new(move |st: &str, want: &str| routes::rundown_now(&rundown, st, want)))));
            // The rundown flags the cue the operator picked for it (#883).
            let follower = Arc::clone(&p.ctx.follower);
            host.listen(
                MANIFEST.id,
                CUE_HEARD,
                Arc::new(move |cue: &str| {
                    if let Ok(cue) = serde_json::from_str::<Value>(cue) {
                        follower.cue_heard(&cue);
                    }
                }),
            );
            // A rename in Planning Center reaches the names saved in the mic mappings (heard only while the module is on).
            let again = p.ctx.clone();
            host.listen(
                MANIFEST.id,
                DIRECTORY_CHANGED,
                Arc::new(move |provider: &str| {
                    if tokio::runtime::Handle::try_current().is_err() {
                        return;
                    }
                    let (c, provider) = (again.clone(), provider.to_owned());
                    tokio::spawn(async move { routes::directory_changed(&c, &provider).await });
                }),
            );
            let source = signagesync::source(Arc::clone(&p.memory));
            host.provide(MANIFEST.id, &format!("{SIGNAGE_SOURCE}{}", signagesync::KIND), Arc::new(source));
            // Without a database the rest of the module works and the report says it is not available.
            let opened = match host.using::<sqlx::SqlitePool>(relay_core::screens::DB) {
                Some(pool) => p.ctx.report.open((*pool).clone()).await,
                None => Ok(()),
            };
            if let Err(e) = opened {
                tracing::warn!("Planning Center: the service timing report has no database: {e}");
            }
            let mut tasks = self.tasks.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let (report, follower) = (Arc::clone(&p.ctx.report), Arc::clone(&p.ctx.follower));
            tasks.push(tokio::spawn(async move {
                loop {
                    report.record(&follower).await;
                    report.changed.notified().await;
                }
            }));
            // Idle until a token is saved and a service type followed, and until plan files for signage are switched on.
            tasks.push(tokio::spawn(Arc::clone(&p.ctx.follower).run()));
            tasks.push(tokio::spawn(Arc::clone(&p.ctx.sync).run()));
            commands::offer(&host);
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let tasks: Vec<_> = self.tasks.lock().unwrap_or_else(std::sync::PoisonError::into_inner).drain(..).collect();
            for t in tasks {
                t.abort();
                let _ = t.await;
            }
            if let Some(p) = self.parts.get() {
                p.memory.forget();
                p.ctx.feed.close();
                p.ctx.host.withdraw_all(MANIFEST.id);
            }
        })
    }

    fn has_test(&self) -> bool {
        true
    }

    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let Some(p) = self.parts.get() else { return json!({"ok": false, "detail": "Not running."}) };
            routes::connection_test(&p.ctx).await
        })
    }

    fn network_changed(&self) {
        // Every request resolves its port again; ask Planning Center now rather than at the next poll.
        if let Some(p) = self.parts.get() {
            let follower = Arc::clone(&p.ctx.follower);
            tokio::spawn(async move { follower.poke().await });
        }
    }

    fn health(&self) -> Health {
        let Some(p) = self.parts.get() else { return Health::idle() };
        let st = p.ctx.follower.settings();
        if plan::s(&st, "app_id").is_empty() || plan::s(&st, "secret").is_empty() {
            return Health::new(HealthState::Warn, "No token saved");
        }
        let n = settings::followed(&st).len();
        if n == 0 {
            return Health::new(HealthState::Warn, "Connected, no service types followed");
        }
        if let Some(error) = p.ctx.follower.tracks().into_iter().find_map(|t| t.error) {
            return Health::owned(HealthState::Error, error);
        }
        Health::owned(HealthState::Ok, format!("Following {n} service type{}", if n == 1 { "" } else { "s" }))
    }
}

/// The followed service types as ProPresenter's link reads them.
fn link_tracks(f: &Follower) -> Vec<LinkTrack> {
    let names = f.names();
    let zone = f.zone();
    let stored = f.settings();
    let lists = |list: &Value, st: &str| list.as_array().is_some_and(|a| a.iter().any(|v| v == st));
    f.tracks()
        .into_iter()
        .map(|t| LinkTrack {
            day: plan_day(&zone, &t).map_or_default(|d| d.to_string()),
            name: names.get(&t.st).cloned().unwrap_or_default(),
            buildings: stored["building_types"].as_object().into_iter().flatten().filter(|(_, l)| lists(l, &t.st)).map(|(b, _)| b.clone()).collect(),
            whole_church: lists(&stored["service_types"], &t.st),
            service_type: t.st,
            plan: t.plan.as_ref().map(|p| json!({"id": p["id"], "title": p["title"], "dates": p["dates"]})),
            items: t.items.iter().map(|i| json!({"id": i["id"], "title": i["title"], "type": i["type"], "key": i["key"]})).collect(),
            live: t.live,
            team: t.team,
            times: t.plan.as_ref().and_then(|p| p["times"].as_array().cloned()).unwrap_or_default(),
            zone: zone.name.clone(),
        })
        .collect()
}

/// The day of the plan held: that of its first service (else its first time of any kind), in the zone plan days are read in. A plan picked for
/// another day is not today's. Without times, the day it was followed on.
fn plan_day(zone: &plan::Zone, t: &follower::Track) -> Option<jiff::civil::Date> {
    let times = t.plan.as_ref().and_then(|p| p["times"].as_array());
    let first = |service: bool| times.into_iter().flatten().filter(|x| !service || x["type"] == "service").filter_map(|x| plan::f(x, "starts_at")).reduce(f64::min);
    first(true).or_else(|| first(false)).map(|at| zone.day_of(at)).or(t.day)
}

/// The time left of the LIVE item of service type `st`, or of the first one with an item running among those a building
/// (`st` is its ref) follows, or with `""` among all followed.
fn item_left(f: &Follower, st: &str) -> Option<ItemLeft> {
    let types = if st.is_empty() || relay_core::screens::building_uid(st).is_some() { settings::types_in(&f.settings(), st) } else { vec![st.to_owned()] };
    types.iter().find_map(|st| {
        let state = f.state(st, None)?;
        let timers = &state["timers"];
        let left_s = timers["item_left_s"].as_f64()?;
        let id = plan::s(timers, "current_item");
        let title = state["items"].as_array().into_iter().flatten().find(|i| plan::s(i, "id") == id).map_or_default(|i| plan::s(i, "title"));
        Some(ItemLeft { id, title, left_s })
    })
}

fn plan_label(f: &Follower) -> String {
    for t in f.tracks() {
        let Some(plan) = f.state(&t.st, None).and_then(|s| s["plan"].as_object().map(|_| s["plan"].clone())) else { continue };
        let first = plan["times"].as_array().into_iter().flatten().find_map(|t| plan::f(t, "starts_at"));
        let title = plan::s(&plan, "title");
        return match first {
            None => title,
            Some(at) => format!("{title} {}", f.zone().clock(at)).trim().to_owned(),
        };
    }
    String::new()
}

fn starts_at(f: &Follower) -> Option<f64> {
    let at = follower::now();
    f.tracks().iter().flat_map(|t| t.plan.iter().flat_map(|p| p["times"].as_array().cloned().unwrap_or_default())).filter(|t| t["type"] == "service").filter_map(|t| plan::f(&t, "starts_at")).filter(|s| *s > at).fold(None, |best: Option<f64>, s| Some(best.map_or(s, |b| b.min(s))))
}

fn service_times(f: &Follower, from: i64, to: i64) -> Vec<i64> {
    starts_in(f.tracks(), from, to)
}

/// The service starts in `[from, to)` of the service types `building` follows.
fn building_times(f: &Follower, building: &str, from: i64, to: i64) -> Vec<i64> {
    let types = settings::types_in(&f.settings(), building);
    starts_in(f.tracks().into_iter().filter(|t| types.contains(&t.st)), from, to)
}

fn starts_in<T: std::borrow::Borrow<follower::Track>>(tracks: impl IntoIterator<Item = T>, from: i64, to: i64) -> Vec<i64> {
    let mut out = Vec::new();
    for t in tracks {
        let t = t.borrow();
        for time in t.plan.iter().flat_map(|p| p["times"].as_array().cloned().unwrap_or_default()) {
            if time["type"] == "service" {
                if let Some(at) = plan::f(&time, "starts_at") {
                    let at = at as i64;
                    if from <= at && at < to {
                        out.push(at);
                    }
                }
            }
        }
    }
    out
}

/// Everyone scheduled on the followed plans, once each.
fn people(f: &Follower) -> Vec<Value> {
    let mut found: BTreeMap<String, Value> = BTreeMap::new();
    for t in f.tracks() {
        for m in &t.team {
            if !plan::s(m, "person").is_empty() && !plan::s(m, "name").is_empty() {
                found.insert(plan::s(m, "person"), json!({"id": m["person"], "name": m["name"]}));
            }
        }
    }
    found.into_values().collect()
}

/// Every team of the followed service types with its positions.
fn teams(f: &Follower) -> Vec<Value> {
    let mut found: Vec<Value> = Vec::new();
    for t in f.tracks() {
        for team in &t.catalog {
            let id = plan::s(team, "id");
            let at = found.iter().position(|x| plan::s(x, "id") == id);
            let mine = if let Some(i) = at { &mut found[i] } else {
                found.push(json!({"id": id, "name": team["name"], "positions": []}));
                found.last_mut().unwrap_or_else(|| unreachable!("just pushed"))
            };
            let known: Vec<String> = mine["positions"].as_array().into_iter().flatten().map(|p| plan::s(p, "id")).collect();
            for p in team["positions"].as_array().into_iter().flatten() {
                if !known.contains(&plan::s(p, "id")) {
                    if let Some(a) = mine["positions"].as_array_mut() {
                        a.push(p.clone());
                    }
                }
            }
        }
    }
    found
}
/// The application ID and secret a client was made for, and the client.
type Last = ((String, String), Arc<Client>);

/// One client for the token saved now, shared by everything that calls Planning Center (the follower, the pages, the signage sync and the other
/// modules' reads), so they all count against the same rate-limit window.
fn shared_client(net: relay_core::Net) -> MakeClient {
    let last: std::sync::Mutex<Option<Last>> = std::sync::Mutex::default();
    Arc::new(move |settings: &Value| {
        let token = (plan::s(settings, "app_id"), plan::s(settings, "secret"));
        let mut last = last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, client)) = last.as_ref().filter(|(t, _)| *t == token) {
            return Some(Arc::clone(client) as Arc<dyn Services>);
        }
        let client = Arc::new(Client::from_settings(&net, settings)?);
        *last = Some((token, Arc::clone(&client)));
        Some(client as Arc<dyn Services>)
    })
}


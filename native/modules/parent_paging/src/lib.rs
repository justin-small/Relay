//! Parent paging (`app/modules/parent_paging`, #220; ported in #681): a kids worker taps a child on their room's page, and the child's Planning Center
//! Check-Ins security code goes to a ProPresenter message for the audience screen. A module (#157): switched on and off at run time; while off it holds
//! no task and adds no route or page.
//!
//! It joins two other products and imports neither: the rooms and children come from Check-Ins through `plan.checkins` (Planning Center offers it while
//! it is on and has a token) and the code is shown through `propresenter.messages` (ProPresenter offers it while it is on). Both are asked at the moment
//! of need, so the order the modules came on in does not matter and nothing is paged while either is off.

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "parent_paging";

pub mod checkins;
mod commands;
pub mod pager;
pub mod panels;
pub mod routes;
pub mod settings;
pub mod web;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use axum::Router;
use relay_core::caps::{PanelPaging, PANEL_PAGING};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, HealthState, Host, Manifest, Module, Permission};
use serde_json::{json, Value};
use tokio::task::JoinHandle;

use crate::checkins::Cache;
use crate::pager::Pager;
use crate::routes::Ctx;

pub const MANIFEST: Manifest = Manifest {
    id: "parent_paging",
    name: "Parent paging",
    version: "1.0.0",
    summary: "Kids workers page a parent from their room's page: the child's Check-Ins security code goes to a ProPresenter message, never the child's name.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#parent-paging",
    uses: &["planning_center", "propresenter"],
    route_prefixes: &["/api/admin/parent-paging", "/paging"],
    renamed_from: "",
    section: "Crew",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "parent_paging.view", label: "See the parent pages that are up", group: "Parent paging", min_role: "viewer" },
    Permission { id: "parent_paging.control", label: "Show and clear parent pages", group: "Parent paging", min_role: "operator" },
    Permission { id: "parent_paging.manage", label: "Change the parent paging setup and the rooms' links", group: "Parent paging", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "parentpaging",
    title: "Parent paging",
    template: "admin.html",
    icon: r#"<path d="M8 2a3 3 0 0 1 3 3v2l1.5 3h-9L5 7V5a3 3 0 0 1 3-3zM6.5 12a1.5 1.5 0 0 0 3 0"/>"#,
    permission: "",
    tab_of: "",
}];

/// How often the worker looks for a page that has timed out, when nothing woke it sooner.
const ROUND: Duration = Duration::from_secs(5);

pub struct ParentPaging {
    ctx: OnceLock<Ctx>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Default for ParentPaging {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentPaging {
    pub fn new() -> Self {
        Self { ctx: OnceLock::new(), task: Mutex::new(None) }
    }

    pub fn pager(&self) -> Option<&Arc<Pager>> {
        self.ctx.get().map(|c| &c.pager)
    }
}

/// A health sentence that has a count in it, kept so the `&'static str` is made once (at most 41 rooms by 21 pages).
fn counted(rooms: usize, up: usize) -> &'static str {
    static SENTENCES: OnceLock<Mutex<HashMap<(usize, usize), &'static str>>> = OnceLock::new();
    let mut seen = SENTENCES.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner);
    seen.entry((rooms, up)).or_insert_with(|| {
        let s = format!("{rooms} room{}{}", if rooms == 1 { "" } else { "s" }, if up == 0 { String::new() } else { format!(", {up} page{} up", if up == 1 { "" } else { "s" }) });
        Box::leak(s.into_boxed_str())
    })
}

impl Module for ParentPaging {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn defaults(&self) -> Value {
        settings::defaults()
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn clean(&self, raw: &Value) -> Value {
        settings::clean_stored(raw)
    }

    fn public(&self, s: &Value) -> Value {
        settings::public(s)
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["parentpaging.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["parentpaging.css"]
    }

    /// The room pages list children's names: the operator (HTTPS) port only, never a plain-HTTP viewer port.
    fn panel_prefixes(&self) -> &'static [&'static str] {
        &["/paging"]
    }

    fn routes(&self) -> Router {
        match self.ctx.get() {
            Some(c) => routes::router(c.clone()),
            None => Router::new(),
        }
    }

    fn attach(&self, host: &Host) {
        let _ = self.ctx.set(Ctx { host: host.clone(), pager: Arc::new(Pager::new(host.clone())), cache: Arc::new(Cache::new(checkins::KIDS_CACHE)), pending: Arc::default() });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return Ok(()) };
            // A kids room's panel may offer this once there is a room (#313).
            let rooms = Arc::clone(&c.pager);
            host.provide(MANIFEST.id, PANEL_PAGING, Arc::new(PanelPaging(Box::new(move || rooms.settings()["rooms"].as_array().is_some_and(|r| !r.is_empty())))));
            let pager = Arc::clone(&c.pager);
            let worker = tokio::spawn(async move {
                loop {
                    pager.expire_at(pager::now());
                    pager.sync().await;
                    pager.woken(ROUND).await;
                }
            });
            if let Some(old) = self.task.lock().unwrap_or_else(PoisonError::into_inner).replace(worker) {
                old.abort();
            }
            commands::offer(&host, &c.pager);
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let task = self.task.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(t) = task {
                t.abort();
                let _ = t.await;
            }
            if let Some(c) = self.ctx.get() {
                c.host.withdraw_all(MANIFEST.id);
                c.pager.take_down().await;
                c.pager.reset();
                c.cache.clear();
                c.pending.clear();
            }
        })
    }

    fn has_test(&self) -> bool {
        true
    }

    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return json!({"ok": false, "detail": "Not running."}) };
            let Some(reads) = checkins::reads(&c.host) else { return json!({"ok": false, "detail": "Planning Center is not set up."}) };
            let rooms = match checkins::locations(&*reads.0).await {
                Ok(rooms) => rooms.len(),
                Err(e) => return json!({"ok": false, "detail": e.0}),
            };
            if let Err(e) = c.pager.check_message(&c.pager.settings()).await {
                return json!({"ok": false, "detail": e.sentence()});
            }
            json!({"ok": true, "detail": format!("Check-Ins has {rooms} room{}, and the ProPresenter message is ready.", if rooms == 1 { "" } else { "s" })})
        })
    }

    fn health(&self) -> Health {
        let Some(c) = self.ctx.get() else { return Health::idle() };
        match c.needs().as_slice() {
            ["Planning Center", "ProPresenter"] => return Health::new(HealthState::Warn, "Planning Center and ProPresenter are off, so nothing can be paged"),
            ["Planning Center"] => return Health::new(HealthState::Warn, "Planning Center is off, so nothing can be paged"),
            ["ProPresenter"] => return Health::new(HealthState::Warn, "ProPresenter is off, so nothing can be paged"),
            _ => {}
        }
        if !c.pager.error().is_empty() {
            return Health::new(HealthState::Warn, c.pager.error());
        }
        let rooms = c.pager.settings()["rooms"].as_array().map_or(0, Vec::len);
        if rooms == 0 {
            return Health::new(HealthState::Idle, "No rooms set up yet");
        }
        Health::new(HealthState::Ok, counted(rooms, c.pager.count()))
    }
}

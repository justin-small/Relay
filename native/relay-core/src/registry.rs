//! The module registry (#652): the list of modules compiled into the server, each switched on and off at run time.
//!
//! The registry is core. `relay-server` builds it from the list in its `modules.rs`; no crate other than the server names a
//! module crate. The switch lives in config.json at `modules.<id>.enabled`, exactly where Python keeps it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use axum::extract::{Request, State};
use axum::http::Method;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::Router;

use crate::access::Noted;
use crate::config::Config;
use crate::error::{AppError, ErrorCode};
use crate::finds;
use crate::screens::{ListenerPorts, LISTENER_PORTS};
use crate::module::{Health,Host, HealthState, Listener, Manifest, Module, TAB_PAGES};
use serde_json::{json, Value};

/// A listener of a module that is on.
#[derive(Clone, Debug)]
pub struct ActiveListener {
    pub module: &'static str,
    pub module_name: &'static str,
    pub listener: Listener,
    /// The port from the module's settings.
    pub port: u16,
}

/// The sidebar headings, in order (`NAV_SECTIONS` in `app/modules/__init__.py`). A module whose section is not here is under "Modules".
pub const NAV_SECTIONS: [&str; 6] = ["Show", "Crew", "Screens", "Sound", "Building", "Modules"];

/// What the admin page needs from the modules that are on, for one signed-in user (Python's `admin_nav`, `admin_tabs`,
/// `admin_scripts` and `admin_styles`), as the JSON `admin.html` is rendered with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AdminView {
    /// One sidebar entry per module with a page the user may see, in `NAV_SECTIONS` order.
    pub nav: Vec<Value>,
    /// `{core page id: [tab, ...]}`.
    pub tabs: BTreeMap<String, Vec<Value>>,
    /// `<module id>/<file>` for each script of a module with a page the user may see.
    pub scripts: Vec<String>,
    pub styles: Vec<String>,
}

pub fn health_word(state: HealthState) -> &'static str {
    match state {
        HealthState::Ok => "ok",
        HealthState::Warn => "warn",
        HealthState::Error => "error",
        HealthState::Idle => "idle",
    }
}

pub struct Registry {
    modules: Vec<Arc<dyn Module>>,
    config: Arc<Config>,
    host: Host,
    running: Mutex<BTreeSet<&'static str>>,
    /// One lock per module, held while it starts or stops, so two switches of one module never overlap.
    switching: BTreeMap<&'static str, tokio::sync::Mutex<()>>,
    /// What a module that did not start said about why, until it is switched again.
    failed: Mutex<BTreeMap<&'static str, Health>>,
}

/// The longest a module's `start` and `stop` are waited for.
const START_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);
const STOP_LIMIT: std::time::Duration = std::time::Duration::from_secs(20);
const NOT_STARTED: &str = "Did not start. Switch it off and on to try again, or check the Relay log.";

/// An id is 2 to 32 lowercase letters, digits and underscores, starting with a letter (Python's `_ID_RE`).
pub fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    (2..=32).contains(&b.len()) && b[0].is_ascii_lowercase() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

impl Registry {
    pub fn new(config: Arc<Config>, host: Host) -> Self {
        host.default_store(&config);
        Self { modules: Vec::new(), config, host, running: Mutex::default(), failed: Mutex::default(), switching: BTreeMap::new() }
    }

    /// Add a module. Fails on a bad or repeated id, or a route prefix that is not a path.
    pub fn register(&mut self, module: Arc<dyn Module>) -> Result<(), AppError> {
        let m = module.manifest();
        if !valid_id(m.id) {
            return Err(AppError::new(ErrorCode::Internal).because(format!("module id {:?} is not valid", m.id)));
        }
        if self.modules.iter().any(|o| o.manifest().id == m.id) {
            return Err(AppError::new(ErrorCode::Internal).because(format!("module id {:?} is registered twice", m.id)));
        }
        if m.route_prefixes.iter().any(|p| !p.starts_with('/')) {
            return Err(AppError::new(ErrorCode::Internal).because(format!("module {:?} has a route prefix that is not a path", m.id)));
        }
        for field in module.secret_settings() {
            self.host.add_secret(m.settings_key, field);
        }
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| module.attach(&self.host))).is_err() {
            tracing::error!(module = m.id, "module stopped with a fault while being set up");
            self.host.withdraw_all(m.id);
        }
        self.switching.insert(m.id, tokio::sync::Mutex::default());
        self.modules.push(module);
        Ok(())
    }

    /// The modules, in the order they were registered.
    pub fn modules(&self) -> &[Arc<dyn Module>] {
        &self.modules
    }

    pub fn config(&self) -> &Arc<Config> {
        &self.config
    }

    /// A running module's own connection test, `None` for one that is off or has none.
    pub async fn test_of(&self, id: &str) -> Option<serde_json::Value> {
        let module = self.find(id).filter(|m| m.has_test() && self.enabled(id))?;
        Some(module.test().await)
    }

    pub fn ids(&self) -> Vec<&'static str> {
        self.modules.iter().map(|m| m.manifest().id).collect()
    }

    pub fn enabled(&self, id: &str) -> bool {
        self.config.module_enabled(id)
    }

    pub fn running(&self, id: &str) -> bool {
        self.running.lock().is_ok_and(|r| r.contains(id))
    }

    fn find(&self, id: &str) -> Option<&Arc<dyn Module>> {
        self.modules.iter().find(|m| m.manifest().id == id)
    }

    /// Give every module without a saved switch one (`ModuleRegistry.clean_config`): on when its integration was already set
    /// up, so an upgraded or imported install changes nothing; off on a new one. A renamed module keeps the switch saved under
    /// its old id.
    pub fn write_missing_switches(&self) -> Result<(), AppError> {
        self.config.reload()?;
        let missing: Vec<(&str, bool)> = self
            .modules
            .iter()
            .filter(|module| self.config.switch(module.manifest().id).is_none())
            .map(|module| {
                let m = module.manifest();
                let old = (!m.renamed_from.is_empty()).then(|| self.config.switch(m.renamed_from)).flatten();
                let on = old.unwrap_or_else(|| module.configured(&module.clean(&self.host.settings(m.settings_key).unwrap_or_else(|| module.defaults()))));
                (m.id, on)
            })
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        self.config.update(|root| {
            let switches = root.entry("modules").or_insert_with(|| json!({}));
            if !switches.is_object() {
                *switches = json!({});
            }
            for (id, on) in missing {
                switches[id] = json!({"enabled": on});
            }
        })
    }

    /// Wait for any start or stop of this module to finish, and hold off the next.
    async fn switching(&self, id: &str) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        Some(self.switching.get(id)?.lock().await)
    }

    /// Switch a module on or off now, and remember the choice in config.json.
    pub async fn set_enabled(&self, id: &str, on: bool) -> Result<(), AppError> {
        let module = self.find(id).ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
        let _held = self.switching(id).await;
        self.config.set_module_enabled(id, on)?;
        if on {
            self.start_one(module).await
        } else {
            self.stop_one(module).await;
            Ok(())
        }
    }

    async fn start_one(&self, module: &Arc<dyn Module>) -> Result<(), AppError> {
        let m = module.manifest();
        if self.running(m.id) {
            return Ok(());
        }
        let settings = module.clean(&self.host.settings(m.settings_key).unwrap_or_else(|| module.defaults()));
        self.forget_failure(m.id);
        // On a task of its own with a limit, so a module that panics or never answers holds up no other.
        let (starting, host) = (Arc::clone(module), self.host.clone());
        let mut task = tokio::spawn(async move { starting.start(host, settings).await });
        let started = match tokio::time::timeout(START_LIMIT, &mut task).await {
            Ok(Ok(done)) => done,
            Ok(Err(_)) => Err(AppError::new(ErrorCode::Internal).because("the module stopped with a fault while starting")),
            Err(_) => {
                task.abort();
                Err(AppError::new(ErrorCode::Unavailable).because("the module took too long to start"))
            }
        };
        if let Err(e) = started {
            // Its own words about why, asked before the clean-up takes them away.
            let said = module.health();
            let said = if said.state == HealthState::Error || said.state == HealthState::Warn { said } else { Health::new(HealthState::Error, NOT_STARTED) };
            if let Ok(mut failed) = self.failed.lock() {
                failed.insert(m.id, said);
            }
            self.stop_and_withdraw(module).await;
            return Err(e);
        }
        if let Ok(mut r) = self.running.lock() {
            r.insert(m.id);
        }
        tracing::info!(module = m.id, "module started");
        Ok(())
    }

    fn forget_failure(&self, id: &str) {
        if let Ok(mut failed) = self.failed.lock() {
            failed.remove(id);
        }
    }

    async fn stop_and_withdraw(&self, module: &Arc<dyn Module>) {
        let id = module.manifest().id;
        let stopping = Arc::clone(module);
        let mut task = tokio::spawn(async move { stopping.stop().await });
        match tokio::time::timeout(STOP_LIMIT, &mut task).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => tracing::error!(module = id, "module stopped with a fault"),
            Err(_) => {
                task.abort();
                tracing::error!(module = id, "module took too long to stop");
            }
        }
        // Whatever it still offers or listens for goes too: `detach` only runs when Relay stops.
        self.host.withdraw_all(id);
    }

    async fn stop_one(&self, module: &Arc<dyn Module>) {
        let id = module.manifest().id;
        let was = self.running.lock().is_ok_and(|mut r| r.remove(id));
        self.forget_failure(id);
        if was {
            self.stop_and_withdraw(module).await;
            tracing::info!(module = id, "module stopped");
        }
    }

    /// Start every module that is on. One that fails to start is logged and left stopped; the rest still start.
    pub async fn start_enabled(&self) {
        for module in &self.modules {
            let _held = self.switching(module.manifest().id).await;
            if self.enabled(module.manifest().id) {
                if let Err(e) = self.start_one(module).await {
                    tracing::error!(module = module.manifest().id, "module did not start: {e}");
                }
            }
        }
    }

    /// Stop every running module, in reverse order of registration, and detach them all.
    pub async fn stop_all(&self) {
        for module in self.modules.iter().rev() {
            let _held = self.switching(module.manifest().id).await;
            self.stop_one(module).await;
            module.detach(&self.host);
            self.host.withdraw_all(module.manifest().id);
        }
    }

    /// Every module's routes in one router. A route answers 404 while its module is off (Python's `require_enabled`).
    pub fn routes(self: &Arc<Self>) -> Router {
        let mut app = Router::new();
        for module in &self.modules {
            let id = module.manifest().id;
            let gated = module
                .routes()
                .layer(middleware::from_fn_with_state(self.host.clone(), audit_changes))
                .layer(middleware::from_fn_with_state(Arc::clone(self), allow_microphone))
                .layer(middleware::from_fn_with_state((Arc::clone(self), id), require_enabled));
            app = app.merge(gated);
            if module.has_test() {
                let route = axum::routing::post(module_test).with_state((Arc::clone(self), id));
                app = app.route(&format!("/api/admin/modules/{id}/test"), crate::gate::gate(&self.host, "modules.manage", route));
            }
        }
        app
    }

    /// A module's health as the operator sees it: its own, led by the sentence of a traffic class whose chosen network port cannot be used
    /// (`ModuleRegistry.health`), so no module writes that sentence itself. "Off" while it is switched off.
    fn health_of(&self, module: &Arc<dyn Module>) -> Health {
        if !self.enabled(module.manifest().id) {
            return Health::new(HealthState::Idle, "Off");
        }
        let failed = self.failed.lock().ok().and_then(|f| f.get(module.manifest().id).map(|h| Health::owned(h.state, h.detail.to_string())));
        let health = failed.unwrap_or_else(|| module.health());
        let mut problem = module.traffic().iter().map(|t| self.host.net().problem(t.id)).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
        // A module with a port of its own that is not open (switched on after Relay started, say) looks ready and is not.
        let closed = self.host.using::<ListenerPorts>(LISTENER_PORTS).is_some_and(|ports| {
            module.listeners().iter().any(|l| (ports.0)(&format!("{}.{}", module.manifest().id, l.name)).is_none())
        });
        if closed && !health.detail.contains("estart") {
            problem = [problem.as_str(), "Its own port is not open: restart Relay."].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        }
        if problem.is_empty() {
            return health;
        }
        let state = if health.state == HealthState::Error { HealthState::Error } else { HealthState::Warn };
        let detail = [problem.as_str(), health.detail.as_ref()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        Health::owned(state, detail)
    }

    /// The modules that are on and in trouble: id, name and the sentence that says why.
    #[must_use]
    pub fn failing(&self) -> Vec<(&'static str, &'static str, String)> {
        self.active()
            .filter_map(|m| {
                let health = self.health_of(m);
                (health.state == HealthState::Error).then(|| (m.manifest().id, m.manifest().name, health.detail.to_string()))
            })
            .collect()
    }

    /// What changed since the look that left `down`: `(true, name)` for a module that has stopped working, `(false, name)` for one that
    /// works again. A module switched off has not recovered, so it is only forgotten.
    pub fn health_changes(&self, down: &mut BTreeMap<&'static str, &'static str>) -> Vec<(bool, &'static str)> {
        let now: BTreeMap<_, _> = self.failing().into_iter().map(|(id, name, _)| (id, name)).collect();
        let mut out: Vec<_> = now.iter().filter(|(id, _)| !down.contains_key(*id)).map(|(_, name)| (true, *name)).collect();
        out.extend(down.iter().filter(|(id, _)| !now.contains_key(*id) && self.enabled(id)).map(|(_, name)| (false, *name)));
        *down = now;
        out
    }

    fn live(&self) -> impl Iterator<Item = &Arc<dyn Module>> {
        self.active().filter(|m| self.running(m.manifest().id))
    }

    /// `{module id: health word}` for the modules that are running, for the sidebar's dots (`health_states`). The sentence stays out: the
    /// status goes to every admin page.
    pub fn health_states(&self) -> serde_json::Map<String, Value> {
        self.live().map(|m| (m.manifest().id.to_owned(), json!(health_word(self.health_of(m).state)))).collect()
    }

    /// What the running modules add to the status (`ModuleRegistry.status`).
    pub fn status(&self) -> serde_json::Map<String, Value> {
        self.live().flat_map(|m| m.status()).collect()
    }

    /// The running modules' top-bar pills (`ModuleRegistry.pills`).
    pub fn pills(&self) -> Vec<Value> {
        self.live().flat_map(|m| m.pills()).collect()
    }

    /// Tell a running module its network route changed (`Module.network_changed`). Nothing for one that is not running.
    pub fn network_changed(&self, id: &str) {
        if self.running(id) {
            if let Some(m) = self.find(id) {
                m.network_changed();
            }
        }
    }

    /// The feed `name` of whichever module owns it, while that module is on. `None` for an unknown feed, a module that is off, or one that refuses.
    pub fn stream(&self, name: &str, query: &BTreeMap<String, String>, headers: &axum::http::HeaderMap) -> Option<Response> {
        let module = self.modules.iter().find(|m| m.streams().contains(&name))?;
        if !self.enabled(module.manifest().id) {
            return None;
        }
        module.stream(name, query, headers)
    }

    /// True while a module that is on owns the feed `name` (`name in modules.streams()` in Python).
    pub fn offers_stream(&self, name: &str) -> bool {
        self.modules.iter().any(|m| m.streams().contains(&name) && self.enabled(m.manifest().id))
    }

    /// Every feed name a module owns, on or off.
    pub fn stream_names(&self) -> Vec<&'static str> {
        self.modules.iter().flat_map(|m| m.streams().iter().copied()).collect()
    }

    /// Each listener of the modules that are on, with the port from the module's settings (Python's `modules.listeners()`).
    pub fn listeners(&self) -> Vec<ActiveListener> {
        let mut out = Vec::new();
        for module in &self.modules {
            let m = module.manifest();
            if !self.enabled(m.id) {
                continue;
            }
            let settings = module.clean(&self.config.settings(m.settings_key).unwrap_or_else(|| module.defaults()));
            for listener in module.listeners() {
                let port = listener.port(&settings);
                out.push(ActiveListener { module: m.id, module_name: m.name, listener, port });
            }
        }
        out
    }

    /// The extra host names of the modules that are on (`Module::hosts`).
    pub fn hosts(&self) -> Vec<String> {
        let mut out = Vec::new();
        for module in &self.modules {
            let m = module.manifest();
            if self.enabled(m.id) {
                let settings = module.clean(&self.config.settings(m.settings_key).unwrap_or_else(|| module.defaults()));
                out.extend(module.hosts(&settings));
            }
        }
        out
    }

    /// The module whose routes `path` is under, by the longest of its prefixes, whether it is on or not.
    pub fn owner_of(&self, path: &str) -> Option<&Manifest> {
        let under = |prefix: &str| path.strip_prefix(prefix).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        self.modules
            .iter()
            .flat_map(|m| m.manifest().route_prefixes.iter().map(move |p| (*p, m.manifest())))
            .filter(|(prefix, _)| under(prefix))
            .max_by_key(|(prefix, _)| prefix.len())
            .map(|(_, manifest)| manifest)
    }

    /// Every path prefix a module serves only on a listener of its own, whether the module is on or not.
    pub fn listener_prefixes(&self) -> Vec<String> {
        self.modules.iter().flat_map(|m| m.listeners()).flat_map(|l| l.prefixes.iter().map(|p| (*p).to_owned())).collect()
    }

    /// The admin pages, scripts and styles of the modules that are on, for a user who holds the permissions `can` says yes to.
    /// A module with no page the user may see adds nothing, so a sidebar entry exists only for someone who may open it.
    pub fn admin_view(&self, can: &dyn Fn(&str) -> bool) -> AdminView {
        let mut view = AdminView::default();
        // By module id, whatever order they were registered in: the sidebar within a heading, the tabs, the scripts and the styles.
        let mut modules: Vec<_> = self.modules.iter().collect();
        modules.sort_by_key(|module| module.manifest().id);
        for module in modules {
            let m = module.manifest();
            if !self.enabled(m.id) {
                continue;
            }
            let pages = module.admin_pages();
            let perm = |p: &crate::module::AdminPage| if p.permission.is_empty() { format!("{}.view", m.id) } else { p.permission.to_owned() };
            let allowed: Vec<_> = pages.iter().filter(|p| can(&perm(p))).collect();
            let page_json = |p: &crate::module::AdminPage| {
                json!({"id": p.id, "title": p.title, "icon": p.icon, "template": format!("{}/{}", m.id, p.template),
                       "module": m.name, "version": m.version, "guide": m.guide})
            };
            let entries: Vec<Value> = allowed.iter().filter(|p| p.tab_of.is_empty()).map(|p| page_json(p)).collect();
            for p in allowed.iter().filter(|p| TAB_PAGES.contains(&p.tab_of)) {
                view.tabs.entry(p.tab_of.to_owned()).or_default().push(json!({
                    "id": p.id, "title": p.title, "template": format!("{}/{}", m.id, p.template), "module": m.name,
                    "module_id": m.id, "version": m.version, "guide": m.guide}));
            }
            if !entries.is_empty() {
                let health = self.health_of(module);
                let section = if NAV_SECTIONS.contains(&m.section) { m.section } else { "Modules" };
                view.nav.push(json!({"id": m.id, "name": m.name, "section": section, "icon": entries[0]["icon"],
                    "health": health_word(health.state), "detail": health.detail, "pages": entries, "tabbed": module.admin_tabbed()}));
            }
            let sees_module = if pages.is_empty() { can(&format!("{}.view", m.id)) } else { !allowed.is_empty() };
            if sees_module {
                view.scripts.extend(module.admin_scripts().iter().map(|s| format!("{}/{s}", m.id)));
                view.styles.extend(module.admin_styles().iter().map(|s| format!("{}/{s}", m.id)));
            }
        }
        view.nav.sort_by_key(|e| NAV_SECTIONS.iter().position(|s| Some(*s) == e["section"].as_str()));
        view
    }

    /// One module as the Modules page lists it (`modules.describe`), or `None` when there is no such module.
    pub fn describe(&self, id: &str) -> Option<Value> {
        let module = self.find(id)?;
        let m = module.manifest();
        let on = self.enabled(m.id);
        let health = self.health_of(module);
        let uses: Vec<Value> = m.uses.iter().map(|u| json!({"id": u, "name": self.find(u).map_or(*u, |o| o.manifest().name), "enabled": self.enabled(u)})).collect();
        Some(json!({
            "id": m.id, "name": m.name, "version": m.version, "summary": m.summary, "guide": m.guide, "uses": uses, "enabled": on,
            "health": {"state": health_word(health.state), "detail": health.detail},
            "pages": module.admin_pages().iter().map(|p| json!({"id": p.id, "title": p.title})).collect::<Vec<_>>(),
            "has_test": module.has_test(),
        }))
    }

    /// The home-page links of the modules that are on that a user who holds the permissions `can` says yes to may use (`user_nav`):
    /// `[{"title", "note", "path"}]`.
    pub fn user_nav(&self, can: &dyn Fn(&str) -> bool) -> Vec<Value> {
        self.active()
            .flat_map(|m| m.user_pages())
            .filter(|p| can(p.permission))
            .map(|p| json!({"title": p.title, "note": p.note, "path": p.path}))
            .collect()
    }

    /// The crew-page tabs of the modules that are on that the user may use (`crew_nav`): `[{"id", "title", "template"}]`.
    pub fn crew_nav(&self, can: &dyn Fn(&str) -> bool) -> Vec<Value> {
        self.active()
            .flat_map(|m| m.crew_tabs().iter().map(move |t| (m.manifest().id, t)))
            .filter(|(_, t)| can(t.permission))
            .map(|(id, t)| json!({"id": t.id, "title": t.title, "template": format!("{id}/{}", t.template)}))
            .collect()
    }

    /// `<module id>/<file>` for each script of a module that is on and has a crew tab the user may use (`crew_scripts`).
    pub fn crew_scripts(&self, can: &dyn Fn(&str) -> bool) -> Vec<String> {
        self.crew_files(can, super::module::Module::crew_scripts)
    }

    /// The same for stylesheets (`crew_styles`).
    pub fn crew_styles(&self, can: &dyn Fn(&str) -> bool) -> Vec<String> {
        self.crew_files(can, super::module::Module::crew_styles)
    }

    fn crew_files(&self, can: &dyn Fn(&str) -> bool, pick: fn(&dyn Module) -> &'static [&'static str]) -> Vec<String> {
        self.active()
            .filter(|m| m.crew_tabs().iter().any(|t| can(t.permission)))
            .flat_map(|m| pick(m.as_ref()).iter().map(move |f| format!("{}/{f}", m.manifest().id)))
            .collect()
    }

    /// The path prefixes the modules that are on answer on the HTTPS operator port only (`panel_prefixes`).
    pub fn panel_prefixes(&self) -> Vec<&'static str> {
        self.active().flat_map(|m| m.panel_prefixes().iter().copied()).collect()
    }

    /// Every path prefix a module answers on the HTTPS operator port only, whether the module is on or not (the server's port gate is made once).
    pub fn all_panel_prefixes(&self) -> Vec<String> {
        self.modules.iter().flat_map(|m| m.panel_prefixes().iter().map(|p| (*p).to_owned())).collect()
    }

    /// What the modules that are on let `caller` reach from outside (`outside_routes`).
    pub fn outside_routes(&self, caller: &crate::access::Caller) -> Vec<(&'static str, &'static str)> {
        self.active().flat_map(|m| m.outside_routes(caller).iter().copied()).collect()
    }

    /// The page paths of the modules that are on that may use the location (`geolocation_pages`).
    pub fn geolocation_pages(&self) -> Vec<&'static str> {
        self.active().flat_map(|m| m.geolocation_pages().iter().copied()).collect()
    }

    /// The page paths of the modules that are on that may use the microphone (`microphone_pages`).
    pub fn microphone_pages(&self) -> Vec<&'static str> {
        self.active().flat_map(|m| m.microphone_pages().iter().copied()).collect()
    }

    fn active(&self) -> impl Iterator<Item = &Arc<dyn Module>> {
        self.modules.iter().filter(|m| self.enabled(m.manifest().id))
    }

    /// Which modules are on, for a status read: `id -> (enabled, running)`.
    pub fn states(&self) -> BTreeMap<&'static str, (bool, bool)> {
        self.ids().into_iter().map(|id| (id, (self.enabled(id), self.running(id)))).collect()
    }
}

impl Registry {
    fn settings_to_add_to(&self, module: &Arc<dyn Module>) -> Value {
        finds::settings_to_add_to(module.as_ref(), &self.host.settings(module.manifest().settings_key).unwrap_or_else(|| module.defaults()))
    }
}

impl finds::Finds for Registry {
    fn known(&self) -> Vec<finds::Known> {
        self.modules
            .iter()
            .filter(|m| !m.signs().is_empty())
            .map(|m| finds::Known { module: m.manifest().id, name: m.manifest().name, enabled: self.enabled(m.manifest().id), signs: m.signs() })
            .collect()
    }

    fn holds(&self, module: &str, names: &[String]) -> bool {
        self.find(module).is_some_and(|m| finds::mentions(&self.settings_to_add_to(m), names))
    }

    fn adopt(&self, module: &str, found: &finds::Found) -> Result<finds::Adopt, &'static str> {
        let module = self.find(module).ok_or("That module is not in this version of Relay.")?;
        module.adopt(&self.settings_to_add_to(module), found)
    }
}

/// `POST /api/admin/modules/<id>/test`: the module's own connection test, as the app answers it (409 while the module is off).
async fn module_test(State((registry, id)): State<(Arc<Registry>, &'static str)>) -> Response {
    if !registry.enabled(id) {
        return (axum::http::StatusCode::CONFLICT, axum::Json(json!({"ok": false, "detail": "Switch the module on first."}))).into_response();
    }
    let Some(module) = registry.find(id) else { return AppError::new(ErrorCode::NotFound).into_response() };
    let got = module.test().await;
    axum::Json(json!({"ok": got["ok"] == json!(true), "detail": got["detail"].as_str().unwrap_or("")})).into_response()
}

/// What a page that may talk is allowed. Every other page keeps the server's policy, which refuses the microphone: the gate leaves a header that is
/// already there.
pub const MICROPHONE_POLICY: &str = "camera=(), microphone=(self), geolocation=(), payment=(), usb=(), serial=()";

async fn allow_microphone(State(registry): State<Arc<Registry>>, request: Request, next: Next) -> Response {
    let talks = registry.microphone_pages().contains(&request.uri().path());
    let mut response = next.run(request).await;
    if talks {
        response.headers_mut().insert("permissions-policy", axum::http::HeaderValue::from_static(MICROPHONE_POLICY));
    }
    response
}

/// Every successful change through a module's `/api/admin` route goes in the audit log, whether or not its handler says so in words.
async fn audit_changes(State(host): State<Host>, request: Request, next: Next) -> Response {
    let changes = [Method::POST, Method::PUT, Method::PATCH, Method::DELETE].contains(request.method()) && request.uri().path().starts_with("/api/admin/");
    if !changes {
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    let noted = Noted::default();
    parts.extensions.insert(noted.clone());
    let asked = parts.clone();
    let response = next.run(Request::from_parts(parts, body)).await;
    if response.status().is_success() && !noted.is_set() {
        let (method, path) = (asked.method.as_str(), asked.uri.path());
        host.note(&asked, "api.change", &format!("{method} {path}"), "", Some(json!({"method": method, "path": path}))).await;
    }
    response
}

async fn require_enabled(State((registry, id)): State<(Arc<Registry>, &'static str)>, request: Request, next: Next) -> Response {
    if registry.enabled(id) {
        next.run(request).await
    } else {
        AppError::new(ErrorCode::NotFound).into_response()
    }
}

//! The module trait (#652). Python's `Module` (`app/modules/__init__.py`, `docs/modules.md`) in Rust: a manifest, settings,
//! routes, listeners, `attach`/`detach` and `start`/`stop`, switched on and off at run time.
//!
//! What a module is allowed to do, and what the registry guarantees:
//!
//! * `attach` runs once at startup (even while the module is off): offer what the module provides by name
//!   (`Host::provide`), and nothing that runs. `detach` undoes it.
//! * `start` runs only while the module is on, and every background task it spawns ends when `stop` returns or the
//!   [`Shutdown`] is set. A module that is off carries no code path: its routes answer 404 (the registry wraps them), it
//!   adds nothing to a status, and `start` is never called.
//! * It reaches another module only through `Host::using`, which gives `None` while that module is off or has not
//!   provided the name. A module crate never depends on another module crate.

use std::any::Any;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use axum::Router;
use serde_json::Value;

use crate::future::BoxFuture;
use crate::error::AppError;
use crate::access::{Authorizer, Permission};
use crate::net::Net;
use crate::store::SettingsStore;
use crate::shutdown::Shutdown;


/// What a module is. `id` is its crate's name without the `relay-module-` prefix and its key under config `"modules"`.
#[derive(Clone, Debug)]
pub struct Manifest {
    pub id: &'static str,
    pub name: &'static str,
    /// `major.minor.patch`; bumped when the module changes.
    pub version: &'static str,
    pub summary: &'static str,
    /// The config.json key holding the module's own settings (where Python keeps them, so an upgrade moves no data).
    pub settings_key: &'static str,
    /// A README anchor or a docs/ path, shown next to the settings.
    pub guide: &'static str,
    /// Other modules this one does more with when they are on too. It never imports them; it asks `Host::using`.
    pub uses: &'static [&'static str],
    /// Every route the module adds is under one of these.
    pub route_prefixes: &'static [&'static str],
    /// The id this module had before it was renamed: settings, switch and routes saved under it move on load (#432).
    pub renamed_from: &'static str,
    /// The admin sidebar heading it is listed under; empty is "Modules".
    pub section: &'static str,
}

/// A kind of traffic the module sends that can be routed to its own network port (`netroute.Traffic`). The id is the module's id, or
/// starts with `<id>.`.
#[derive(Clone, Copy, Debug)]
pub struct Traffic {
    pub id: &'static str,
    pub label: &'static str,
    /// Audio or video: with its port missing it is not run, so it never ends up on another network unasked.
    pub media: bool,
    /// Needs a port no other exclusive class is routed to.
    pub exclusive: bool,
}

/// A page the module adds to the admin panel, shown only while the module is on (Python's `AdminPage`, #719).
#[derive(Clone, Copy, Debug)]
pub struct AdminPage {
    /// The `#hash` and `data-page` name; unique across Relay.
    pub id: &'static str,
    /// The nav label.
    pub title: &'static str,
    /// A template in the module's `templates/` folder, rendered as `<module id>/<template>`.
    pub template: &'static str,
    /// Inner SVG for the 16x16 nav icon; the module's sidebar entry uses its first page's.
    pub icon: &'static str,
    /// The permission needed to see the page; empty is `<module id>.view`.
    pub permission: &'static str,
    /// A core page this one is a tab of instead of a sidebar entry (`"network"` or `"signage"`, [`TAB_PAGES`]); empty is none.
    pub tab_of: &'static str,
}

/// A feature a module offers outside the admin panel, listed on the home page of a signed-in user who holds `permission`, while the
/// module is on (Python's `UserPage`, #175). The route behind `path` checks the permission itself; the list only tidies the screen.
#[derive(Clone, Copy, Debug)]
pub struct UserPage {
    /// The link's name on the home page.
    pub title: &'static str,
    /// The module's own page; starts with one of its `route_prefixes`.
    pub path: &'static str,
    /// One of the module's own permissions.
    pub permission: &'static str,
    /// One line under the title: what it is for.
    pub note: &'static str,
}

/// A tab the module adds to the crew page (`/crew`), shown to a signed-in user who holds `permission`, while the module is on (Python's
/// `CrewTab`, #226). Its template is rendered inside the tab's panel and the module's `crew_scripts` run on the page.
#[derive(Clone, Copy, Debug)]
pub struct CrewTab {
    /// Unique across Relay; the `#hash` of the tab.
    pub id: &'static str,
    pub title: &'static str,
    /// A template in the module's `templates/` folder.
    pub template: &'static str,
    /// One of the module's own permissions.
    pub permission: &'static str,
}

/// The core pages that take a module's page as a tab.
pub const TAB_PAGES: &[&str] = &["network", "signage"];

/// A plain-HTTP port of the module's own (#205): only its routes under `prefixes` answer on it.
#[derive(Clone, Debug)]
pub struct Listener {
    pub name: &'static str,
    pub label: &'static str,
    pub port_setting: &'static str,
    pub default_port: u16,
    pub prefixes: &'static [&'static str],
    /// The traffic class whose network port it listens on (`relay-server`'s `netroute`): a core class (`"viewers"`, `"crew"`)
    /// or one the module declares. Unrouted, it listens on every interface as before. Python's default is `"viewers"`.
    pub traffic: &'static str,
}

impl Listener {
    /// The port to open: the module's setting `port_setting`, or `default_port` when it is missing or not a port.
    pub fn port(&self, settings: &Value) -> u16 {
        settings
            .get(self.port_setting)
            .and_then(Value::as_u64)
            .filter(|p| (1..=65535).contains(p))
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(self.default_port)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealthState {
    Ok,
    Warn,
    Error,
    Idle,
}

#[derive(Clone, Debug)]
pub struct Health {
    pub state: HealthState,
    /// A sentence the module wrote (a fixed one, or one with a count in it), never an error's text.
    pub detail: std::borrow::Cow<'static, str>,
}

impl Health {
    pub const fn new(state: HealthState, detail: &'static str) -> Self {
        Self { state, detail: std::borrow::Cow::Borrowed(detail) }
    }
    /// With a sentence built at run time (a count). Still the module's own words, never an error's text.
    pub fn owned(state: HealthState, detail: String) -> Self {
        Self { state, detail: std::borrow::Cow::Owned(detail) }
    }
    pub const fn idle() -> Self {
        Self::new(HealthState::Idle, "")
    }
}

type Provided = Arc<Mutex<BTreeMap<String, (String, Arc<dyn Any + Send + Sync>)>>>;

/// Called by [`Host::announce`] with the event's argument (`""` when it has none).
pub type Hear = Arc<dyn Fn(&str) + Send + Sync>;

/// `(owner, topic, listener)`: who listens to what (Python's `modules.listen`).
type Heard = Arc<Mutex<Vec<(String, String, Hear)>>>;

/// What core hands a module: where it asks for other modules' capabilities and offers its own, and the shutdown signal.
/// The port the viewer pages are served on, known once the server has opened it. The server keeps one handle and sets it; the
/// [`Host`] it was given to reads it.
#[derive(Clone, Default)]
pub struct ViewerPort(Arc<AtomicU16>);

impl ViewerPort {
    pub fn set(&self, port: u16) {
        self.0.store(port, Ordering::Relaxed);
    }

    pub fn get(&self) -> u16 {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Clone)]
pub struct Host {
    shared: Provided,
    heard: Heard,
    pub shutdown: Shutdown,
    net: Net,
    store: Arc<OnceLock<Arc<dyn SettingsStore>>>,
    authorizer: Arc<OnceLock<Arc<dyn Authorizer>>>,
    viewer_port: ViewerPort,
}

impl Host {
    pub fn new(shutdown: Shutdown) -> Self {
        Self { shared: Arc::default(), heard: Arc::default(), shutdown, net: Net::unrouted(), store: Arc::default(), authorizer: Arc::default(), viewer_port: ViewerPort::default() }
    }

    /// The port the viewer pages are served on right now (`serving.viewer_port`), 0 until the server has opened it.
    pub fn viewer_port(&self) -> u16 {
        self.viewer_port.get()
    }

    /// Read the viewer port from `port`, which the server sets.
    pub fn with_viewer_port(mut self, port: ViewerPort) -> Self {
        self.viewer_port = port;
        self
    }

    /// Open and seal module secrets with the server's store (built before the registry, so it is in place for `attach`).
    pub fn with_store(self, store: Arc<dyn SettingsStore>) -> Self {
        let _ = self.store.set(store);
        self
    }

    /// The store used when the server gave none: settings as stored on disk. Called by `Registry::new`.
    pub(crate) fn default_store(&self, config: &Arc<crate::config::Config>) {
        let _ = self.store.set(Arc::new(crate::store::PlainStore(Arc::clone(config))));
    }

    /// The server hands over its accounts once they exist; until then every gated route answers 401.
    pub fn set_authorizer(&self, authorizer: Arc<dyn Authorizer>) {
        let _ = self.authorizer.set(authorizer);
    }

    pub fn authorizer(&self) -> Option<Arc<dyn Authorizer>> {
        self.authorizer.get().cloned()
    }

    /// Write an audit entry for the caller of `request` (the accounts decide who that is). A request nobody signed in for writes nothing.
    pub async fn note(&self, request: &axum::http::request::Parts, action: &str, summary: &str, target: &str, detail: Option<Value>) {
        if let Some(a) = self.authorizer() {
            if let Some(noted) = request.extensions.get::<crate::access::Noted>() {
                noted.set();
            }
            a.note(request, action, summary, target, detail).await;
        }
    }

    /// The name of whoever made `request`, for a module's own history (`None` when nobody is known).
    /// The signed-in account behind a request, or `None` (`request.state.user`).
    pub async fn caller(&self, request: &axum::http::request::Parts) -> Option<crate::access::Caller> {
        self.authorizer()?.caller(request).await
    }

    /// The browser sign-in behind a request: the account's id and the session's key (`Authorizer::session`).
    pub async fn session(&self, request: &axum::http::request::Parts) -> Option<(i64, String)> {
        self.authorizer()?.session(request).await
    }

    /// Change an account's display name as whoever made `request`.
    pub async fn rename_user(&self, request: &axum::http::request::Parts, user_id: i64, name: &str) -> Result<(), &'static str> {
        match self.authorizer() {
            Some(a) => a.rename_user(request, user_id, name).await,
            None => Err("You cannot change that account's name."),
        }
    }

    /// Whether the account `user_id` holds `permission` and is not turned off.
    pub async fn user_can(&self, user_id: i64, permission: &str) -> bool {
        match self.authorizer() {
            Some(a) => a.user_can(user_id, permission).await,
            None => false,
        }
    }

    /// The audit log, searched (`audit.search`); `None` while the server has no log.
    pub async fn audit_search(&self, actor: Option<&str>, kind: &str, days: Option<i64>, before: Option<i64>) -> Option<Value> {
        self.authorizer()?.audit_search(actor, kind, days, before).await
    }

    /// The accounts that are turned on, `[{"id", "name"}]`; `None` while the server cannot list them.
    pub async fn people(&self) -> Option<Vec<Value>> {
        self.authorizer()?.people().await
    }

    pub async fn who(&self, request: &axum::http::request::Parts) -> Option<String> {
        self.authorizer()?.who(request).await
    }

    /// Write an audit entry for something the module did on its own, with nobody signed in behind it (`audit.record`).
    pub async fn record(&self, action: &str, summary: &str, target: &str) {
        if let Some(a) = self.authorizer() {
            a.record(action, summary, target).await;
        }
    }

    /// This module's settings, secrets opened. `None` when the install has none saved.
    pub fn settings(&self, settings_key: &str) -> Option<Value> {
        self.store.get()?.read(settings_key)
    }

    /// Save changes to the module's settings (secrets sealed on disk).
    pub fn save_settings(&self, settings_key: &str, changes: &Value) -> Result<(), AppError> {
        match self.store.get() {
            Some(store) => {
                let mut changes = changes.clone();
                crate::screens::keep_buildings(&mut changes, &store.read(settings_key).unwrap_or(Value::Null));
                store.save(settings_key, &changes)
            }
            None => Err(AppError::new(crate::error::ErrorCode::Internal).because("no settings store")),
        }
    }

    /// Overwrite this module's whole settings object (secrets sealed on disk). `save_settings` merges, so a key could never be removed with it.
    pub fn replace_settings(&self, settings_key: &str, value: &Value) -> Result<(), AppError> {
        match self.store.get() {
            Some(store) => {
                let mut value = value.clone();
                crate::screens::keep_buildings(&mut value, &store.read(settings_key).unwrap_or(Value::Null));
                store.replace(settings_key, &value)
            }
            None => Err(AppError::new(crate::error::ErrorCode::Internal).because("no settings store")),
        }
    }

    /// Read, change and save this module's settings as one step, so a change made meanwhile is not undone: `change` is given
    /// what is saved now (`{}` when nothing is). Its `Err` saves nothing and comes back inside the `Ok`. It must not read or save
    /// settings itself, and cannot wait: do the slow part first, then apply its result to what `change` is given.
    pub fn update_settings<T, E>(&self, settings_key: &str, change: impl FnOnce(&mut Value) -> Result<T, E>) -> Result<Result<T, E>, AppError> {
        let internal = |why: &str| AppError::new(crate::error::ErrorCode::Internal).because(why.to_owned());
        let store = self.store.get().ok_or_else(|| internal("no settings store"))?;
        let (mut change, mut out) = (Some(change), None);
        store.update(settings_key, &mut |value| {
            let Some(change) = change.take() else { return false };
            let before = value.clone();
            let done = change(value);
            crate::screens::keep_buildings(value, &before);
            let save = done.is_ok();
            out = Some(done);
            save
        })?;
        out.ok_or_else(|| internal("the settings store did not run the change"))
    }

    pub(crate) fn add_secret(&self, settings_key: &str, field: &str) {
        if let Some(store) = self.store.get() {
            store.add_secret(settings_key, field);
        }
    }

    /// Use `net` for every module's outbound traffic (the server's router; `Host::new` has none, so classes are unrouted).
    pub fn with_net(mut self, net: Net) -> Self {
        self.net = net;
        self
    }

    /// Outbound connections and UDP sockets, routed by traffic class. A module opens no socket of its own.
    pub fn net(&self) -> &Net {
        &self.net
    }

    /// Offer `value` under `name` (`"<area>.<what>"`). `owner` is the module's id; `withdraw_all` takes it back.
    pub fn provide<T: Any + Send + Sync>(&self, owner: &str, name: &str, value: Arc<T>) {
        if let Ok(mut map) = self.shared.lock() {
            map.insert(name.to_owned(), (owner.to_owned(), value));
        }
    }

    /// Everything provided under a name that starts with `prefix`, as `(name without the prefix, value)`, for the ones of type `T`.
    pub fn using_all<T: Any + Send + Sync>(&self, prefix: &str) -> Vec<(String, Arc<T>)> {
        let Ok(map) = self.shared.lock() else { return Vec::new() };
        map.iter().filter_map(|(name, (_, v))| Some((name.strip_prefix(prefix)?.to_owned(), Arc::clone(v).downcast::<T>().ok()?))).collect()
    }

    /// What is on offer now, sorted, as `(owner, name)`: everything provided and, as `listens <topic>`, every listener.
    /// For checking that a module switched off leaves nothing behind.
    #[must_use]
    pub fn offered(&self) -> Vec<(String, String)> {
        let mut all: Vec<(String, String)> = self.shared.lock().map_or_else(|_| Vec::new(), |map| map.iter().map(|(name, (who, _))| (who.clone(), name.clone())).collect());
        if let Ok(heard) = self.heard.lock() {
            all.extend(heard.iter().map(|(who, topic, _)| (who.clone(), format!("listens {topic}"))));
        }
        all.sort();
        all
    }

    /// Take back everything `owner` provided and every event it listens to.
    pub fn withdraw_all(&self, owner: &str) {
        if let Ok(mut map) = self.shared.lock() {
            map.retain(|_, (who, _)| who != owner);
        }
        if let Ok(mut heard) = self.heard.lock() {
            heard.retain(|(who, _, _)| who != owner);
        }
    }

    /// Be called when `announce(topic, ..)` is (`plan.changed`, `directory.changed`): a module hears another's events with no
    /// import and no matter which came on first. `withdraw_all(owner)` stops it. A listener runs on the announcer's thread and
    /// must not block; it spawns what takes time.
    pub fn listen(&self, owner: &str, topic: &str, listener: Hear) {
        if let Ok(mut heard) = self.heard.lock() {
            heard.push((owner.to_owned(), topic.to_owned(), listener));
        }
    }

    /// Tell everyone listening to `topic`. `arg` is the event's one argument (a provider id), `""` for none.
    pub fn announce(&self, topic: &str, arg: &str) {
        let hearers: Vec<Hear> = match self.heard.lock() {
            Ok(heard) => heard.iter().filter(|(_, t, _)| t == topic).map(|(_, _, f)| Arc::clone(f)).collect(),
            Err(_) => return,
        };
        for f in hearers {
            // One listener's fault is not the announcer's, nor the next listener's.
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(arg))).is_err() {
                tracing::error!(topic, "a listener stopped with a fault");
            }
        }
    }

    /// What another module provides under `name`, or `None` while it is off or offers something else. Ask at the moment
    /// of need, not in `attach`, so it does not matter which module attached first.
    pub fn using<T: Any + Send + Sync>(&self, name: &str) -> Option<Arc<T>> {
        let map = self.shared.lock().ok()?;
        let (_, value) = map.get(name)?;
        Arc::clone(value).downcast::<T>().ok()
    }
}

pub trait Module: Send + Sync + 'static {
    fn manifest(&self) -> &Manifest;

    /// The settings a fresh install has, under `settings_key`.
    fn defaults(&self) -> Value {
        Value::Object(serde_json::Map::new())
    }

    /// Settings fields holding a secret (sealed in config.json; stripped from what an API returns).
    fn secret_settings(&self) -> &'static [&'static str] {
        &[]
    }

    /// The permissions this module adds (Python's `Module.permissions`); the server registers them with the role table.
    fn permissions(&self) -> &'static [Permission] {
        &[]
    }

    /// Clean what the operator saved: right types, in range, unknown keys dropped. Never fails; a bad value becomes the default.
    fn clean(&self, raw: &Value) -> Value {
        raw.clone()
    }

    /// The cleaned settings as an admin browser may see them (`Module.public`): nothing secret. The server also drops every
    /// `secret_settings` field from what this returns.
    fn public(&self, settings: &Value) -> Value {
        settings.clone()
    }

    /// Whether the operator had set this integration up (its cleaned settings). It decides the switch of an install that has
    /// none saved for this module (`Module.configured`).
    fn configured(&self, _settings: &Value) -> bool {
        false
    }

    /// The routes it adds. The registry mounts them behind the on/off switch.
    fn routes(&self) -> Router {
        Router::new()
    }

    fn listeners(&self) -> Vec<Listener> {
        Vec::new()
    }

    /// Names, besides this machine's own, that clients reach Relay by because of this module (a tunnel's public host name). The server's
    /// `Host` check answers them while the module is on (#691); `settings` is its cleaned settings.
    fn hosts(&self, _settings: &Value) -> Vec<String> {
        Vec::new()
    }

    /// The pages it adds to the admin panel. The server lists them in the sidebar only while the module is on, and only to
    /// someone who holds the page's permission.
    fn admin_pages(&self) -> &'static [AdminPage] {
        &[]
    }

    /// Scripts in the module's `static/` the admin page loads for it.
    fn admin_scripts(&self) -> &'static [&'static str] {
        &[]
    }

    /// Stylesheets in the module's `static/` the admin page loads for it.
    fn admin_styles(&self) -> &'static [&'static str] {
        &[]
    }

    /// True: the module's pages are one sidebar entry and tabs across the top of each page, not a submenu.
    fn admin_tabbed(&self) -> bool {
        false
    }

    /// Pages listed on a signed-in user's home page while the module is on (`Module.user_pages`).
    fn user_pages(&self) -> &'static [UserPage] {
        &[]
    }

    /// Tabs the module adds to the crew page (`Module.crew_tabs`).
    fn crew_tabs(&self) -> &'static [CrewTab] {
        &[]
    }

    /// Scripts in the module's `static/` the crew page loads for a user who has one of its tabs (`Module.crew_scripts`).
    fn crew_scripts(&self) -> &'static [&'static str] {
        &[]
    }

    /// Stylesheets in the module's `static/` the crew page loads for a user who has one of its tabs (`Module.crew_styles`).
    fn crew_styles(&self) -> &'static [&'static str] {
        &[]
    }

    /// Path prefixes answered only on the HTTPS operator port, never on a plain-HTTP viewer port (`Module.panel_prefixes`).
    fn panel_prefixes(&self) -> &'static [&'static str] {
        &[]
    }

    /// Page paths that may use the device's location (`Module.geolocation_pages`).
    fn geolocation_pages(&self) -> &'static [&'static str] {
        &[]
    }

    /// Page paths that may use the microphone (`Module.microphone_pages`): the browser refuses it on every other page.
    fn microphone_pages(&self) -> &'static [&'static str] {
        &[]
    }

    /// The routes this module lets `caller` reach from outside the building, under `/remote-app` on the viewer port (which the
    /// remote access tunnel points at): `(method, path)`, a path ending `/*` standing for everything below it. Empty, the
    /// default, keeps the module inside: a module lists routes here only when the operator has switched that on.
    fn outside_routes(&self, _caller: &crate::access::Caller) -> &'static [(&'static str, &'static str)] {
        &[]
    }

    /// The names of the event feeds the module owns, answered on the viewer port's `/stream?stream=<name>` (Python's `Module.streams`).
    fn streams(&self) -> &'static [&'static str] {
        &[]
    }

    /// The feed `name` for this request, or `None` when the module has no such feed or refuses it (Python's `Module.stream`).
    fn stream(&self, _name: &str, _query: &BTreeMap<String, String>, _headers: &axum::http::HeaderMap) -> Option<axum::response::Response> {
        None
    }

    fn attach(&self, _host: &Host) {}

    fn detach(&self, _host: &Host) {}

    /// Begin work. Called only while the module is on. `settings` is its cleaned settings.
    fn start(&self, host: Host, settings: Value) -> BoxFuture<'_, Result<(), AppError>>;

    /// Undo everything `start` began, so switching off at run time leaves nothing running.
    fn stop(&self) -> BoxFuture<'_, ()>;

    fn health(&self) -> Health {
        Health::idle()
    }

    /// Keys merged into the status the admin page and panels read (`Module.status`). Asked only while the module is running, every second or
    /// so: read what is in memory.
    fn status(&self) -> serde_json::Map<String, Value> {
        serde_json::Map::new()
    }

    /// Pills for the admin top bar (`Module.pills`): `{"id", "text", "href"}`, with `"level": "error"` for one that reports a problem. Asked
    /// as [`Module::status`] is.
    fn pills(&self) -> Vec<Value> {
        Vec::new()
    }

    /// The kinds of traffic the module sends (`Manifest.traffic` in Python).
    fn traffic(&self) -> &'static [Traffic] {
        &[]
    }

    /// The devices this module works with and what tells them apart on the network ([`crate::finds`]). Read while the module is off too, so a
    /// search can offer to switch it on.
    fn signs(&self) -> &'static [crate::finds::Sign] {
        &[]
    }

    /// The request to one of this module's own routes that adds `found`, one of its [`Module::signs`]. `settings` is the cleaned
    /// settings without [`Module::secret_settings`]; a route that saves its whole settings must keep a secret it is not sent. It sends and saves nothing itself, and may be asked while the module is off.
    ///
    /// # Errors
    /// A sentence for the operator.
    fn adopt(&self, _settings: &Value, _found: &crate::finds::Found) -> Result<crate::finds::Adopt, &'static str> {
        Err("This one cannot be added from here.")
    }

    /// One sentence for the network map's Sources card when the module adds devices to it, else empty.
    fn network_map_adds(&self) -> &'static str {
        ""
    }

    /// True when the module has a connection test (`Module.test`): the server then answers `POST /api/admin/modules/<id>/test` for it. A module
    /// without one leaves that route to the app, which answers for every module it holds.
    fn has_test(&self) -> bool {
        false
    }

    /// Test the connection with the saved settings: `{"ok": bool, "detail": str}`. Called only while the module is on.
    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async { serde_json::json!({"ok": false, "detail": "This module has no connection test."}) })
    }

    /// The network port its traffic class (named like the module) goes out by now resolves differently: it went away, came back, changed address,
    /// or the operator routed it elsewhere (`Module.network_changed`). Called only while the module is running; start work with tasks, do not block.
    fn network_changed(&self) {}
}

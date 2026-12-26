//! Digital signage (#204, #205; ported from `app/modules/signage` in #660): turn any TV with a browser into a signage screen.
//!
//! Operators upload images and videos, build playlists, and give each screen an address, `/signage/<slug>`, on a plain-HTTP port of its
//! own (8090 by default), so a smart TV needs no login and no certificate. Screens can be put in groups that share a playlist, and
//! players pick up every change live (a server-sent event stream) and keep playing what they have when Relay restarts.
//!
//! The admin page and its scripts are declared here (`PAGES`, #719) and drawn by the server. What stays in the app until the modules around
//! Other modules reach it by name only (`relay_core::caps` and `relay_core::screens`): their sources and layers, and what it offers them.

#![allow(clippy::too_many_arguments, clippy::type_complexity, reason = "the store functions take the columns of one row, as the Python they port did")]

mod commands;
pub mod content;
mod countdown;
pub mod devices;
mod item;
pub mod live;
pub mod media;
mod outputs;
mod panel;
pub mod schedule;
pub mod store;
pub mod board;
pub mod takeover;

mod routes;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use axum::http::HeaderMap;
use axum::response::Response;
use relay_core::future::BoxFuture;
use tokio::sync::Semaphore;
use relay_core::screens::{ScreensCap, DB, SCREENS};
use relay_core::{AdminPage, AppError, ErrorCode, Health, HealthState, Host, Listener, Manifest, Module, Permission};
use serde_json::{json, Value};

use crate::live::Live;
use crate::media::Media;
use crate::store::Store;

pub const DEFAULT_PORT: u16 = 8090;
const PRUNE_EVERY: Duration = Duration::from_hours(6);
/// How often the list of screens a panel may pick is read again.
const OFFERS_EVERY: Duration = Duration::from_secs(2);

pub const MANIFEST: Manifest = Manifest {
    id: "signage",
    name: "Signage",
    version: "1.1.0",
    summary: "Plays your images and videos on any TV with a web browser, each screen at its own address.",
    settings_key: "signage",
    guide: "https://github.com/justin-small/relay#signage",
    uses: &[],
    route_prefixes: &["/signage", "/api/admin/signage"],
    renamed_from: "",
    section: "Screens",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "signage.view", label: "See signage screens, playlists and media", group: "Signage", min_role: "viewer" },
    Permission { id: "signage.manage", label: "Upload media and change signage screens, groups and playlists", group: "Signage", min_role: "admin" },
];

pub(crate) fn rand_hex(bytes: usize) -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    (0..bytes).map(|_| format!("{:02x}", rng.gen::<u8>())).collect()
}

pub(crate) fn timewin_iso(epoch: i64) -> String {
    relay_core::timewin::iso(epoch)
}

/// What the routes need once the module is on: the store, and the folder the player script is served from.
pub struct Service {
    pub store: Store,
    pub app_dir: PathBuf,
    /// The open screens' feeds, one producer per screen address however many are watching it.
    /// Fired by `stop`: every stream opened on this service ends (CREW-22).
    pub stopped: relay_core::Shutdown,
    pub feeds: Arc<relay_core::fanout::Fanout<String, relay_core::fanout::Framed>>,
}

pub type Slot = Arc<Mutex<Option<Arc<Service>>>>;

pub struct Signage {
    host: OnceLock<Host>,
    slot: Slot,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// Bounds the panel feeds open at once.
    panels: Arc<Semaphore>,
}

impl Default for Signage {
    fn default() -> Self {
        Self::new()
    }
}

impl Signage {
    pub fn new() -> Self {
        Self { host: OnceLock::new(), slot: Slot::default(), tasks: Mutex::new(Vec::new()), panels: Arc::new(Semaphore::new(panel::STREAMS_MAX)) }
    }

    /// The slot the routes read the service from (a test reads what `with_service` put there).
    pub fn slot(&self) -> &Slot {
        &self.slot
    }

    /// The service a test builds itself, in place of the one `start` makes.
    pub fn with_service(host: Host, service: Service) -> Self {
        let me = Self::new();
        let _ = me.host.set(host);
        if let Ok(mut s) = me.slot.lock() {
            *s = Some(Arc::new(service));
        }
        me
    }
}

fn clean_settings(raw: &Value) -> Value {
    let raw = raw.as_object().cloned().unwrap_or_default();
    let port = match raw.get("port") {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
        _ => 0,
    };
    let port = if port == 0 { i64::from(DEFAULT_PORT) } else { port };
    let groups: Vec<i64> = match raw.get("alert_groups") {
        Some(Value::Array(a)) => {
            let mut g: Vec<i64> = a.iter().filter_map(|v| v.as_i64().filter(|n| *n > 0)).collect();
            g.sort_unstable();
            g.dedup();
            g.truncate(200);
            g
        }
        _ => vec![],
    };
    let alert = raw.get("alert_screens").and_then(Value::as_str).filter(|a| ["all", "groups", "none"].contains(a)).unwrap_or("all");
    let until = raw.get("override_until").and_then(Value::as_str).filter(|a| ["next_change", "cleared"].contains(a)).unwrap_or("next_change");
    json!({"port": if (1024..=65535).contains(&port) { port } else { i64::from(DEFAULT_PORT) }, "alert_screens": alert, "alert_groups": groups, "override_until": until})
}

const PAGES: &[AdminPage] = &[AdminPage { id: "signage", title: "Signage", template: "admin.html", icon: r#"<rect x="1.5" y="2.5" width="13" height="9" rx="1"/><path d="M5.5 14h5M8 11.5V14"/>"#, permission: "", tab_of: "" }];

impl Module for Signage {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn defaults(&self) -> Value {
        json!({"port": DEFAULT_PORT, "override_until": "next_change", "alert_screens": "all", "alert_groups": []})
    }

    fn clean(&self, raw: &Value) -> Value {
        clean_settings(raw)
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["signage.js", "player.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["signage.css"]
    }

    fn routes(&self) -> axum::Router {
        match self.host.get() {
            Some(host) => routes::router(host.clone(), Arc::clone(&self.slot)),
            None => axum::Router::new(),
        }
    }

    fn streams(&self) -> &'static [&'static str] {
        &[panel::STREAM]
    }

    /// `?stream=signage&screen=<id>`: a screen's pictures for one panel pane.
    fn stream(&self, name: &str, query: &BTreeMap<String, String>, _headers: &HeaderMap) -> Option<Response> {
        if name != panel::STREAM {
            return None;
        }
        let Some(Ok(id)) = query.get("screen").map(|v| v.parse::<i64>()) else { return Some(routes::detail(400, "not a screen")) };
        let Some(service) = self.slot.lock().ok().and_then(|s| s.clone()) else { return Some(routes::detail(503, "Signage is not running.")) };
        let Ok(permit) = Arc::clone(&self.panels).try_acquire_owned() else { return Some(routes::detail(503, "Too many panels are showing signage.")) };
        Some(panel::stream(service, id, permit))
    }

    fn listeners(&self) -> Vec<Listener> {
        vec![Listener { name: "screens", label: "signage screens", port_setting: "port", default_port: DEFAULT_PORT, prefixes: &["/signage"], traffic: "viewers" }]
    }

    fn attach(&self, host: &Host) {
        let _ = self.host.set(host.clone());
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let internal = |why: &'static str| AppError::new(ErrorCode::Internal).because(why);
            let pool = host.using::<sqlx::SqlitePool>(DB).ok_or_else(|| internal("the server gave signage no database"))?;
            let screens = host.using::<ScreensCap>(SCREENS).ok_or_else(|| internal("the server gave signage no screens"))?;
            let state = relay_core::paths::state_dir();
            let backups = std::env::var("RELAY_DB_BACKUPS").ok().filter(|v| !v.trim().is_empty()).map_or_else(|| state.join("backups"), PathBuf::from);
            let app_dir = host.using::<relay_core::screens::AppDir>(relay_core::screens::APP_DIR).map_or_else(|| PathBuf::from("app"), |a| a.0.clone());
            let store = Store::open((*pool).clone(), Arc::clone(&screens.0), Arc::new(Live::default()), host.clone(), Media::new(&state, &backups)).await.map_err(|_| internal("signage's tables could not be opened"))?;
            let service = Arc::new(Service { store, app_dir, stopped: relay_core::Shutdown::new(), feeds: Arc::default() });
            if let Ok(mut s) = self.slot.lock() {
                *s = Some(Arc::clone(&service));
            }
            host.provide(MANIFEST.id, relay_core::caps::SIGNAGE_CONTENT, Arc::new(relay_core::caps::ContentCap(Arc::new(content::Content(Arc::clone(&service))))));
            host.provide(MANIFEST.id, relay_core::caps::SIGNAGE_CONTROL, Arc::new(relay_core::caps::ControlCap(Arc::new(content::Control(Arc::clone(&service))))));
            let users = Arc::clone(&service);
            host.provide(MANIFEST.id, &format!("{}{}", relay_core::caps::SCHEDULE_USERS_PREFIX, MANIFEST.id), Arc::new(relay_core::caps::ScheduleUsers(Box::new(move |named: String| {
                let service = Arc::clone(&users);
                Box::pin(async move { service.store.schedule_users(&named).await.unwrap_or_default() })
            }))));
            let id = MANIFEST.id;
            host.provide(id, &format!("{}{id}", relay_core::caps::BOARD_WIDGETS), Arc::new(relay_core::caps::BoardWidgets { definitions: Box::new(board::definitions), data: Box::new(|_: &[Value]| Value::Null) }));
            let fetch = Arc::clone(&service);
            host.provide(id, &format!("{}{id}", relay_core::caps::BOARD_FETCH), Arc::new(relay_core::caps::BoardFetch(Box::new(move |items: Vec<Value>| Box::pin(board::data(Arc::clone(&fetch), items))))));
            let (press, h) = (Arc::clone(&service), host.clone());
            host.provide(id, &format!("{}{id}", relay_core::caps::BOARD_PRESS), Arc::new(relay_core::caps::BoardPress(Box::new(move |p| Box::pin(board::press(Arc::clone(&press), h.clone(), p))))));
            let offering = outputs::offer(&host, Arc::clone(&service)).await;
            // The screens a panel may show (#211).
            let screens = Arc::new(Mutex::new(Vec::new()));
            let offered = Arc::clone(&screens);
            host.provide(id, relay_core::caps::PANEL_SCREENS, Arc::new(relay_core::caps::PanelScreens(Box::new(move || offered.lock().map_or_default(|s| s.clone())))));
            panel::refresh_offers(&service, &screens).await;
            let (listing, shutdown) = (Arc::clone(&service), host.shutdown.clone());
            let listed = tokio::spawn(async move {
                loop {
                    tokio::select! {
                        () = shutdown.wait() => break,
                        () = tokio::time::sleep(OFFERS_EVERY) => {}
                    }
                    panel::refresh_offers(&listing, &screens).await;
                }
            });
            let shutdown = host.shutdown.clone();
            let handle = tokio::spawn(async move {
                loop {
                    housekeeping(&service).await;
                    tokio::select! {
                        () = shutdown.wait() => break,
                        () = tokio::time::sleep(PRUNE_EVERY) => {}
                    }
                }
            });
            if let Ok(mut t) = self.tasks.lock() {
                t.extend([offering, handle, listed]);
            }
            commands::offer(&host);
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(host) = self.host.get() {
                host.withdraw_all(MANIFEST.id);
            }
            if let Some(service) = self.slot.lock().ok().and_then(|mut s| s.take()) {
                service.stopped.trigger();
            }
            let tasks = self.tasks.lock().map_or_default(|mut t| std::mem::take(&mut *t));
            for t in tasks {
                t.abort();
                let _ = t.await;
            }
        })
    }

    fn health(&self) -> Health {
        let Some(host) = self.host.get() else { return Health::idle() };
        let info = routes::port_info(host);
        let (configured, bound) = (&info["configured"], info["bound"].as_i64());
        match (info["restart"] == true, bound) {
            (false, _) => Health::owned(HealthState::Ok, format!("Screens on port {}", bound.map_or_else(|| configured.to_string(), |b| b.to_string()))),
            (true, None) => Health::owned(HealthState::Warn, format!("Restart Relay to open port {configured} for the screens")),
            (true, Some(b)) => Health::owned(HealthState::Warn, format!("Screens are on port {b}; restart Relay to move them to {configured}")),
        }
    }
}

/// Copy any media the backups folder lacks and prune copies nothing names; end takeovers and overrides that ran out.
async fn housekeeping(service: &Service) {
    let st = &service.store;
    let work = async {
        let rows = st.media_list().await?;
        let pairs: Vec<(String, String)> = rows.iter().map(|r| (r["sha256"].as_str().unwrap_or("").to_owned(), r["ext"].as_str().unwrap_or("").to_owned())).collect();
        st.tidy_mirror(pairs).await;
        st.sweep_overrides().await?;
        st.takeover_sweep().await
    };
    if let Err(e) = work.await {
        tracing::warn!("signage housekeeping did not finish: {e:?}");
    }
}


//! Crew app (#226; ported from `app/modules/crew` in #683): an installable page for the people who serve, signed in with a Relay account. Crew are ordinary
//! users made by an admin; what the page shows follows the permissions their role holds. It is served only on the HTTPS operator port, because a service
//! worker, the microphone and web push need a secure context.
//!
//! A module (#157): switched on and off at run time; while off it adds no route, tab, link or background task.
//!
//! Ported so far: the settings, people and roles, check-in and Wi-Fi devices. Call times, notifications, chat, checklists and resources follow.

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "crew";

pub mod calltimes;
pub mod chat;
pub mod checkin;
pub mod checklists;
mod commands;
pub mod devices;
pub mod notifications;
pub mod pager;
pub mod people;
pub mod plan;
pub mod refs;
pub mod resources;
pub mod routes;
pub mod settings;
pub mod similar;
pub mod store;
pub mod sync;
pub mod web;
pub mod webpush;

use std::sync::{Arc, OnceLock};

use axum::Router;
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, CrewTab, Health, HealthState, Host, Listener, Manifest, Module, Permission, UserPage};
use serde_json::Value;
use sqlx::SqlitePool;

pub const MANIFEST: Manifest = Manifest {
    id: "crew",
    name: "Crew app",
    version: "1.11.0",
    summary: "An installable page for the crew, signed in with a Relay account, that shows the plan and hosts the other crew features. Served over HTTPS on this network only.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#crew-app",
    uses: &["planning_center", "unifi"],
    route_prefixes: &["/api/admin/crew", "/crew", "/crew-join"],
    renamed_from: "",
    section: "Crew",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "crew.use", label: "Open the crew page", group: "Crew app", min_role: "member" },
    Permission { id: "crew.view", label: "See how the crew page is set up", group: "Crew app", min_role: "viewer" },
    Permission { id: "crew.manage", label: "Change the crew page's name and what it shows", group: "Crew app", min_role: "admin" },
    Permission { id: "crew.page", label: "Notify the crew and see who has read it", group: "Crew app", min_role: "operator" },
    Permission { id: "crew.chat", label: "Use the crew team chat", group: "Crew app", min_role: "member" },
    Permission { id: "crew.checkin", label: "Check in at the church from the crew page", group: "Crew app", min_role: "member" },
    Permission { id: "crew.checklist", label: "Tick your position's checklists on the crew page", group: "Crew app", min_role: "member" },
    Permission { id: "crew.checklist_edit", label: "Write checklists for every position and name team leads", group: "Crew app", min_role: "operator" },
    Permission { id: "crew.resources", label: "See your position's resources on the crew page", group: "Crew app", min_role: "member" },
    Permission { id: "crew.resources_edit", label: "Add resources for every position", group: "Crew app", min_role: "operator" },
    Permission { id: "crew.activity", label: "See who did what on the crew page", group: "Crew app", min_role: "operator" },
    Permission { id: "crew.nosound", label: "Run the \"No sound?\" check from the crew page", group: "Crew app", min_role: "member" },
    Permission { id: "crew.moderate", label: "Read every role channel and delete anyone's chat message", group: "Crew app", min_role: "operator" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "crew",
    title: "Crew app",
    template: "admin.html",
    icon: r#"<circle cx="6" cy="5" r="2.5"/><circle cx="11.5" cy="6" r="2"/><path d="M1.5 13c0-2.5 2-4 4.5-4s4.5 1.5 4.5 4M10 9.2c2.5-.3 4.5.9 4.5 3.8"/>"#,
    permission: "",
    tab_of: "",
}];

const TABS: &[CrewTab] = &[
    CrewTab { id: "chat", title: "Chat", template: "chat.html", permission: "crew.chat" },
    CrewTab { id: "checklists", title: "Checklists", template: "checklists.html", permission: "crew.checklist" },
    CrewTab { id: "resources", title: "Resources", template: "resources.html", permission: "crew.resources" },
    CrewTab { id: "activity", title: "Activity", template: "activity.html", permission: "crew.activity" },
    CrewTab { id: "nosound", title: "No sound?", template: "nosound.html", permission: "crew.nosound" },
];

/// What the Relay Crew phone app asks for, and so all that is reachable from outside when that is switched on. Each route
/// still checks the caller's permission itself.
const OUTSIDE: &[(&str, &str)] = &[
    ("GET", "/crew/api/today"),
    ("GET", "/crew/api/plan"),
    ("GET", "/crew/api/preservice"),
    ("GET", "/crew/api/tally"),
    ("GET", "/crew/api/activity"),
    ("GET", "/crew/api/checkin"),
    ("POST", "/crew/api/checkin"),
    ("GET", "/crew/api/checklists"),
    ("PUT", "/crew/api/checklists/item/*"),
    ("GET", "/crew/api/checklists/templates"),
    ("POST", "/crew/api/checklists/templates"),
    ("PUT", "/crew/api/checklists/templates/*"),
    ("DELETE", "/crew/api/checklists/templates/*"),
    ("GET", "/crew/api/resources"),
    ("GET", "/crew/api/resources/*"),
    ("POST", "/crew/api/resources/link"),
    ("POST", "/crew/api/resources/file"),
    ("DELETE", "/crew/api/resources/*"),
    ("GET", "/crew/api/chat/channels"),
    ("GET", "/crew/api/chat/history"),
    ("GET", "/crew/api/chat/stream"),
    ("GET", "/crew/api/chat/talkback"),
    ("POST", "/crew/api/chat/send"),
    ("DELETE", "/crew/api/chat/message/*"),
    ("POST", "/crew/api/chat/report/*"),
    ("DELETE", "/crew/api/chat/report/*"),
    ("POST", "/crew/api/chat/block/*"),
    ("DELETE", "/crew/api/chat/block/*"),
    ("GET", "/crew/api/chat/blocks"),
    ("GET", "/crew/api/notifications"),
    // "Got it": without it a notification could not be dismissed away from the building.
    ("POST", "/crew/notification/*"),
    ("POST", "/crew/api/phone-app"),
    ("GET", "/api/admin/crew/arrivals"),
    ("GET", "/api/admin/crew/checklists"),
    ("GET", "/api/admin/crew/notifications"),
    ("POST", "/api/admin/crew/notifications"),
];

const USER_PAGES: &[UserPage] = &[UserPage { title: "Crew", path: "/crew", permission: "crew.use", note: "The plan and your team's tools" }];

/// What the routes share once the module is attached.
#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub pool: Arc<std::sync::Mutex<Option<SqlitePool>>>,
    pub hub: Arc<chat::Hub>,
    pub rate: Arc<chat::Rate>,
    pub sent: Arc<chat::Sent>,
    /// The last list of Planning Center people matched, so an unchanged list is not matched again.
    pub seen: Arc<std::sync::Mutex<String>>,
    /// How a push reaches a push service: over the network by default, a recording one in a test.
    pub sender: Arc<std::sync::Mutex<Option<webpush::Sender>>>,
}

/// `crew.position`: the plan is read when asked, so it is today's.
fn position_cap(host: &Host, pool: &SqlitePool) -> relay_core::caps::CrewPosition {
    use relay_core::caps::{DirectoryCap, LinkTrack, PlanLink, PositionCheck, DIRECTORY, PLAN_LINK};
    let tracks = |host: &Host| -> Vec<LinkTrack> { host.using::<PlanLink>(PLAN_LINK).map_or_default(|l| (l.tracks)()) };
    let (h, p, h2, p2) = (host.clone(), pool.clone(), host.clone(), pool.clone());
    relay_core::caps::CrewPosition {
        members: Box::new(move |reference: String, name: String| {
            let (tracks, pool) = (tracks(&h), p.clone());
            Box::pin(async move {
                checklists::members(&pool, &tracks, &reference, &name).await.unwrap_or_else(|e| {
                    tracing::warn!("crew: could not tell who is in a position: {}", e.text);
                    Vec::new()
                })
            })
        }),
        check: Box::new(move |check: PositionCheck| {
            let (host, tracks, pool) = (h2.clone(), tracks(&h2), p2.clone());
            Box::pin(async move {
                let dir = host.using::<DirectoryCap>(DIRECTORY);
                if let Some(d) = &dir {
                    d.0.refresh().await;
                }
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
                let key = checkin::plan_key(&tracks, now);
                checklists::write_check(&pool, dir.as_ref().map(|d| &*d.0), &check, (&key, &tracks), now).await.unwrap_or_else(|e| {
                    tracing::warn!("crew: another module's checklist was not written: {}", e.text);
                    false
                })
            })
        }),
    }
}

#[derive(Default)]
pub struct Crew {
    ctx: OnceLock<Ctx>,
    wanted_sender: OnceLock<webpush::Sender>,
    pager: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Looks at the people again when the followed plans change.
    planner: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Why the last start left the crew page with nothing to keep things in (CREW-11).
    broken: std::sync::Mutex<Option<&'static str>>,
}

impl Crew {
    pub fn new() -> Self {
        Self::default()
    }

    /// Push through `sender` instead of over the network (a test hands one that records what it was given).
    #[must_use]
    pub fn with_sender(self, sender: webpush::Sender) -> Self {
        self.wanted_sender.set(sender).ok();
        self
    }

    /// The chats open right now (what a test or the status counts).
    pub fn hub(&self) -> Arc<chat::Hub> {
        self.ctx.get().map_or_default(|c| Arc::clone(&c.hub))
    }
}

impl Module for Crew {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "crew.push", label: "Crew notifications (web push, over the internet)", media: false, exclusive: false }]
    }

    fn defaults(&self) -> Value {
        settings::defaults()
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn clean(&self, raw: &Value) -> Value {
        settings::clean(raw)
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["crewadmin.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["crewadmin.css"]
    }

    fn crew_tabs(&self) -> &'static [CrewTab] {
        TABS
    }

    fn crew_scripts(&self) -> &'static [&'static str] {
        &["chat.js", "checklists.js", "resources.js", "activity.js", "nosound.js"]
    }

    fn user_pages(&self) -> &'static [UserPage] {
        USER_PAGES
    }

    fn panel_prefixes(&self) -> &'static [&'static str] {
        &["/crew"]
    }

    fn geolocation_pages(&self) -> &'static [&'static str] {
        &["/crew"]
    }

    fn outside_routes(&self, caller: &relay_core::access::Caller) -> &'static [(&'static str, &'static str)] {
        let Some(ctx) = self.ctx.get() else { return &[] };
        let saved = ctx.host.settings(KEY).unwrap_or(Value::Null);
        let allowed = match settings::remote_app(saved.get("remote_app")) {
            "everyone" => caller.can("crew.use"),
            "operators" => caller.can("crew.use") && matches!(caller.role.as_str(), "operator" | "admin" | "owner"),
            _ => false,
        };
        if allowed { OUTSIDE } else { &[] }
    }

    fn listeners(&self) -> Vec<Listener> {
        // Phones join on the crew network: the plain-HTTP page the QR code points at (#236).
        vec![Listener { name: "join", label: "the crew join page", port_setting: "join_port", default_port: settings::JOIN_PORT, prefixes: &["/crew-join"], traffic: "crew" }]
    }

    fn routes(&self) -> Router {
        match self.ctx.get() {
            Some(c) => routes::router(c.clone()),
            None => Router::new(),
        }
    }

    fn attach(&self, host: &Host) {
        let _ = self.ctx.set(Ctx { host: host.clone(), pool: Arc::default(), hub: Arc::default(), rate: Arc::default(), sent: Arc::default(),seen: Arc::default(), sender: Arc::default() });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let Some(c) = self.ctx.get() else { return Ok(()) };
            let Some(pool) = host.using::<SqlitePool>(relay_core::screens::DB) else {
                tracing::warn!("crew: there is no database, so the crew page cannot keep anything");
                *self.broken.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some("There is no database, so the crew page cannot keep anything");
                return Ok(());
            };
            if let Err(e) = store::migrate(&pool).await {
                tracing::warn!("crew: its tables could not be made: {e}");
                *self.broken.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some("The crew tables could not be made, so call times and notifications are off. See the Relay log");
                return Ok(());
            }
            *c.pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((*pool).clone());
            *self.broken.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            // Someone signed out everywhere, was turned off or had their password changed: their open chats end and reconnect fresh.
            let hub = Arc::clone(&c.hub);
            host.listen(MANIFEST.id, relay_core::caps::USER_SIGNED_OUT, Arc::new(move |id: &str| {
                if let Ok(id) = id.parse() {
                    hub.drop_user(id);
                }
            }));
            // Another module notifies chosen accounts (the audio mixers' watchdog, #150).
            let notify_pool = (*pool).clone();
            host.provide(
                MANIFEST.id,
                relay_core::caps::CREW_NOTIFY,
                Arc::new(relay_core::caps::CrewNotify(Box::new(move |message: String, users: Vec<i64>| {
                    let pool = notify_pool.clone();
                    Box::pin(async move {
                        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
                        // Another module's text may be long (a list of failed mics): shortened, never dropped.
                        let mut message = relay_core::text::squeeze(&message);
                        if message.chars().count() > notifications::MESSAGE_MAX {
                            message = message.chars().take(notifications::MESSAGE_MAX - 1).chain(['…']).collect();
                        }
                        notifications::create(&pool, &serde_json::json!(message), None, &users, now)
                            .await
                            .map_err(|e| tracing::warn!("crew: a notification from another module was not sent: {}", e.text))
                            .ok()
                    })
                }))),
            );
            // Another module's check for one position, and who is in it today (the RF monitor, #365).
            host.provide(MANIFEST.id, relay_core::caps::CREW_POSITION, Arc::new(position_cap(&host, &pool)));
            // Where a call time picks a named schedule, for the Schedules page's "used by".
            let users_pool = (*pool).clone();
            host.provide(
                MANIFEST.id,
                &format!("{}{}", relay_core::caps::SCHEDULE_USERS_PREFIX, MANIFEST.id),
                Arc::new(relay_core::caps::ScheduleUsers(Box::new(move |named: String| {
                    let pool = users_pool.clone();
                    Box::pin(async move { calltimes::schedule_users(&pool, &named).await })
                }))),
            );
            // The parts of a phone this module holds, for core's phones list: Wi-Fi check-in and paging.
            for (kind, label, table) in [
                (devices::PART, "Wi-Fi check-in", "crew_devices"),
                (notifications::PART, "Crew notifications", "crew_push_subs"),
                (devices::APP_PART, "Relay Crew app", "crew_app_phones"),
            ] {
                let part_pool = (*pool).clone();
                host.provide(
                    MANIFEST.id,
                    &format!("{}{kind}", relay_core::caps::DEVICE_PART_PREFIX),
                    Arc::new(relay_core::caps::DevicePart {
                        kind: kind.to_owned(),
                        label: label.to_owned(),
                        table: table.to_owned(),
                        // Nothing is held open for a phone here: its rows go with the device.
                        revoke: Box::new(|_| Box::pin(async {})),
                        describe: Box::new(move |id: i64| {
                            let pool = part_pool.clone();
                            Box::pin(async move {
                                match kind {
                                    notifications::PART => notifications::describe_core(&pool, id).await.unwrap_or_default(),
                                    devices::PART => devices::describe_core(&pool, id).await.unwrap_or_default(),
                                    // The phones list shows only parts that say something.
                                    _ => vec!["Signed in with the Relay Crew app".to_owned()],
                                }
                            })
                        }),
                    }),
                );
            }
            // Planning Center's followed plans changed: look again at who is on them (heard only while the module is on).
            // One worker: however many changes arrive while it looks, it looks once more.
            let changed = Arc::new(tokio::sync::Notify::new());
            let (h, p, seen, wake) = (host.clone(), (*pool).clone(), Arc::clone(&c.seen), Arc::clone(&changed));
            let planner = tokio::spawn(async move {
                loop {
                    wake.notified().await;
                    pager::sync_now(&h, &p, &seen, false).await;
                }
            });
            if let Some(old) = self.planner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).replace(planner) {
                old.abort();
            }
            host.listen(MANIFEST.id, relay_core::caps::PLAN_CHANGED, Arc::new(move |_: &str| changed.notify_one()));
            // Call times are worked out here on the Relay host, never by a phone: look every five seconds (a call time has a minute's grace).
            let sender = self.wanted_sender.get().cloned().unwrap_or_else(|| webpush::over_net(host.net().clone()));
            *c.sender.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(std::sync::Arc::clone(&sender));
            let handle = tokio::spawn(pager::run(host.clone(), (*pool).clone(), sender));
            *self.pager.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(handle);
            commands::offer(&host);
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            for task in [&self.pager, &self.planner] {
                if let Some(handle) = task.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
                    handle.abort();
                }
            }
            if let Some(c) = self.ctx.get() {
                c.hub.drop_all();
                *c.pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                c.host.withdraw_all(MANIFEST.id);
            }
        })
    }

    fn health(&self) -> Health {
        match *self.broken.lock().unwrap_or_else(std::sync::PoisonError::into_inner) {
            Some(why) => Health::new(HealthState::Error, why),
            None => Health::new(HealthState::Ok, "The crew page is at /crew on the HTTPS port"),
        }
    }
}

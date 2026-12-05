//! Start-up and the watch over the network (`run.py`, `app/main.py`'s `_on_lan_change`): open the listeners, mint or reuse the
//! panel certificate, announce on the LAN, and tell the app behind the server what is really bound. Then, every few seconds, look
//! again: a route changed on the Network page, a port whose address moved, a laptop on a new Wi-Fi network. Each moves a
//! listener, re-mints the certificate if its names no longer fit, or re-announces.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use relay_core::{Config, Host, Registry, Shutdown};
use serde_json::{json, Value};

use crate::announce::{self, Announcer};
use crate::forward::Upstream;
use crate::front::{AppPlan, Front, GroupReport, Report};
use crate::gate::{Kind, Prefixes};
use crate::harden::{Hardening, Limits};
use crate::listen::{DEFAULT_ADMIN_PORT, DEFAULT_VIEWER_PORT};
use crate::netinfo;
use crate::netroute::{self, Policy};
use crate::serve::{GroupInfo, Net, Server, Spec};
use crate::tls::{self, Names, Panel};

/// How often the machine's network is read again (Python's `netinfo.POLL_SECONDS`).
pub const TICK: Duration = Duration::from_secs(5);
/// How long start-up waits for the app behind the server to answer before serving without its listeners.
const APP_WAIT: Duration = Duration::from_secs(60);

pub struct Options {
    pub config_path: PathBuf,
    /// The folder holding `static/`, `templates/` and `modules/<id>/{static,templates}/` (the Python app's `app/`), #654.
    pub app_dir: PathBuf,
    /// `http://127.0.0.1:18080`: the running FastAPI app. `None` serves only the routes the server has.
    pub upstream: Option<String>,
    /// `RELAY_FRONT_TOKEN`: lets the two programs ask each other for the listeners and the bound ports.
    pub token: Option<String>,
    pub version: String,
    pub install_name: String,
    pub announce: bool,
    pub tick: Duration,
    /// [`crate::launch`] turns the next four on; they are off only for a test that must not open that part.
    /// Run the audio bus, routes and meters (#657).
    pub rust_audio: bool,
    /// Run alerts, stage messages and panels (#660).
    pub rust_show: bool,
    /// Run live captions (#659). Needs `rust_audio`: the room's audio is a lane of the bus.
    pub rust_captions: bool,
    /// Serve the phones list (#664).
    pub rust_phones: bool,
}

/// config.json's keys for the sockets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub host: String,
    pub port: u16,
    pub admin_host: String,
    pub admin_port: u16,
    pub admin_fqdn: String,
}

impl Settings {
    pub fn read(cfg: &Config) -> Self {
        let text = |key: &str, default: &str| cfg.get(key).and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| default.to_owned());
        let number = |key: &str, default: u16| {
            cfg.get(key)
                .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())))
                .and_then(|n| u16::try_from(n).ok())
                .unwrap_or(default)
        };
        Self {
            host: text("host", "0.0.0.0"),
            port: number("port", DEFAULT_VIEWER_PORT),
            admin_host: text("admin_host", "0.0.0.0"),
            admin_port: number("admin_port", DEFAULT_ADMIN_PORT),
            admin_fqdn: text("admin_fqdn", ""),
        }
    }
}

impl Net {
    pub fn read(cfg: &Config) -> Self {
        Self { network: cfg.get("network").unwrap_or_else(|| json!({})), ports: netinfo::interfaces() }
    }
}

pub struct App {
    serving: crate::system_routes::SharedServing,
    pub server: Arc<Server>,
    /// The limits, Host list and refusal log (#691), shared with the listeners and the accounts.
    pub hard: Arc<Hardening>,
    install_name: String,
    registry: Arc<Registry>,
    config_path: PathBuf,
    settings: Settings,
    front: Option<Front>,
    panel: Mutex<Panel>,
    /// The certificate's fingerprint as the Helpers page gets it.
    shown_fingerprint: crate::helperhub::Fingerprint,
    announcer: Mutex<Option<Announcer>>,
    notices: Vec<String>,
    last_report: Mutex<Option<Report>>,
    reported: Mutex<bool>,
    /// Where each running module's traffic class went out by at the last look, to tell a module when that moves.
    routes_seen: Mutex<std::collections::BTreeMap<String, String>>,
    tick: Duration,
    shutdown: Shutdown,
    /// The captions engine, when it runs in this server.
    captions: Option<Arc<relay_captions::engine::Captions>>,
}

/// `relay.db`: `RELAY_DATABASE` when set, else beside config.json (`app/db.py` `path`).
pub(crate) fn database_path() -> PathBuf {
    match std::env::var("RELAY_DATABASE").map(|v| v.trim().to_owned()) {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => relay_core::paths::state_dir().join("relay.db"),
    }
}

/// What modules are handed through `Host` (#660): the database, the screens, the app folder and the addresses this machine is reached at.
fn provide_core(host: &relay_core::Host, pool: &sqlx::SqlitePool, opts: &Options) {
    use relay_core::screens::{AppDir, LinksCap, ScreensCap, APP_DIR, DB, LINKS, SCREENS};
    host.provide("core", DB, Arc::new(pool.clone()));
    host.provide("core", relay_core::caps::INTERFACES, Arc::new(crate::modcaps::interfaces_for_modules()));
    // Teams and positions Planning Center lists, kept in `directory_items` (#525); it reads them again when the followed plans change.
    let directory = crate::modcaps::DirectoryStore::new(pool.clone(), host.clone());
    directory.listen();
    host.provide("core", relay_core::caps::DIRECTORY, Arc::new(relay_core::caps::DirectoryCap(directory)));
    host.provide("core", SCREENS, Arc::new(ScreensCap(Arc::new(relay_show::screens::Screens::new(pool.clone())))));
    host.provide("core", APP_DIR, Arc::new(AppDir(opts.app_dir.clone())));
    let path = opts.config_path.clone();
    host.provide(
        "core",
        LINKS,
        Arc::new(LinksCap(Box::new(move |class: &str| {
            let Ok(cfg) = Config::load(&path) else { return Vec::new() };
            let net = Net::read(&cfg);
            let (label, policy) = netroute::core_classes().get(class).copied().unwrap_or((class, Policy::Fallback));
            let resolved = netroute::resolve(class, label, policy, &net.network, &net.ports);
            netroute::link_addresses(&resolved, &net.ports)
        }))),
    );
}

fn core_spec(key: &str, what: &str, class: &str, secure: bool, configured: &str, port: u16) -> Spec {
    let (label, policy) = netroute::core_classes().get(class).copied().unwrap_or((class, Policy::Fallback));
    Spec {
        key: key.to_owned(),
        what: what.to_owned(),
        traffic: Some(class.to_owned()),
        traffic_label: label.to_owned(),
        policy,
        configured: configured.to_owned(),
        port,
        secure,
        kind: if secure { Kind::Panel } else { Kind::Viewer },
    }
}

fn crew_addresses(net: &Net) -> Vec<String> {
    let label = netroute::core_classes().get("crew").map(|c| c.0).unwrap_or("crew");
    let resolved = netroute::resolve("crew", label, Policy::Fallback, &net.network, &net.ports);
    netroute::link_addresses(&resolved, &net.ports)
}

/// The names a request's `Host` may carry: this machine's addresses and names (the ones on the panel certificate).
/// Plus the `.local` name Relay announces itself under, which a phone that found it by Bonjour may use.
fn allowed_hosts(settings: &Settings, net: &Net, install_name: &str, registry: &Registry) -> Vec<String> {
    let names = names_for(settings, net);
    let announced = format!("{}.local", announce::host_label(install_name));
    // A module that is on may add the name its own traffic arrives under (the remote-access tunnel's public host name).
    names.dns.into_iter().chain(names.ips).chain(std::iter::once(announced)).chain(registry.hosts()).collect()
}

fn names_for(settings: &Settings, net: &Net) -> Names {
    tls::names(&settings.admin_fqdn, &netinfo::lan_ips(&net.ports), &crew_addresses(net))
}

/// The address to announce: the "discovery" class's port when it is routed, else the first LAN address.
fn discovery_ip(net: &Net) -> Option<String> {
    let label = netroute::core_classes().get("discovery").map(|c| c.0).unwrap_or("discovery");
    let resolved = netroute::resolve("discovery", label, Policy::Fallback, &net.network, &net.ports);
    netroute::link_addresses(&resolved, &net.ports).into_iter().next()
}

impl App {
    /// Open everything. Fails with a plain sentence when the viewer or panel port cannot be opened at all.
    pub async fn start(opts: Options, registry: Arc<Registry>, host: Host, shutdown: Shutdown) -> Result<Arc<Self>, String> {
        let cfg = Config::load(&opts.config_path).map_err(|e| format!("{e}"))?;
        let settings = Settings::read(&cfg);
        let serving = crate::system_routes::SharedServing::default();
        let panel_port = Arc::new(std::sync::atomic::AtomicU16::new(settings.admin_port));
        let net = Net::read(&cfg);

        let upstream = opts.upstream.as_deref().map(Upstream::new);
        let upstream_for_show = upstream.clone();
        let front = match (&opts.upstream, &opts.token) {
            (Some(base), Some(token)) if !token.is_empty() => Some(Front::new(base, token)),
            _ => None,
        };
        let plan = match &front {
            Some(f) => wait_for_plan(f, &shutdown).await,
            None => AppPlan::default(),
        };

        // The app's modules add permissions this server has no module for yet; the role table must know them (`can`, `/api/admin/me`).
        // One at a time: a permission a module here already registered, or one that is not valid, is skipped without losing the rest.
        for p in &plan.permissions {
            let perm = relay_auth::perms::Permission { id: p.id.clone(), label: p.label.clone(), group: p.group.clone(), min_role: p.min_role.clone() };
            if let Err(why) = relay_auth::perms::register(&[perm]) {
                tracing::debug!("the app's permission {} is not added here: {why}", p.id);
            }
        }

        let panel = Panel::start(&tls::cert_dir(), &settings.admin_fqdn, &names_for(&settings, &net))?;
        let fingerprint: crate::helperhub::Fingerprint = Arc::new(std::sync::RwLock::new(panel.fingerprint().to_owned()));
        let hard = Hardening::new(Limits::read(&cfg.get("security").unwrap_or(Value::Null)));
        hard.hosts.set(allowed_hosts(&settings, &net, &opts.install_name, &registry));
        let mut routes = registry.routes().merge(crate::statics::routes(&opts.app_dir));
        // Which cameras are on program and preview: the switcher modules publish into it, `/stream?stream=tally` reads it.
        let tally = Arc::new(relay_show::tally::Tally::new());
        host.provide("core", relay_core::caps::TALLY, Arc::new(relay_core::caps::TallyCap(Arc::new(crate::modcaps::TallyForModules(Arc::clone(&tally))))));
        // `/stream` is the caption engine's when it starts here, and `tally.rs`'s otherwise.
        let (mut captions_stream, mut feed_alerts) = (false, None);
        let mut engine_here = None;
        // Accounts (#655): the sign-in forms and the account, token, device and audit routes. When the database cannot be used
        // (an older file than this server reads, a disk problem) the server says why and forwards them to the app instead.
        match relay_auth::Auth::open(&database_path(), relay_auth::Cost::standard()).await {
            Ok(auth) => {
                let auth_pool = auth.pool().clone();
                // Every sign-in of a user ended (password changed, account turned off, sign out everywhere): tell the modules that hold a stream for them.
                let signed_out = host.clone();
                auth.on_signed_out(move |id| signed_out.announce(relay_core::caps::USER_SIGNED_OUT, &id.to_string()));
                let auth_pool_show = auth.pool().clone();
                let core_pool = auth.pool().clone();
                let accounts = crate::accounts::Accounts::new(auth, crate::pages::Pages::new(&opts.app_dir), opts.config_path.clone());
                accounts.set_rejections(Arc::clone(&hard.rejections));
                accounts.set_host(host.clone());
                let settings_store = relay_config::Settings::new(&opts.config_path);
                for module in registry.modules() {
                    for field in module.secret_settings() {
                        settings_store.add_secret(module.manifest().settings_key, field);
                    }
                }
                let settings_store = Arc::new(settings_store);
                accounts.set_settings(Arc::clone(&settings_store));
                // On its own this server keeps the database: the audit log pruned and a backup each day (#664).
                if opts.upstream.is_none() {
                    let state_dir = opts.config_path.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
                    tokio::spawn(crate::dbbackup::run(accounts.auth.clone(), Arc::clone(&settings_store), crate::dbbackup::backups_dir(&state_dir), shutdown.clone()));
                }
                accounts.announce_first_run().await;
                let first = Arc::new(crate::accounts::FirstRun { app_dir: opts.app_dir.clone(), registry: Some(Arc::clone(&registry)) });
                routes = routes.merge(crate::accounts::first_run_routes(Arc::clone(&accounts), first));
                host.set_authorizer(Arc::new(crate::modulehost::AccountsAuthorizer(Arc::clone(&accounts))));
                provide_core(&host, &auth_pool, &opts);
                host.provide("core", crate::settings_routes::MODULE_VIEWS, Arc::new(crate::settings_routes::ModuleViews(Arc::clone(&registry))));
                if let Some(front) = &front {
                    host.provide("core", relay_core::caps::CAPTURE, Arc::new(relay_core::caps::CaptureCap(Arc::new(crate::modulehost::AppCapture(front.clone())))));
                }
                host.provide("core", relay_core::caps::PAGES, Arc::new(relay_core::caps::PagesCap(Arc::new(crate::modulehost::ModulePages { accounts: Arc::clone(&accounts), registry: Arc::clone(&registry), config_path: opts.config_path.clone() }))));
                let mut audio_api = None;
                if opts.rust_audio {
                    let app = match (&opts.upstream, &opts.token) {
                        (Some(base), Some(token)) if !token.is_empty() => Some(crate::pyapp::PyApp::new(base, token)),
                        _ => None,
                    };
                    if let Some(api) = crate::audio::start(auth_pool, Arc::clone(&accounts), &opts.config_path, app, shutdown.clone()).await {
                        host.provide("core", relay_core::lanes::LANES, Arc::new(relay_core::lanes::LanesCap(Arc::new(crate::lanescap::CoreLanes::new(Arc::clone(&api.bus))))));
                        host.provide(
                            "core",
                            relay_core::routes::ROUTES,
                            Arc::new(relay_core::routes::RoutesCap(Arc::new(crate::routescap::CoreRoutes { routing: Arc::clone(&api.routing), channels: Arc::clone(&api.channels) }))),
                        );
                        if let Some(token) = opts.token.as_deref().filter(|t| !t.is_empty()) {
                            routes = routes.merge(crate::internal::routes(api.clone(), token));
                        }
                        host.provide("core", relay_core::caps::METERING, Arc::new(relay_core::caps::MeteringCap(Arc::new(crate::modcaps::MeteringForModules(Arc::clone(&api.metering))))));
                        audio_api = Some(Arc::clone(&api));
                        routes = routes.merge(crate::audio::routes(api));
                    }
                }
                let mut show_api = None;
                if opts.rust_show {
                    if let Some(api) = crate::show::start(auth_pool_show, Arc::clone(&accounts), &opts.config_path, shutdown.clone()).await {
                        let alerts = Arc::clone(&api.alerts);
                        host.provide(
                            "core",
                            relay_core::screens::ALERTS,
                            Arc::new(relay_core::screens::AlertsCap(Box::new(move || {
                                alerts.state()["buttons"].as_array().into_iter().flatten().filter(|b| b["state"] == "on").map(|b| json!({"id": b["id"], "to": b["name"], "from": b["from"]})).collect()
                            }))),
                        );
                        host.provide("core", relay_core::caps::ALERT_BUTTONS, Arc::new(relay_core::caps::AlertButtonsCap(Arc::new(crate::modcaps::AlertButtonsForModules(Arc::clone(&api.alerts))))));
                        host.provide("core", relay_core::caps::ALERT_EVENTS, Arc::new(relay_core::caps::AlertEventsCap(Arc::new(crate::modcaps::AlertEventsForModules(Arc::clone(&api.alerts))))));
                        host.provide("core", relay_core::caps::PANELS, Arc::new(relay_core::caps::PanelsCap(Arc::new(crate::show::PanelsForModules(Arc::clone(&api.panels))))));
                        // ProPresenter, while it is on: the lyrics a panel may pick, a panel's own timer thresholds, an alert on the stage display.
                        let offers = host.clone();
                        api.panels.set_lyrics_offered(Box::new(move || offers.using::<relay_core::caps::ProOffers>(relay_core::caps::PRO_OFFERS).is_some_and(|o| (o.lyrics)())));
                        let told = host.clone();
                        api.panels.set_on_timers_change(Box::new(move || told.announce(relay_core::caps::PANEL_TIMERS_CHANGED, "")));
                        let staged = host.clone();
                        api.alerts.set_on_stage(Some(Box::new(move |id, text| staged.announce(relay_core::caps::ALERT_STAGE, &json!({"id": id, "text": text}).to_string()))));
                        // A stage message sent: a module that marks it (REAPER) hears it with no import.
                        let messaged = host.clone();
                        api.alerts.add_listener("modules", Box::new(move |d| {
                            if d["event"] == "message.sent" {
                                messaged.announce(relay_core::caps::MESSAGE_SENT, d["text"].as_str().unwrap_or(""));
                            }
                        }));
                        crate::tagacts::provide_show(&host, &api);
                        show_api = Some(Arc::clone(&api));
                        routes = routes.merge(crate::show::routes(api));
                    }
                }
                // Core's channels, whatever the server was started with: modules read them, and the camera screens show their names. The audio
                // bus's own copy when it runs here, so a rename on the gear has one place to be set.
                let channels = match &audio_api {
                    Some(a) => Some(Arc::clone(&a.channels)),
                    None => match relay_audio::check_tables(&core_pool).await {
                        Ok(()) => Some(relay_audio::channels::Channels::new(core_pool.clone())),
                        Err(why) => {
                            tracing::info!("channels are not held here: {why}");
                            None
                        }
                    },
                };
                if let Some(channels) = &channels {
                    let list = crate::modcaps::ChannelList::new(Arc::clone(channels));
                    host.provide("core", relay_core::caps::CHANNELS, Arc::new(relay_core::caps::ChannelsCap(list.clone())));
                    crate::tally::follow_names(Arc::clone(&tally), list, shutdown.clone());
                }
                if opts.rust_captions {
                    match audio_api {
                        Some(audio) => {
                            let app = match (&opts.upstream, &opts.token) {
                                (Some(base), Some(token)) if !token.is_empty() => Some(crate::pyapp::PyApp::new(base, token)),
                                _ => None,
                            };
                            let api = crate::captions::start(crate::captions::Start {
                                acc: Arc::clone(&accounts),
                                bus: Arc::clone(&audio.bus),
                                config: Arc::new(relay_config::Settings::new(&opts.config_path)),
                                state_dir: opts.config_path.parent().map(std::path::Path::to_path_buf).unwrap_or_default(),
                                app,
                                upstream: upstream_for_show.clone(),
                                show: show_api.clone(),
                                sound: Some(Arc::clone(&audio.metering)),
                                net: host.net().clone(),
                                hub: relay_core::hub::Hub::with(relay_captions::redact::factory(), Box::new(relay_captions::clock::wall)),
                                shutdown: shutdown.clone(),
                                registry: Some(Arc::clone(&registry)),
                                host: Some(host.clone()),
                            });
                            crate::tagacts::provide_capture(&host, &api.captions, &api.scheduler);
                            let feed = Arc::clone(&tally);
                            api.streams.provide(relay_show::tally::STREAM, Arc::new(move |_, _| Some(crate::tally::feed(Arc::clone(&feed)))));
                            captions_stream = true;
                            engine_here = Some(Arc::clone(&api.captions));
                            // The engine here is the one capturing, so booth-off and "No sound?" read it even while the app is behind.
                            {
                                let capture = crate::modulehost::EngineCapture { captions: Arc::clone(&api.captions), host: host.clone() };
                                host.provide("core", relay_core::caps::CAPTURE, Arc::new(relay_core::caps::CaptureCap(Arc::new(capture))));
                            }
                            // What a module that records with the service (REAPER) follows: Start and the engine's schedule windows.
                            let (engine, scheduler) = (Arc::clone(&api.captions), Arc::clone(&api.scheduler));
                            host.provide("core", relay_core::caps::STREAM_RUNNING, Arc::new(relay_core::caps::StreamRunningCap(Box::new(move || engine.running()))));
                            host.provide("core", relay_core::caps::SCHEDULE_OPEN, Arc::new(relay_core::caps::ScheduleOpenCap(Box::new(move || scheduler.window_open()))));
                            // Talkback transcribes a lane of the bus on a session of its own, through the captions' backends.
                            host.provide(
                                "core",
                                relay_core::caps::TRANSCRIPTION,
                                Arc::new(relay_core::caps::TranscriptionCap(Arc::new(crate::modcaps::TranscriptionForModules::new(
                                    Arc::clone(&audio.bus),
                                    Arc::clone(&api.settings),
                                    Arc::clone(&api.captions),
                                    Arc::new(relay_captions::net::WebSockets::new(host.net().clone())),
                                )))),
                            );
                            routes = routes.merge(crate::viewer::routes(crate::viewer::Viewer { api: Arc::clone(&api), alerts: show_api.clone(), admin_port: Arc::clone(&panel_port) }));
                            routes = routes.merge(crate::system_routes::routes(crate::system_routes::Ctx { api: Arc::clone(&api), bus: Arc::clone(&audio.bus), serving: Arc::clone(&serving), mix: crate::system_routes::recorder(&api, &audio.bus, &opts.config_path.parent().map(std::path::Path::to_path_buf).unwrap_or_default()) }));
                            if let Some(show) = &show_api {
                                routes = routes.merge(crate::screens_routes::routes(Arc::clone(&api), Arc::clone(show)));
                            }
                            // A module not in Rust offers its widgets in the app only, so boards move once nothing is behind the server.
                            if let (Some(show), None) = (&show_api, &opts.upstream) {
                                routes = routes.merge(crate::boards_routes::routes(crate::boards_routes::Boards { api: Arc::clone(&api), show: Arc::clone(show), audio: Arc::clone(&audio), host: host.clone() }));
                            }
                            routes = routes.merge(crate::captions::routes(api));
                        }
                        None => tracing::error!("captions are served by the app behind this server, not by it: they read the room's audio from the audio bus, which this server is not running"),
                    }
                }
                // With no app behind it, this server holds every module there is, and the helpers' sockets.
                if opts.upstream.is_none() {
                    let hub = Arc::new(crate::helperhub::Hub::new(settings_store, opts.version.clone()));
                    host.provide("core", relay_core::caps::HELPERS, Arc::new(relay_core::caps::HelpersCap(hub.clone())));
                    routes = routes.merge(crate::helperhub::routes(crate::helperhub::Routes { hub, acc: Arc::clone(&accounts), fingerprint: Arc::clone(&fingerprint), shutdown: shutdown.clone() }));
                    routes = routes.merge(crate::modules_routes::routes(Arc::clone(&accounts), Arc::clone(&registry)));
                    match crate::connections_routes::check_tables(&core_pool).await {
                        Ok(()) => routes = routes.merge(crate::connections_routes::routes(crate::connections_routes::Connections { acc: Arc::clone(&accounts), pool: core_pool.clone(), net: host.net().clone(), modules: Arc::clone(&registry), settings: Arc::new(relay_config::Settings::new(&opts.config_path)) })),
                        Err(e) => tracing::error!("connections cannot be set up: {e}"),
                    }
                    match relay_show::gear::check_tables(&core_pool).await {
                        Ok(()) => {
                            let (network, sync) = crate::network_routes::routes(crate::network_routes::Network {
                                acc: Arc::clone(&accounts),
                                host: host.clone(),
                                modules: Arc::clone(&registry),
                                gear: Arc::new(relay_show::gear::Registry::new(core_pool.clone())),
                                places: relay_show::screens::Screens::new(core_pool),
                                settings: Arc::new(relay_config::Settings::new(&opts.config_path)),
                                channels,
                                discovery: true,
                                serving: Arc::clone(&serving),
                            });
                            routes = routes.merge(network);
                            let stop = shutdown.clone();
                            tokio::spawn(async move {
                                loop {
                                    tokio::select! {
                                        () = stop.wait() => break,
                                        () = tokio::time::sleep(crate::network_routes::SYNC_EVERY) => sync.sync_gear().await,
                                    }
                                }
                            });
                        }
                        Err(e) => tracing::error!("the Network page cannot be served: {e}"),
                    }
                }
                feed_alerts = show_api;
                let shell = Arc::new(crate::accounts::Shell { registry: Arc::clone(&registry), front: front.clone() });
                routes = routes.merge(crate::harden::routes::routes(Arc::clone(&hard), Arc::clone(&accounts)));
                routes = routes.merge(crate::accounts::admin_route(Arc::clone(&accounts), shell)).merge(crate::accounts::routes(Arc::clone(&accounts)));
                // Phones: behind the app only when asked, so the app keeps describing the intercom's part of each.
                if opts.rust_phones {
                    routes = routes.merge(crate::accounts::phone_routes(accounts));
                }
            }
            Err(e) => tracing::error!("accounts are served by the app behind this server, not by it: {e}"),
        }
        if !captions_stream {
            routes = routes.merge(crate::tally::routes(tally, feed_alerts, upstream.clone()));
        }
        let mut listener_prefixes = plan.listener_prefixes.clone();
        listener_prefixes.extend(registry.listener_prefixes());
        // The Rust modules' own panel-only prefixes join the app's (`/paging`: a room page lists children's names).
        let mut panel_prefixes = plan.panel_prefixes.clone();
        for p in registry.all_panel_prefixes() {
            if !panel_prefixes.contains(&p) {
                panel_prefixes.push(p);
            }
        }
        let server = Arc::new(
            Server::new(routes, upstream)
                .with_hardening(Arc::clone(&hard))
                .with_prefixes(Prefixes { listener: listener_prefixes, panel: panel_prefixes })
                .with_tls(panel.server_config()),
        );

        server.open(core_spec("viewers", "viewer pages", "viewers", false, &settings.host, settings.port), &net)?;
        if let Err(e) = server.open(core_spec("panel", "operator panel", "crew", true, &settings.admin_host, settings.admin_port), &net) {
            server.close();
            return Err(e);
        }
        if let Some(g) = server.groups().iter().find(|g| g.spec.key == "panel") {
            panel_port.store(g.port, std::sync::atomic::Ordering::Relaxed);
        }
        let mut taken: BTreeSet<u16> = server.groups().iter().map(|g| g.port).collect();
        let mut notices: Vec<String> = Vec::new();

        let mut wanted: Vec<Spec> = Vec::new();
        for l in registry.listeners() {
            let class = if l.listener.traffic.is_empty() { "viewers" } else { l.listener.traffic };
            let (label, policy) = netroute::core_classes().get(class).copied().unwrap_or((class, Policy::Fallback));
            wanted.push(Spec {
                key: format!("{}.{}", l.module, l.listener.name),
                what: format!("{} ({})", l.module_name, l.listener.label),
                traffic: Some(class.to_owned()),
                traffic_label: label.to_owned(),
                policy,
                configured: settings.host.clone(),
                port: l.port,
                secure: false,
                kind: Kind::Module(Arc::new(l.listener.prefixes.iter().map(|p| (*p).to_owned()).collect())),
            });
        }
        for l in &plan.listeners {
            wanted.push(Spec {
                key: l.key.clone(),
                what: l.what.clone(),
                traffic: Some(l.traffic.clone()),
                traffic_label: l.traffic_label.clone(),
                policy: Policy::parse(&l.policy).unwrap_or(Policy::Fallback),
                configured: settings.host.clone(),
                port: l.port,
                secure: false,
                kind: Kind::Module(Arc::new(l.prefixes.clone())),
            });
        }
        for spec in wanted {
            if taken.contains(&spec.port) {
                notices.push(format!(
                    "{} is set to port {}, which Relay already uses, so it is not served. Choose another port in its settings and restart Relay.",
                    spec.what, spec.port
                ));
                continue;
            }
            let what = spec.what.clone();
            match server.open(spec, &net) {
                Ok(()) => {
                    if let Some(g) = server.groups().last() {
                        taken.insert(g.port);
                    }
                }
                Err(e) => notices.push(format!("{e} Choose another port in its settings and restart Relay.")),
            }
            tracing::debug!(listener = %what, "module listener handled");
        }

        // What a module may know about its own listener. Weak: the server's routes hold the host this closure is kept in.
        let opened = Arc::downgrade(&server);
        host.provide(
            "core",
            relay_core::screens::LISTENER_PORTS,
            Arc::new(relay_core::screens::ListenerPorts(Box::new(move |key: &str| opened.upgrade()?.groups().into_iter().find(|g| g.spec.key == key).map(|g| g.port)))),
        );

        let announcer = opts.announce.then(|| Announcer::new(&opts.install_name, &opts.version));
        let app = Arc::new(Self {
            server,
            hard,
            install_name: opts.install_name.clone(),
            registry: Arc::clone(&registry),
            config_path: opts.config_path,
            settings,
            front,
            panel: Mutex::new(panel),
            shown_fingerprint: fingerprint,
            announcer: Mutex::new(announcer),
            notices,
            last_report: Mutex::new(None),
            reported: Mutex::new(false),
            routes_seen: Mutex::default(),
            serving,
            tick: opts.tick,
            shutdown,
            captions: engine_here,
        });
        app.announce(&net);
        app.publish(&net);
        app.report().await;
        Ok(app)
    }

    /// Captions stopped without anyone asking (`Captions::dropped`); the desktop app tells the operator.
    pub fn captions_dropped(&self) -> bool {
        self.captions.as_ref().is_some_and(|c| c.dropped())
    }

    pub fn viewer_port(&self) -> u16 {
        self.find("viewers").map(|g| g.port).unwrap_or(self.settings.port)
    }

    pub fn admin_port(&self) -> u16 {
        self.find("panel").map(|g| g.port).unwrap_or(self.settings.admin_port)
    }

    fn find(&self, key: &str) -> Option<GroupInfo> {
        self.server.groups().into_iter().find(|g| g.spec.key == key)
    }

    pub fn fingerprint(&self) -> String {
        self.panel.lock().map(|p| p.fingerprint().to_owned()).unwrap_or_default()
    }

    /// The notices the admin page shows: a module port that could not open, and each listener's own.
    pub fn notices(&self) -> Vec<String> {
        let mut out = self.notices.clone();
        out.extend(self.server.groups().into_iter().flat_map(|g| g.notes));
        out
    }

    /// The lines printed at start-up (`run.py`).
    pub fn banner(&self) -> Vec<String> {
        let groups = self.server.groups();
        let hosts = |g: &GroupInfo| g.hosts.join(", ");
        let mut out = Vec::new();
        for g in &groups {
            let how = match g.spec.key.as_str() {
                "viewers" => "(plain HTTP)",
                "panel" => "(HTTPS, self-signed)",
                _ => "(plain HTTP)",
            };
            let head = match g.spec.key.as_str() {
                "viewers" => "Viewer pages   -> http://".to_owned(),
                "panel" => "Operator panel -> https://".to_owned(),
                _ => format!("{} -> http://", g.spec.what),
            };
            out.push(format!("{head}{} port {}   {how}", hosts(g), g.port));
        }
        for n in self.notices() {
            out.push(format!("  {n}"));
        }
        if let Ok(panel) = self.panel.lock() {
            let primary = if self.settings.admin_fqdn.is_empty() { None } else { Some(self.settings.admin_fqdn.as_str()) };
            out.extend(panel.banner(primary, self.admin_port(), self.viewer_port()));
        }
        out
    }

    /// Write how Relay is reached now, for the admin shell (`_urls` and `_serving_info` in Python).
    fn publish(&self, net: &Net) {
        let addresses = |class: &str| {
            let (label, policy) = netroute::core_classes().get(class).copied().unwrap_or((class, Policy::Fallback));
            let found = netroute::link_addresses(&netroute::resolve(class, label, policy, &net.network, &net.ports), &net.ports);
            if found.is_empty() {
                vec!["127.0.0.1".to_owned()]
            } else {
                found
            }
        };
        let (viewer_port, admin_port) = (self.viewer_port(), self.admin_port());
        let mut urls: Vec<String> = addresses("viewers").iter().map(|ip| crate::listen::link("http", ip, viewer_port, "")).collect();
        urls.push(crate::listen::link("http", "127.0.0.1", viewer_port, ""));
        let mut hosts = addresses("crew");
        if !self.settings.admin_fqdn.is_empty() {
            hosts.insert(0, self.settings.admin_fqdn.clone());
        }
        let panel_urls: Vec<String> = hosts.iter().map(|h| crate::listen::link("https", h, admin_port, "/admin")).collect();
        let certificate = self.panel.lock().ok().map(|p| p.report());
        let bound = self.server.groups().into_iter().filter_map(|g| Some((g.spec.traffic.clone()?, g.hosts.clone()))).collect();
        if let Ok(mut s) = self.serving.write() {
            s.bound = bound;
            s.urls = urls;
            s.serving = json!({"viewer_port": viewer_port, "admin_port": admin_port, "notices": self.notices(), "panel_urls": panel_urls, "certificate": certificate});
        }
    }

    fn announce(&self, net: &Net) {
        let Ok(mut slot) = self.announcer.lock() else { return };
        if let Some(a) = slot.as_mut() {
            a.update(discovery_ip(net).map(|ip| announce::Where { ip, port: self.viewer_port() }));
        }
    }

    fn build_report(&self) -> Option<Report> {
        let panel = self.panel.lock().ok()?;
        let groups = self
            .server
            .groups()
            .into_iter()
            .map(|g| GroupReport {
                key: g.spec.key.clone(),
                label: g.spec.what.clone(),
                traffic: g.spec.traffic.clone(),
                configured: g.spec.configured.clone(),
                port: g.port,
                secure: g.spec.secure,
                hosts: g.hosts.clone(),
                notes: g.notes.clone(),
                prefixes: match &g.spec.kind {
                    Kind::Module(p) => p.to_vec(),
                    _ => Vec::new(),
                },
            })
            .collect();
        Some(Report {
            viewer_port: self.viewer_port(),
            admin_port: self.admin_port(),
            notices: self.notices.clone(),
            groups,
            certificate: panel.report(),
        })
    }

    /// Tell the app what is bound, when it has changed or the last try failed.
    async fn report(&self) {
        let Some(front) = &self.front else { return };
        let Some(report) = self.build_report() else { return };
        let unchanged = self.last_report.lock().map(|l| l.as_ref() == Some(&report)).unwrap_or(false);
        let delivered = self.reported.lock().map(|r| *r).unwrap_or(false);
        if unchanged && delivered {
            return;
        }
        let ok = front.report(&report).await.is_ok();
        if !ok {
            tracing::debug!("the app did not take the report; trying again at the next look");
        }
        if let Ok(mut r) = self.reported.lock() {
            *r = ok;
        }
        if let Ok(mut l) = self.last_report.lock() {
            *l = Some(report);
        }
    }

    /// One look at the network: move listeners, renew the certificate, re-announce, report.
    pub async fn look(&self) {
        let Ok(cfg) = Config::load(&self.config_path) else { return };
        let net = Net::read(&cfg);
        self.server.rebind(&net).await;
        // The Host list follows the network, and limits the operator changed in config.json apply without a restart. A module's own name for this install
        // (the tunnel's, after enrolling) is saved through the settings store, so the registry's copy is read again first.
        if let Err(e) = self.registry.config().reload() {
            tracing::debug!("config.json could not be read again: {e}");
        }
        self.hard.hosts.set(allowed_hosts(&self.settings, &net, &self.install_name, &self.registry));
        self.hard.set_limits(Limits::read(&cfg.get("security").unwrap_or(Value::Null)));
        let names = names_for(&self.settings, &net);
        if let Ok(mut panel) = self.panel.lock() {
            match panel.refresh(&names) {
                Ok(true) => {
                    tracing::info!(fingerprint = %panel.fingerprint(), "the panel certificate was renewed");
                    if let Ok(mut shown) = self.shown_fingerprint.write() {
                        panel.fingerprint().clone_into(&mut shown);
                    }
                }
                Ok(false) => {}
                Err(e) => tracing::error!("the panel certificate could not be renewed: {e}"),
            }
        }
        self.announce(&net);
        self.publish(&net);
        self.tell_modules(&cfg);
        self.report().await;
    }

    /// Tell each running module whose traffic class (named like the module) now resolves differently (`Module.network_changed`). A module that has just
    /// started is only recorded: it resolved its class itself when it connected.
    fn tell_modules(&self, cfg: &Config) {
        let network = cfg.get("network").unwrap_or(Value::Null);
        let ports = netinfo::interfaces();
        let mut told = Vec::new();
        let mut addresses = std::collections::BTreeMap::new();
        {
            let Ok(mut seen) = self.routes_seen.lock() else { return };
            let running: Vec<&'static str> = self.registry.ids().into_iter().filter(|id| self.registry.running(id)).collect();
            seen.retain(|id, _| running.contains(&id.as_str()));
            for id in running {
                let r = netroute::resolve(id, id, Policy::Fallback, &network, &ports);
                let key = format!("{:?}|{:?}|{}|{}", r.port_id, r.address, r.available, r.fallback);
                addresses.insert(id.to_owned(), r.address.clone());
                if let Some(before) = seen.insert(id.to_owned(), key.clone()) {
                    if before != key {
                        told.push(id);
                    }
                }
            }
        }
        for id in told {
            self.registry.network_changed(id);
        }
        if let Ok(mut s) = self.serving.write() {
            s.told = addresses;
        }
    }

    /// Look every tick until shutdown, then stop accepting and say goodbye on the LAN.
    pub async fn run(self: Arc<Self>) {
        loop {
            tokio::select! {
                () = self.shutdown.wait() => break,
                () = tokio::time::sleep(self.tick) => self.look().await,
            }
        }
        self.server.close();
        if let Ok(mut slot) = self.announcer.lock() {
            if let Some(a) = slot.as_mut() {
                a.stop();
            }
        }
    }
}

/// Ask the app for its listeners until it answers (it starts at the same time) or the wait is over.
async fn wait_for_plan(front: &Front, shutdown: &Shutdown) -> AppPlan {
    let deadline = tokio::time::Instant::now() + APP_WAIT;
    loop {
        match front.plan().await {
            Ok(plan) => return plan,
            Err(why) => {
                if tokio::time::Instant::now() >= deadline || shutdown.is_triggered() {
                    tracing::warn!("{why}; serving without the app's module listeners");
                    return AppPlan::default();
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }
}

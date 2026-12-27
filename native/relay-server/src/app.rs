//! Start-up and the watch over the network: open the listeners, mint or reuse the panel certificate, announce on the LAN, and
//! write down what is really bound for the admin page. Then, every few seconds, look
//! again: a route changed on the Network page, a port whose address moved, a laptop on a new Wi-Fi network. Each moves a
//! listener, re-mints the certificate if its names no longer fit, or re-announces.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use relay_core::{Config, Host, Registry, Shutdown};
use serde_json::{json, Value};

use crate::announce::{self, Announcer};
use crate::gate::{Kind, Prefixes};
use crate::harden::{Hardening, Limits};
use crate::listen::{DEFAULT_ADMIN_PORT, DEFAULT_VIEWER_PORT};
use crate::netinfo;
use crate::netroute::{self, Policy};
use crate::serve::{GroupInfo, Net, Server, Spec};
use crate::spare::{active::Seen, Spare};
use crate::tls::{self, Names, Panel};

/// How often the machine's network is read again (Python's `netinfo.POLL_SECONDS`).
pub const TICK: Duration = Duration::from_secs(5);

pub struct Options {
    pub config_path: PathBuf,
    /// The one store of `config_path`, shared with the modules' `Host`: one cache and one lock.
    pub settings: Arc<relay_config::Settings>,
    /// The folder holding `static/`, `templates/` and `modules/<id>/{static,templates}/` (`app/`), #654.
    pub app_dir: PathBuf,
    pub version: String,
    pub install_name: String,
    pub announce: bool,
    pub tick: Duration,
    /// [`crate::launch`] turns this on; it is off only for a test that must not open the sound cards. Runs the audio bus,
    /// routes and meters (#657), and with them live captions (#659): the room's audio is a lane of the bus.
    pub audio: bool,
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
        Self::from_get(|key| cfg.get(key))
    }

    /// The same from a whole config.json.
    pub fn from_value(cfg: &Value) -> Self {
        Self::from_get(|key| cfg.get(key).cloned())
    }

    fn from_get(get: impl Fn(&str) -> Option<Value>) -> Self {
        let text = |key: &str, default: &str| get(key).and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| default.to_owned());
        let number = |key: &str, default: u16| {
            get(key)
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
    /// What panels know this install by, as the server started.
    install_name: String,
    registry: Arc<Registry>,
    /// The module listeners there were at start-up; one a module switched on later waits for a restart.
    wanted_listeners: BTreeSet<String>,
    config_path: PathBuf,
    settings: Settings,
    /// The settings store, to say when config.json cannot be read.
    store: Arc<relay_config::Settings>,
    panel: Mutex<Panel>,
    /// The certificate's fingerprint as the Helpers page gets it.
    shown_fingerprint: crate::helperhub::Fingerprint,
    announcer: Mutex<Option<Announcer>>,
    /// The network as the last announcement saw it.
    network_now: Mutex<Option<Net>>,
    notices: Vec<String>,
    /// Where each running module's traffic class went out by at the last look, to tell a module when that moves.
    routes_seen: Mutex<std::collections::BTreeMap<String, String>>,
    /// The modules' network handle, and the network as it was when its kept connections were made.
    outbound: relay_core::Net,
    network_seen: Mutex<String>,
    tick: Duration,
    shutdown: Shutdown,
    /// The captions engine, when it runs in this server.
    captions: Option<Arc<relay_captions::engine::Captions>>,
    campus: Option<Arc<crate::campus::Campus>>,
    host: Host,
    /// This computer's part in a pair of two (#1136).
    spare: Option<Arc<Spare>>,
    /// The account database, for [`App::close_database`].
    database: Option<sqlx::SqlitePool>,
}

/// `relay.db`: `RELAY_DATABASE` when set, else beside config.json (`app/db.py` `path`).
pub(crate) fn database_path() -> PathBuf {
    match std::env::var("RELAY_DATABASE").map(|v| v.trim().to_owned()) {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => relay_core::paths::state_dir().join("relay.db"),
    }
}

/// What modules are handed through `Host` (#660): the database, the screens, the app folder and the addresses this machine is reached at.
fn provide_core(host: &relay_core::Host, pool: &sqlx::SqlitePool, gear: &Arc<relay_show::gear::Registry>, opts: &Options) {
    use relay_core::screens::{AppDir, LinksCap, ScreensCap, APP_DIR, DB, LINKS, SCREENS};
    let cap = crate::gearcap::CoreGear { gear: Arc::clone(gear), places: relay_show::screens::Screens::new(pool.clone()) };
    host.provide("core", relay_core::gear::GEAR, Arc::new(relay_core::gear::GearCap(Arc::new(cap))));
    host.provide("core", DB, Arc::new(pool.clone()));
    host.provide("core", relay_core::caps::INTERFACES, Arc::new(crate::modcaps::interfaces_for_modules()));
    // Teams and positions Planning Center lists, kept in `directory_items` (#525); it reads them again when the followed plans change.
    let directory = crate::modcaps::DirectoryStore::new(pool.clone(), host.clone());
    directory.listen();
    host.provide("core", relay_core::caps::DIRECTORY, Arc::new(relay_core::caps::DirectoryCap(directory)));
    host.provide("core", SCREENS, Arc::new(ScreensCap(Arc::new(relay_show::screens::Screens::new(pool.clone())))));
    host.provide("core", relay_core::screens::BUILDINGS, Arc::new(relay_core::screens::BuildingsCap(Arc::new(relay_show::org::Org::new(pool.clone())))));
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
    let label = netroute::core_classes().get("crew").map_or("crew", |c| c.0);
    let resolved = netroute::resolve("crew", label, Policy::Fallback, &net.network, &net.ports);
    netroute::link_addresses(&resolved, &net.ports)
}

/// The names a request's `Host` may carry: this machine's addresses and names (the ones on the panel certificate).
/// Plus the `.local` name Relay announces itself under, which a phone that found it by Bonjour may use.
fn allowed_hosts(settings: &Settings, net: &Net, install_name: &str, registry: &Registry, spare: Option<&Spare>) -> Vec<String> {
    let names = names_for(settings, net, spare);
    let announced = format!("{}.local", announce::host_label(install_name));
    // A module that is on may add the name its own traffic arrives under (the remote-access tunnel's public host name).
    names.dns.into_iter().chain(names.ips).chain(std::iter::once(announced)).chain(registry.hosts()).collect()
}

/// The certificate's names. With a spare they are both computers', so the one certificate goes on being right after a takeover.
fn names_for(settings: &Settings, net: &Net, spare: Option<&Spare>) -> Names {
    let other = spare.map_or_default(Spare::names);
    let addresses: Vec<String> = crew_addresses(net).into_iter().chain(other.ips).collect();
    let mut names = tls::names(&settings.admin_fqdn, &netinfo::lan_ips(&net.ports), &addresses);
    for name in other.dns {
        if !names.dns.iter().any(|d| d.eq_ignore_ascii_case(&name)) {
            names.dns.push(name);
        }
    }
    names
}

/// The discovery network's addresses: the "discovery" class's port when it is routed, else the LAN addresses.
fn discovery_ips(net: &Net) -> Vec<String> {
    let label = netroute::core_classes().get("discovery").map_or("discovery", |c| c.0);
    let resolved = netroute::resolve("discovery", label, Policy::Fallback, &net.network, &net.ports);
    netroute::link_addresses(&resolved, &net.ports)
}

/// How often captions are tried again after a takeover, a tick apart.
const RESUME_TRIES: u32 = 6;

/// How long a refused connection is shown on the admin page.
const REFUSALS_SHOWN: u64 = 600;

impl App {
    /// Open everything. Fails with a plain sentence when the viewer or panel port cannot be opened at all.
    pub async fn start(opts: Options, registry: Arc<Registry>, host: Host, shutdown: Shutdown) -> Result<Arc<Self>, String> {
        let cfg = Config::load(&opts.config_path).map_err(|e| format!("{e}"))?;
        let settings = Settings::read(&cfg);
        let serving = crate::system_routes::SharedServing::default();
        let panel_port = Arc::new(std::sync::atomic::AtomicU16::new(settings.admin_port));
        let net = Net::read(&cfg);
        let (install_name, install_id) = announce::identity(&opts.settings, &opts.install_name);

        // Offered by `launch`; a server a test starts by itself has none.
        let spare = host.using::<Spare>(crate::spare::SPARE);
        let panel = Panel::start(&tls::cert_dir(), &settings.admin_fqdn, &names_for(&settings, &net, spare.as_deref()))?;
        let fingerprint: crate::helperhub::Fingerprint = Arc::new(std::sync::RwLock::new(panel.fingerprint().to_owned()));
        // The public key's pin, which a signed-in phone is told: it stays through renewals.
        let key_pin = panel.key_pin();
        let hard = Hardening::new(Limits::read(&cfg.get("security").unwrap_or(Value::Null)));
        hard.hosts.set(allowed_hosts(&settings, &net, &install_name, &registry, spare.as_deref()));
        // The operator port and its certificate, for a panel that talks to a module over HTTPS (#313).
        let (served, port) = (Arc::clone(&fingerprint), Arc::clone(&panel_port));
        host.provide("core", relay_core::caps::PANEL_CERT, Arc::new(relay_core::caps::PanelCert {
            fingerprint: Box::new(move || served.read().map_or_default(|f| f.clone())),
            port: Box::new(move || port.load(std::sync::atomic::Ordering::Relaxed)),
        }));
        let mut routes = registry.routes().merge(crate::statics::routes(&opts.app_dir));
        // Which cameras are on program and preview: the switcher modules publish into it, `/stream?stream=tally` reads it.
        let tally = Arc::new(relay_show::tally::Tally::new());
        host.provide("core", relay_core::caps::TALLY, Arc::new(relay_core::caps::TallyCap(Arc::new(crate::modcaps::TallyForModules(Arc::clone(&tally))))));
        // `/stream` is the caption engine's when it starts here, and `tally.rs`'s otherwise.
        let (mut captions_stream, mut feed_alerts) = (false, None);
        let mut door = None;
        let mut engine_here = None;
        let mut campus_here = None;
        // Where a command sends its request: these routes, once they are all here.
        let mut command_router = None;
        // Accounts (#655): the sign-in forms and the account, token, device and audit routes. When the database cannot be used
        // (an older file than this server reads, a disk problem) the server says why and serves without them.
        let mut database = None;
        match relay_auth::Auth::open(&database_path(), relay_auth::Cost::standard()).await {
            Ok(auth) => {
                database = Some(auth.pool().clone());
                let auth_pool = auth.pool().clone();
                // Every sign-in of a user ended (password changed, account turned off, sign out everywhere): tell the modules that hold a stream for them.
                let signed_out = host.clone();
                auth.on_signed_out(move |id| signed_out.announce(relay_core::caps::USER_SIGNED_OUT, &id.to_string()));
                let auth_pool_show = auth.pool().clone();
                let core_pool = auth.pool().clone();
                let accounts = crate::accounts::Accounts::new(auth, crate::pages::Pages::new(&opts.app_dir), opts.config_path.clone());
                accounts.set_rejections(Arc::clone(&hard.rejections));
                let sessions = Arc::clone(&accounts);
                hard.set_operators(Box::new(move |headers| {
                    let sessions = Arc::clone(&sessions);
                    Box::pin(async move { sessions.is_operator(&headers).await })
                }));
                accounts.set_host(host.clone());
                let settings_store = Arc::clone(&opts.settings);
                for module in registry.modules() {
                    for field in module.secret_settings() {
                        settings_store.add_secret(module.manifest().settings_key, field);
                    }
                }
                accounts.set_settings(Arc::clone(&settings_store));
                // The database is kept: the audit log pruned and a backup each day (#664).
                let state_dir = opts.config_path.parent().map_or_default(std::path::Path::to_path_buf);
                let backups = crate::dbbackup::backups_dir(&state_dir);
                routes = routes.merge(crate::dbbackup::routes(Arc::clone(&accounts), backups.clone()));
                let held = crate::dbbackup::hold(&database_path());
                tokio::spawn(crate::dbbackup::run(accounts.auth.clone(), Arc::clone(&settings_store), backups, held, shutdown.clone()));
                accounts.announce_first_run().await;
                let first = Arc::new(crate::accounts::FirstRun { app_dir: opts.app_dir.clone(), registry: Some(Arc::clone(&registry)), spare: spare.clone() });
                if let Some(spare) = &spare {
                    let shown = Arc::clone(spare);
                    host.provide("core", "ready.core.spare", Arc::new(relay_core::caps::Readiness { label: "Spare server", check: Box::new(move || shown.readiness()) }));
                    routes = routes.merge(crate::spare::routes::routes(crate::spare::routes::Routes { acc: Arc::clone(&accounts), spare: Arc::clone(spare), serving: Arc::clone(&serving) }));
                }
                routes = routes.merge(crate::accounts::first_run_routes(Arc::clone(&accounts), first));
                host.set_authorizer(Arc::new(crate::modulehost::AccountsAuthorizer(Arc::clone(&accounts))));
                // The incident timeline (#1147): offered before anything that reports to it, and fed the operator actions of the audit log.
                let timeline = crate::timeline::Store::start(auth_pool.clone(), &host, shutdown.clone());
                host.provide("core", crate::timeline::STORE, Arc::clone(&timeline));
                let told = host.clone();
                let owners = Arc::clone(&registry);
                accounts.auth.on_recorded(move |written| crate::timeline::from_audit(&told, &owners, written));
                let cued = host.clone();
                host.listen("core", relay_core::caps::CUE_HEARD, Arc::new(move |arg: &str| {
                    let cue: serde_json::Value = serde_json::from_str(arg).unwrap_or_default();
                    if let Some(name) = cue["name"].as_str() {
                        relay_core::timeline::add(&cued, "cues", relay_core::timeline::Kind::Cue, relay_core::timeline::Level::Info, &format!("Cue heard: {name}"));
                    }
                }));
                routes = routes.merge(crate::timeline::routes(timeline, Arc::clone(&accounts)));
                // The command registry (#324): what can be done to Relay, sent to these same routes when one is run.
                command_router = Some(crate::commands::provide_dispatch(&host, Arc::clone(&accounts)));
                routes = routes.merge(crate::commands::routes(host.clone(), Arc::clone(&accounts)));
                // One registry for the Network page and the modules, so "one change to gear at a time" holds across both.
                let gear_registry = Arc::new(relay_show::gear::Registry::new(auth_pool.clone()));
                provide_core(&host, &auth_pool, &gear_registry, &opts);
                host.provide("core", relay_core::finds::FINDS, Arc::new(relay_core::finds::FindsCap(Arc::clone(&registry) as _)));
                host.provide("core", relay_core::finds::LOOK, Arc::new(relay_core::finds::LookCap(Arc::new(crate::net::look::Around(host.net().clone())))));
                host.provide("core", crate::settings_routes::MODULE_VIEWS, Arc::new(crate::settings_routes::ModuleViews(Arc::clone(&registry))));
                host.provide("core", relay_core::caps::PAGES, Arc::new(relay_core::caps::PagesCap(Arc::new(crate::modulehost::ModulePages { accounts: Arc::clone(&accounts), registry: Arc::clone(&registry), config_path: opts.config_path.clone(), install_name: opts.install_name.clone() }))));
                let mut audio_api = None;
                let mut scheduler_here = None;
                if opts.audio {
                    if let Some(api) = crate::audio::start(auth_pool, Arc::clone(&accounts), Arc::clone(&settings_store), shutdown.clone()).await {
                        host.provide("core", relay_core::lanes::LANES, Arc::new(relay_core::lanes::LanesCap(Arc::new(crate::lanescap::CoreLanes::new(Arc::clone(&api.bus))))));
                        host.provide(
                            "core",
                            relay_core::routes::ROUTES,
                            Arc::new(relay_core::routes::RoutesCap(Arc::new(crate::routescap::CoreRoutes { routing: Arc::clone(&api.routing), channels: Arc::clone(&api.channels) }))),
                        );
                        host.provide("core", relay_core::caps::METERING, Arc::new(relay_core::caps::MeteringCap(Arc::new(crate::modcaps::MeteringForModules(Arc::clone(&api.metering))))));
                        audio_api = Some(Arc::clone(&api));
                        routes = routes.merge(crate::audio::routes(api));
                        crate::commands::offer_routes(&host);
                    }
                }
                let mut show_api = None;
                if let Some(api) = crate::show::start(auth_pool_show, Arc::clone(&accounts), Arc::clone(&settings_store), shutdown.clone()).await {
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
                        // Which panels have checked in, on the pre-service check.
                        let checked_in = Arc::clone(&api.panels);
                        host.provide("core", "ready.core.panels", Arc::new(relay_core::caps::Readiness {
                            label: "Caption panels",
                            check: Box::new(move || checked_in.listing().iter().map(|p| {
                                let on = p["online"] == serde_json::Value::Bool(true);
                                json!({"name": p["name"], "ok": on, "detail": if on { "Checked in" } else { "Not checked in" }})
                            }).collect()),
                        }));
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
                        crate::commands::offer_show(&host);
                        crate::screens_routes::offer_schedule_users(&host, &api);
                        let planned = host.clone();
                        api.set_followed_service_types(Box::new(move || planned.using::<relay_core::caps::PlanCap>(relay_core::caps::PLAN).map_or_else(Vec::new, |p| (p.service_types)())));
                        let live = host.clone();
                        api.add_busy(Box::new(move || live.using::<relay_core::caps::PlanLiveCap>(relay_core::caps::PLAN_LIVE).is_some_and(|p| (p.0)())));
                        show_api = Some(Arc::clone(&api));
                        routes = routes.merge(crate::buttons::routes(host.clone()));
                        routes = routes.merge(crate::show::routes(api));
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
                // Taken here: the audio API is moved into the captions routes below.
                let routing = audio_api.as_ref().map(|a| Arc::clone(&a.routing));
                if let Some(channels) = &channels {
                    let list = crate::modcaps::ChannelList::new(Arc::clone(channels));
                    host.provide("core", relay_core::caps::CHANNELS, Arc::new(relay_core::caps::ChannelsCap(std::sync::Arc::clone(&list) as _)));
                    crate::tally::follow_names(Arc::clone(&tally), list, shutdown.clone());
                }
                if opts.audio {
                    if let Some(audio) = audio_api {
                        let api = crate::captions::start(crate::captions::Start {
                            acc: Arc::clone(&accounts),
                            bus: Arc::clone(&audio.bus),
                            config: Arc::clone(&settings_store),
                            state_dir: opts.config_path.parent().map_or_default(std::path::Path::to_path_buf),
                            show: show_api.clone(),
                            sound: Some(Arc::clone(&audio.metering)),
                            net: host.net().clone(),
                            hub: relay_core::hub::Hub::with(relay_captions::redact::factory(), Box::new(relay_captions::clock::wall)),
                            shutdown: shutdown.clone(),
                            registry: Some(Arc::clone(&registry)),
                            host: Some(host.clone()),
                        });
                        crate::tagacts::provide_capture(&host, &api.campus);
                        campus_here = Some(Arc::clone(&api.campus));
                        if let Some(show) = &show_api {
                            let campus = Arc::clone(&api.campus);
                            show.add_busy(Box::new(move || campus.all().iter().any(|site| site.captions.running())));
                        }
                        crate::commands::offer_captions(&host);
                        if show_api.is_some() {
                            crate::commands::offer_screens(&host);
                        }
                        scheduler_here = Some(Arc::clone(&api.scheduler));
                        let starts = Arc::clone(&api.scheduler);
                        host.provide("core", relay_core::caps::PLAN_STARTS, Arc::new(relay_core::caps::PlanStartsCap(Box::new(move |from, to| starts.with_plan(|plan| plan.map_or_default(|p| p(from, to)))))));
                        let (feed, feed_stop) = (Arc::clone(&tally), shutdown.clone());
                        api.streams.provide(relay_show::tally::STREAM, Arc::new(move |q, _| Some(crate::tally::feed_for(Arc::clone(&feed), q, feed_stop.clone()))));
                        // The panels' clock view (#222): the schedules, the panel's own thresholds and the speaker timer.
                        let (clock_scheds, clock_host, clock_show, clock_stop) = (Arc::clone(&api.scheduler), host.clone(), show_api.clone(), shutdown.clone());
                        let clocks = Arc::new(crate::clock::Feeds::default());
                        api.streams.provide(
                            crate::clock::STREAM,
                            Arc::new(move |q, _| {
                                let panel = q.get("panel").unwrap_or("").to_owned();
                                let (scheduler, host, shown) = (Arc::clone(&clock_scheds), clock_host.clone(), clock_show.clone());
                                let feeds = Arc::clone(&clocks);
                                // A panel set to no service type times its own building's (#1026).
                                let building = q.get("building").unwrap_or("").to_owned();
                                let source = crate::clock::Source {
                                    key: Box::new(move || crate::clock::Key {
                                        service_type: shown.as_ref().and_then(|s| s.panels.service_type(&panel)).filter(|t| !t.is_empty()).unwrap_or_else(|| building.clone()),
                                        thresholds: shown.as_ref().and_then(|s| s.panels.timer_settings(&panel)).map_or_default(|t| t.to_string()),
                                    }),
                                    read: Box::new(move |key| {
                                        let (scheds, tz) = scheduler.setup();
                                        let thresholds = serde_json::from_str::<serde_json::Value>(&key.thresholds).ok();
                                        let speaker = host.using::<relay_core::caps::PlanItemLeftCap>(relay_core::caps::PLAN_ITEM_LEFT).and_then(|c| (c.0)(&key.service_type));
                                        scheduler.with_plan(|plan| feeds.read(relay_captions::clock::wall(), &scheds, &tz, plan, thresholds.as_ref(), speaker.as_ref()))
                                    }),
                                };
                                Some(crate::clock::feed(Arc::clone(&clocks), Arc::new(source), clock_stop.clone()))
                            }),
                        );
                        // The panels' Buttons view (#223, #380): whatever a module offers to press.
                        let (buttons_host, buttons_stop) = (host.clone(), shutdown.clone());
                        api.streams.provide(
                            crate::buttons::STREAM,
                            Arc::new(move |q, _| Some(crate::buttons::feed(crate::buttons::reader(buttons_host.clone(), q.get("page").map(str::to_owned)), buttons_stop.clone()))),
                        );
                        captions_stream = true;
                        engine_here = Some(Arc::clone(&api.captions));
                        // Booth-off and "No sound?" read the engine.
                        {
                            let capture = crate::modulehost::EngineCapture { captions: Arc::clone(&api.captions), host: host.clone() };
                            host.provide("core", relay_core::caps::CAPTURE, Arc::new(relay_core::caps::CaptureCap(Arc::new(capture))));
                        }
                        // What a module that records with the service (REAPER) follows: Start and the engine's schedule windows.
                        let (engine, scheduler) = (Arc::clone(&api.captions), Arc::clone(&api.scheduler));
                        host.provide("core", relay_core::caps::STREAM_RUNNING, Arc::new(relay_core::caps::StreamRunningCap(Box::new(move || engine.running()))));
                        let windows = Arc::clone(&scheduler);
                        host.provide("core", relay_core::caps::SCHEDULE_OPEN, Arc::new(relay_core::caps::ScheduleOpenCap(Box::new(move || scheduler.window_open()))));
                        // Talkback starts and stops with the same services (#841).
                        host.provide(
                            "core",
                            relay_core::caps::SCHEDULE_WINDOWS,
                            Arc::new(relay_core::caps::ScheduleWindowsCap(Box::new(move |from, to| windows.windows_between(from, to)))),
                        );
                        // Talkback transcribes a lane of the bus on a session of its own, through the captions' backends.
                        host.provide(
                            "core",
                            relay_core::caps::TRANSCRIPTION,
                            Arc::new(relay_core::caps::TranscriptionCap(Arc::new(crate::modcaps::TranscriptionForModules::new(
                                Arc::clone(&audio.bus),
                                Arc::clone(&api.settings),
                                Arc::clone(&api.captions),
                                Arc::clone(&api.offline) as _,
                            )))),
                        );
                        routes = routes.merge(crate::viewer::routes(crate::viewer::Viewer { api: Arc::clone(&api), alerts: show_api.clone(), admin_port: Arc::clone(&panel_port) }));
                        let state_dir = opts.config_path.parent().map_or_default(std::path::Path::to_path_buf);
                        let mix = crate::system_routes::recorder(&api, &audio.bus, &state_dir);
                        routes = routes.merge(crate::levels_routes::routes(crate::levels_routes::start(&api, &audio.metering, &mix, &state_dir)));
                        routes = routes.merge(crate::system_routes::routes(crate::system_routes::Ctx { api: Arc::clone(&api), bus: Arc::clone(&audio.bus), serving: Arc::clone(&serving), mix }));
                        if let Some(show) = &show_api {
                            routes = routes.merge(crate::screens_routes::routes(Arc::clone(&api), Arc::clone(show)));
        routes = routes.merge(crate::org_routes::routes(Arc::clone(&api), Arc::clone(show)));
                        }
                        if let Some(show) = &show_api {
                            routes = routes.merge(crate::boards_routes::routes(crate::boards_routes::Boards { api: Arc::clone(&api), show: Arc::clone(show), audio: Arc::clone(&audio), host: host.clone() }));
                        }
                        routes = routes.merge(crate::captions::routes(api));
                    } else { tracing::error!("captions cannot be served: they read the room's audio from the audio bus, which is not running") }
                }
                // The helpers' sockets, the Modules, Connections and Network pages.
                {
                    let hub = Arc::new(crate::helperhub::Hub::new(Arc::clone(&settings_store), opts.version.clone()).with_key_pin(key_pin.clone()));
                    if let Some(spare) = spare.clone() {
                        let (told, port, stop) = (Arc::clone(&hub), Arc::clone(&panel_port), shutdown.clone());
                        tokio::spawn(async move {
                            loop {
                                told.answers_at(spare.answers_at(port.load(std::sync::atomic::Ordering::Relaxed)));
                                tokio::select! {
                                    () = stop.wait() => break,
                                    () = tokio::time::sleep(crate::spare::FACTS) => {}
                                }
                            }
                        });
                    }
                    host.provide("core", relay_core::caps::HELPERS, Arc::new(relay_core::caps::HelpersCap(std::sync::Arc::clone(&hub) as _)));
                    routes = routes.merge(crate::helperhub::routes(crate::helperhub::Routes { hub, acc: Arc::clone(&accounts), fingerprint: Arc::clone(&fingerprint), serving: Arc::clone(&serving), shutdown: shutdown.clone() }));
                    routes = routes.merge(crate::modules_routes::routes(Arc::clone(&accounts), Arc::clone(&registry)));
                    match crate::connections_routes::check_tables(&core_pool).await {
                        Ok(()) => {
                            let saved = Arc::new(crate::connections_routes::SavedLinks(core_pool.clone()));
                            host.provide("core", relay_core::caps::SERIAL_CONNECTIONS, Arc::new(relay_core::caps::SerialConnectionsCap(saved)));
                            routes = routes.merge(crate::connections_routes::routes(crate::connections_routes::Connections { acc: Arc::clone(&accounts), pool: core_pool.clone(), net: host.net().clone(), modules: Arc::clone(&registry), settings: Arc::clone(&settings_store) }));
                        }
                        Err(e) => tracing::error!("connections cannot be set up: {e}"),
                    }
                    match relay_show::gear::check_tables(&core_pool).await {
                        Ok(()) => {
                            let (network, sync) = crate::network_routes::routes(crate::network_routes::Network {
                                acc: Arc::clone(&accounts),
                                host: host.clone(),
                                modules: Arc::clone(&registry),
                                gear: Arc::clone(&gear_registry),
                                places: relay_show::screens::Screens::new(core_pool),
                                settings: Arc::clone(&settings_store),
                                channels,
                                routing,
                                scan: Some(crate::network_routes::mdns()),
                                ages: crate::network_routes::Ages::default(),
                                serving: Arc::clone(&serving),
                            });
                            crate::netops_routes::offer(&sync);
                            routes = routes.merge(network).merge(crate::netops_routes::routes(Arc::clone(&sync)));
                            let stop = shutdown.clone();
                            tokio::spawn(async move {
                                crate::netops_routes::forget_alerted(&sync).await;
                                loop {
                                    tokio::select! {
                                        () = stop.wait() => break,
                                        () = tokio::time::sleep(crate::network_routes::SYNC_EVERY) => {
                                            sync.sync_gear().await;
                                            crate::netops_routes::watch(&sync).await;
                                        }
                                    }
                                }
                            });
                        }
                        Err(e) => tracing::error!("the Network page cannot be served: {e}"),
                    }
                }
                // Rules over what core and the modules report and offer (#933).
                let demo = std::env::var("RELAY_DEMO").is_ok_and(|v| v == "1");
                crate::commands::provide_ai(&host, Arc::clone(&settings_store), demo);
                let engine = crate::automation::Engine::start(host.clone(), Arc::clone(&settings_store), scheduler_here, demo, shutdown.clone());
                crate::automation::watch_modules(host.clone(), Arc::clone(&registry), shutdown.clone());
                if let Some(show) = &show_api {
                    let told = host.clone();
                    show.alerts.add_listener("timeline", Box::new(move |d| crate::timeline::from_alert(&told, d)));
                    let heard = Arc::downgrade(&engine);
                    show.alerts.add_listener("automation", Box::new(move |d| {
                        // `alert.sent` raises a button's alert; any later `alert.*` with a state ends it.
                        let (Some(engine), Some(event), Some(button)) = (heard.upgrade(), d["event"].as_str(), d["button"].as_str()) else { return };
                        if event == "alert.sent" {
                            engine.hear("alert.raised", button);
                        } else if event.starts_with("alert.") {
                            engine.hear("alert.cleared", button);
                        }
                    }));
                    for (kind, label) in [("alert.raised", "An alert is raised"), ("alert.cleared", "An alert ends")] {
                        let alerts = Arc::clone(&show.alerts);
                        relay_core::automation::offer_trigger(&host, "core", kind, relay_core::automation::Trigger {
                            label,
                            values: Box::new(move || alerts.state()["buttons"].as_array().into_iter().flatten().filter_map(|b| b["name"].as_str().map(str::to_owned)).collect()),
                        });
                    }
                }
                routes = routes.merge(crate::automation::routes(engine, Arc::clone(&accounts)));
                feed_alerts = show_api;
                let shell = Arc::new(crate::accounts::Shell { registry: Arc::clone(&registry) });
                routes = routes.merge(crate::harden::routes::routes(Arc::clone(&hard), Arc::clone(&accounts)));
                routes = routes.merge(crate::accounts::admin_route(Arc::clone(&accounts), shell)).merge(crate::accounts::routes(Arc::clone(&accounts)));
                let entry = Arc::new(crate::outside::Door { accounts: Arc::clone(&accounts), registry: Arc::clone(&registry), key_pin: key_pin.clone() });
                routes = routes.merge(axum::Router::new().route(crate::outside::ADDRESS, axum::routing::get(crate::outside::address)).with_state(Arc::clone(&entry)));
                door = Some(entry);
                routes = routes.merge(crate::accounts::phone_routes(accounts));
            }
            Err(e) => tracing::error!("accounts cannot be served: {e}"),
        }
        if !captions_stream {
            routes = routes.merge(crate::tally::routes(tally, feed_alerts, shutdown.clone()));
        }
        if let Some(own) = command_router {
            let _ = own.set(routes.clone());
        }
        // The modules' own panel-only prefixes (`/paging`: a room page lists children's names).
        let panel_prefixes = registry.all_panel_prefixes().into_iter().fold(Vec::new(), |mut all, p| {
            if !all.contains(&p) {
                all.push(p);
            }
            all
        });
        let mut server = Server::new(routes)
            .with_hardening(Arc::clone(&hard))
            .with_prefixes(Prefixes { listener: registry.listener_prefixes(), panel: panel_prefixes })
            .with_tls(panel.server_config());
        if let Some(door) = door {
            server = server.with_outside(door);
        }
        let server = Arc::new(server);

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

        let announcer = opts.announce.then(|| Announcer::new(&install_name, &opts.version, &install_id));
        let wanted_listeners = registry.listeners().iter().map(|l| format!("{}.{}", l.module, l.listener.name)).collect();
        let app = Arc::new(Self {
            server,
            hard,
            install_name,
            registry: Arc::clone(&registry),
            wanted_listeners,
            config_path: opts.config_path,
            settings,
            store: Arc::clone(&opts.settings),
            panel: Mutex::new(panel),
            shown_fingerprint: fingerprint,
            announcer: Mutex::new(announcer),
            network_now: Mutex::new(None),
            notices,
            routes_seen: Mutex::default(),
            outbound: host.net().clone(),
            network_seen: Mutex::default(),
            serving,
            tick: opts.tick,
            database,
            shutdown,
            captions: engine_here,
            campus: campus_here,
            host: host.clone(),
            spare,
        });
        app.announce(&net, None);
        app.publish(&net);
        Ok(app)
    }

    /// Close the database. What a module still holds of it does not keep the file open: the next run of this process may
    /// stand by and replace it, which Windows refuses while it is open.
    pub(crate) async fn close_database(&self) {
        if let Some(pool) = &self.database {
            pool.close().await;
        }
    }

    /// A service is running or its schedule is open: not the moment to replace a certificate that still works.
    fn service_on(&self) -> bool {
        self.captions.as_ref().is_some_and(|c| c.running())
            || self.campus.as_ref().is_some_and(|c| c.others().iter().any(|s| s.captions.running()))
            || self.host.using::<relay_core::caps::ScheduleOpenCap>(relay_core::caps::SCHEDULE_OPEN).is_some_and(|s| (s.0)())
    }

    /// Captions stopped without anyone asking (`Captions::dropped`); the desktop app tells the operator.
    pub fn captions_dropped(&self) -> bool {
        self.captions.as_ref().is_some_and(|c| c.dropped()) || self.campus.as_ref().is_some_and(|c| c.others().iter().any(|s| s.captions.dropped()))
    }

    /// What runs now, for the computer that would take over.
    pub fn seen(&self) -> Seen {
        let on = |running: bool, key: &str| running.then(|| key.to_owned());
        let first = self.captions.iter().filter_map(|c| on(c.running(), ""));
        let others = self.campus.iter().flat_map(|c| c.others()).filter_map(|s| on(s.captions.running(), &s.building));
        Seen { captions: first.chain(others).collect(), listeners: self.server.groups().into_iter().map(|g| (g.spec.key, g.port)).collect() }
    }

    /// Start the captions that ran on the computer this one took over from. A sound card or the network may need a moment.
    pub async fn resume_captions(&self, mut wanted: BTreeSet<String>) {
        let Some(campus) = &self.campus else { return };
        for _ in 0..RESUME_TRIES {
            campus.sync().await;
            for site in campus.all() {
                let key = if site.first { "" } else { site.building.as_str() };
                if !wanted.contains(key) {
                    continue;
                }
                match site.captions.start().await {
                    Ok(_) => {
                        tracing::info!(building = %site.name, "captions go on here");
                        wanted.remove(key);
                    }
                    Err(e) => tracing::warn!(building = %site.name, "captions did not start yet: {}", e.message),
                }
            }
            if wanted.is_empty() {
                return;
            }
            tokio::time::sleep(self.tick).await;
        }
        relay_core::timeline::add(&self.host, "spare", relay_core::timeline::Kind::Stream, relay_core::timeline::Level::Error, "Captions could not be started again after the takeover. Start them by hand.");
    }

    pub fn viewer_port(&self) -> u16 {
        self.find("viewers").map_or(self.settings.port, |g| g.port)
    }

    pub fn admin_port(&self) -> u16 {
        self.find("panel").map_or(self.settings.admin_port, |g| g.port)
    }

    fn find(&self, key: &str) -> Option<GroupInfo> {
        self.server.groups().into_iter().find(|g| g.spec.key == key)
    }

    pub fn fingerprint(&self) -> String {
        self.panel.lock().map_or_default(|p| p.fingerprint().to_owned())
    }

    /// The notices the admin page shows: a module port that could not open, and each listener's own.
    pub fn notices(&self) -> Vec<String> {
        let mut out = self.notices.clone();
        out.extend(self.server.groups().into_iter().flat_map(|g| g.notes));
        if let Ok(panel) = self.panel.lock() {
            if panel.info.renewal_due {
                let ends = panel.info.not_after.get(..10).unwrap_or_default();
                out.push(format!(
                    "The panel certificate ends on {ends}. Relay replaces it at the next start or when no service is running, and browsers will then ask you to trust the new one."
                ));
            }
        }
        let open: BTreeSet<String> = self.server.groups().into_iter().map(|g| g.spec.key).collect();
        for l in self.registry.listeners() {
            let key = format!("{}.{}", l.module, l.listener.name);
            if !open.contains(&key) && !self.wanted_listeners.contains(&key) {
                out.push(format!("{} ({}) opens its own port, {}, only after Relay restarts.", l.module_name, l.listener.label, l.port));
            }
        }
        if let Some(who) = self.hard.rejections.lately(crate::harden::Why::TooManyConnections, REFUSALS_SHOWN) {
            out.push(format!(
                "Relay turned away connections from {who}: too many were open. If many people share that address, raise \"conns_per_viewer\" under \"security\" in config.json."
            ));
        }
        if let Some((told, differs)) = self.announced_for() {
            if differs {
                out.push(format!(
                    "The viewer pages do not answer on the network chosen for discovery, so panels are told {}. Route viewer pages and discovery to the same network port.",
                    told.as_deref().unwrap_or("nothing")
                ));
            }
        }
        if let Some(problem) = self.announcer.lock().ok().and_then(|a| a.as_ref().and_then(Announcer::problem)) {
            out.push(problem.to_owned());
        }
        if let Some(problem) = self.store.problem() {
            out.push(problem.to_owned());
        }
        out.extend(self.spare.iter().flat_map(|s| s.notices()));
        out
    }

    /// The lines printed at start-up (`run.py`).
    pub fn banner(&self) -> Vec<String> {
        let groups = self.server.groups();
        let hosts = |g: &GroupInfo| g.hosts.join(", ");
        let mut out = Vec::new();
        for g in &groups {
            let how = match g.spec.key.as_str() {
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
        // Each ends with "/", so "translation" can be added as it is; the address by itself is the chooser page.
        let mut urls: Vec<String> = addresses("viewers").iter().map(|ip| crate::listen::link("http", ip, viewer_port, "/")).collect();
        urls.push(crate::listen::link("http", "127.0.0.1", viewer_port, "/"));
        let mut hosts = addresses("crew");
        if !self.settings.admin_fqdn.is_empty() {
            hosts.insert(0, self.settings.admin_fqdn.clone());
        }
        let panel_urls: Vec<String> = hosts.iter().map(|h| crate::listen::link("https", h, admin_port, "/admin")).collect();
        let certificate = self.panel.lock().ok().map(|p| p.report());
        let bound = self.server.groups().into_iter().filter_map(|g| Some((g.spec.traffic.clone()?, g.hosts))).collect();
        if let Ok(mut s) = self.serving.write() {
            s.bound = bound;
            s.urls = urls;
            s.serving = json!({"viewer_port": viewer_port, "admin_port": admin_port, "notices": self.notices(), "panel_urls": panel_urls, "certificate": certificate});
        }
    }

    /// The address to announce, and whether it is not on the network chosen for discovery. `None` when not announcing.
    fn announced_for(&self) -> Option<(Option<String>, bool)> {
        self.announcer.lock().ok()?.as_ref()?;
        let viewers = self.find("viewers")?.hosts;
        let network = self.network_now.lock().ok()?.clone()?;
        Some(announce::address_for(&discovery_ips(&network), &viewers))
    }

    fn announce(&self, net: &Net, cfg: Option<&Config>) {
        if let Ok(mut now) = self.network_now.lock() {
            *now = Some(net.clone());
        }
        let Some((at, _)) = self.announced_for() else { return };
        let port = self.viewer_port();
        let Ok(mut slot) = self.announcer.lock() else { return };
        if let Some(a) = slot.as_mut() {
            if let Some(cfg) = cfg {
                a.rename(&announce::name_in(&json!({announce::NAME_KEY: cfg.get(announce::NAME_KEY)}), &self.install_name));
            }
            let modules: BTreeSet<String> = self.registry.listeners().iter().map(|l| format!("{}.{}", l.module, l.listener.name)).collect();
            let listeners = self.server.groups().into_iter().filter(|g| modules.contains(&g.spec.key)).map(|g| (g.spec.key, g.port)).collect();
            a.update(at.map(|ip| announce::Where { ip, port, listeners }));
        }
    }

    /// One look at the network: move listeners, renew the certificate, re-announce, publish.
    pub async fn look(&self) {
        // Reading the file and listing the interfaces both block, and this runs on every tick.
        let path = self.config_path.clone();
        let read = tokio::task::spawn_blocking(move || Config::load(&path).map(|cfg| (Net::read(&cfg), cfg))).await;
        let Ok(Ok((net, cfg))) = read else {
            // Nothing can move on a file that cannot be read, but the page still has to say so.
            if let Some(net) = self.network_now.lock().ok().and_then(|n| n.clone()) {
                self.publish(&net);
            }
            return;
        };
        self.server.rebind(&net).await;
        // The Host list follows the network, and limits the operator changed in config.json apply without a restart. A module's own name for this install
        // (the tunnel's, after enrolling) is saved through the settings store, so the registry's copy is read again first.
        if let Err(e) = self.registry.config().reload() {
            tracing::debug!("config.json could not be read again: {e}");
        }
        self.hard.hosts.set(allowed_hosts(&self.settings, &net, &self.install_name, &self.registry, self.spare.as_deref()));
        self.hard.set_limits(Limits::read(&cfg.get("security").unwrap_or(Value::Null)));
        let names = names_for(&self.settings, &net, self.spare.as_deref());
        let idle = !self.service_on();
        if let Ok(mut panel) = self.panel.lock() {
            match panel.refresh(&names, idle) {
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
        self.announce(&net, Some(&cfg));
        self.publish(&net);
        self.tell_modules(&cfg, &net.ports);
    }

    /// Tell each running module whose traffic class (named like the module) now resolves differently (`Module.network_changed`). A module that has just
    /// started is only recorded: it resolved its class itself when it connected.
    fn tell_modules(&self, cfg: &Config, ports: &[netinfo::Port]) {
        let network = cfg.get("network").unwrap_or(Value::Null);
        // Any change of ports or routes: a kept HTTP connection may now leave the wrong way, whichever class it is for.
        if let Ok(mut before) = self.network_seen.lock() {
            let now = format!("{network}|{ports:?}");
            if *before != now {
                *before = now;
                self.outbound.flush();
            }
        }
        let mut told = Vec::new();
        let mut addresses = std::collections::BTreeMap::new();
        {
            let Ok(mut seen) = self.routes_seen.lock() else { return };
            let running: Vec<&'static str> = self.registry.ids().into_iter().filter(|id| self.registry.running(id)).collect();
            seen.retain(|id, _| running.contains(&id.as_str()));
            for id in running {
                let r = netroute::resolve(id, id, Policy::Fallback, &network, ports);
                let key = format!("{:?}|{:?}|{}|{}", r.port_id, r.address, r.available, r.fallback);
                addresses.insert(id.to_owned(), r.address);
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

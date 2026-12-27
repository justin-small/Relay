//! ProPresenter (#138; ported from `app/modules/propresenter` in #667): follow the slides, put the lyrics and timers on panels and screens, control
//! ProPresenter from the admin page, the slide view and lobby rotation, slide-note tags, and the link to Planning Center (follow the plan,
//! ProPresenter drives Services LIVE). A module (#157): switched on and off at run time; while off it contacts ProPresenter never and adds no route,
//! page, stream or panel feed.
//!
//! Relay only ever talks out to the address the operator typed (through the `propresenter` traffic class's network port); ProPresenter's API has no
//! authentication. Nothing is sent until the operator has switched the integration on and entered an address.

// axum's `Response` is the error half of route helpers: the shape of the Python it ports.

pub const KEY: &str = "propresenter";

pub mod buildings;
pub mod ccli;
pub mod check;
pub mod client;
mod commands;
pub mod control;
pub mod discover;
pub mod extras;
pub mod finds;
pub mod objects;
pub mod plsongs;
pub mod feeds;
pub mod follower;
pub mod lobby;
pub mod messages;
pub mod pclink;
pub mod plmatch;
pub mod ppfile;
pub mod routes;
pub mod routes_ctl;
pub mod settings;
pub mod signagesync;
pub mod signagetags;
pub mod slidetags;
pub mod songparse;
pub mod songs;
pub mod tagactions;
pub mod view;
pub mod web;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use axum::http::HeaderMap;
use axum::response::Response;
use axum::Router;
use relay_core::caps::{BoardFollow, BOARD_FOLLOW, ProMessages, PRO_MESSAGES, FeedExtra, ProOffers, FEED_EXTRA, PLAN_CHANGED, SignageLayer, ALERT_STAGE, PANEL_TIMERS_CHANGED, PRO_OFFERS, SIGNAGE_LAYER};
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, CrewTab, Health, HealthState, Host, Manifest, Module, Permission};
use serde_json::{json, Value};

use crate::client::Client;
use crate::control::Control;
use crate::feeds::{LyricsFeed, TimersFeed};
use crate::lobby::Lobby;
use crate::pclink::Link;
use crate::view::View;
use crate::follower::{Follower, MakeClient, Timing};
use crate::routes::Ctx;
use crate::signagetags::SignageTags;
use crate::slidetags::Tags;

pub const LYRICS_STREAM: &str = "lyrics";
pub const TIMERS_STREAM: &str = "pptimers";

pub const MANIFEST: Manifest = Manifest {
    id: "propresenter",
    name: "ProPresenter",
    version: "1.2.0",
    summary: "Follows ProPresenter's slides: lyrics and timers on panels and screens, control from this page, the slide view and lobby rotation, slide-note tags, and the link to Planning Center.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#propresenter",
    uses: &["planning_center", "signage"],
    route_prefixes: &["/api/admin/propresenter", "/api/stage/live", "/stage"],
    renamed_from: "",
    section: "Show",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "propresenter.view", label: "See ProPresenter slides, playlists and status", group: "ProPresenter", min_role: "viewer" },
    Permission { id: "propresenter.control", label: "Control ProPresenter: step, trigger, clear, timers", group: "ProPresenter", min_role: "operator" },
    Permission { id: "propresenter.manage", label: "Change the ProPresenter setup and its link to Planning Center", group: "ProPresenter", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[
    AdminPage {
        id: "ppcontrol",
        title: "Control",
        template: "control.html",
        icon: r#"<rect x="2" y="2.5" width="12" height="8" rx="1"/><path d="M6.5 5l3 1.5-3 1.5z" fill="currentColor"/><path d="M4 13.5h8"/>"#,
        permission: "",
        tab_of: "",
    },
    AdminPage {
        id: "ppsongs",
        title: "Songs",
        template: "songs.html",
        icon: r#"<path d="M6 12.5V3.5l7-1.5v9"/><circle cx="4.5" cy="12.5" r="1.8"/><circle cx="11.5" cy="11" r="1.8"/>"#,
        permission: "",
        tab_of: "",
    },
    AdminPage {
        id: "pplive",
        title: "Slide view and lobby",
        template: "live.html",
        icon: r##"<rect x="1.5" y="3" width="9" height="6.5" rx="1"/><rect x="8" y="7" width="6.5" height="5.5" rx="1" fill="#0a0b0d"/><rect x="8" y="7" width="6.5" height="5.5" rx="1"/>"##,
        permission: "",
        tab_of: "",
    },
    AdminPage {
        id: "propresenter",
        title: "Settings",
        template: "settings.html",
        icon: r#"<rect x="2" y="2.5" width="12" height="8" rx="1"/><path d="M5 13.5h6M8 10.5v3"/>"#,
        permission: "",
        tab_of: "",
    },
];

struct Parts {
    ctx: Ctx,
}

pub struct ProPresenter {
    parts: OnceLock<Parts>,
    maker: Mutex<Option<MakeClient>>,
    timing: Mutex<Timing>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// The followers of buildings that have a computer of their own.
    buildings: Arc<crate::buildings::Buildings>,
}

impl Default for ProPresenter {
    fn default() -> Self {
        Self::new()
    }
}

impl ProPresenter {
    pub fn new() -> Self {
        Self { parts: OnceLock::new(), maker: Mutex::new(None), timing: Mutex::new(Timing::default()), tasks: Mutex::new(Vec::new()), buildings: Arc::default() }
    }

    /// With the client the caller builds for a saved address, in place of the real one.
    pub fn with_client(maker: MakeClient) -> Self {
        let me = Self::new();
        *me.maker.lock().unwrap_or_else(PoisonError::into_inner) = Some(maker);
        me
    }

    /// The client factory given, else one that opens the module's network port.
    fn make_client(&self, host: &Host) -> MakeClient {
        self.maker.lock().unwrap_or_else(PoisonError::into_inner).clone().unwrap_or_else(|| {
            let net = host.net().clone();
            Arc::new(move |h: &str, port: u16, view_only| Client::new(&net, h, port, view_only))
        })
    }

    /// With shorter waits (a test makes the stall and the backoff seconds, not minutes).
    pub fn with_timing(self, timing: Timing) -> Self {
        *self.timing.lock().unwrap_or_else(PoisonError::into_inner) = timing;
        self
    }

    /// The parts the routes and tests reach: the follower and the feeds.
    pub fn ctx(&self) -> Option<&Ctx> {
        self.parts.get().map(|p| &p.ctx)
    }
}

/// What a board page set to follow ProPresenter reads: the presentation up now, the slide's group and its label, and names to pick from (this
/// presentation's groups and labels, and the presentations seen since start).
fn board_follow(f: &Arc<Follower>, seen: &Mutex<Vec<String>>) -> Value {
    let pres = f.presentation();
    let label = pres.as_ref().zip(f.slide_index()).and_then(|(p, i)| usize::try_from(i).ok().and_then(|i| p.cues.get(i))).map_or_default(|c| client::text(c, "label").trim().to_owned());
    let name = pres.as_ref().map_or_default(|p| p.name.trim().to_owned());
    let remembered = {
        let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
        if !name.is_empty() {
            seen.retain(|n| *n != name);
            seen.insert(0, name.clone());
            seen.truncate(100);
        }
        seen.clone()
    };
    let unique = |items: Vec<String>| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for i in items.into_iter().filter(|i| !i.is_empty()) {
            if !out.contains(&i) {
                out.push(i);
            }
        }
        out
    };
    let groups = unique(pres.iter().flat_map(|p| p.groups.iter().map(|g| g.0.clone())).collect());
    let labels = unique(pres.iter().flat_map(|p| p.cues.iter().map(|c| client::text(c, "label").trim().to_owned())).collect());
    serde_json::json!({
        "name": "ProPresenter", "connected": f.is_up(),
        "now": {"presentation": name, "group": f.group_name(), "label": label},
        "suggest": {"presentation": remembered, "group": groups, "label": labels},
    })
}

/// What a panel's menu may offer from ProPresenter: it rides the panels' status. Both false until ProPresenter is set up.
fn offers(follower: &Arc<Follower>) -> ProOffers {
    let (a, b) = (Arc::clone(follower), Arc::clone(follower));
    ProOffers {
        lyrics: Box::new(move || {
            let s = a.settings();
            settings::configured(&s) && s["lyrics"]["panels"] == Value::Bool(true)
        }),
        timers: Box::new(move || b.configured()),
    }
}

/// "Connected", naming the leading computer when there are several, and the version it reports.
fn connected_sentence(saved: &Value, version: &str) -> String {
    let computers = saved["computers"].as_array().map_or_default(Vec::as_slice);
    if computers.len() > 1 {
        let lead = computers.iter().find(|c| c["id"] == saved["primary"]).and_then(|c| c["name"].as_str()).unwrap_or("");
        let to = if lead.is_empty() { String::new() } else { format!(" to {lead}") };
        let said = if version.is_empty() { String::new() } else { format!(" (ProPresenter {version})") };
        return format!("Connected{to}{said}");
    }
    if version.is_empty() { "Connected".to_owned() } else { format!("Connected to ProPresenter {version}") }
}

impl Module for ProPresenter {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: "propresenter", label: "ProPresenter (its network API)", media: false, exclusive: false }]
    }

    fn network_map_adds(&self) -> &'static str {
        "Marks the computer it controls as running ProPresenter."
    }

    fn defaults(&self) -> Value {
        settings::default_settings()
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn clean(&self, raw: &Value) -> Value {
        settings::clean_stored(raw)
    }

    fn configured(&self, settings: &Value) -> bool {
        // Switched on, or an address entered: the operator had started setting it up.
        settings["enabled"].as_bool() == Some(true) || ["host", "helper"].iter().any(|k| settings[*k].as_str().is_some_and(|h| !h.is_empty()))
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_tabbed(&self) -> bool {
        true
    }

    fn crew_tabs(&self) -> &'static [CrewTab] {
        &[CrewTab { id: "ppslides", title: "Slides", template: "crew.html", permission: "propresenter.view" }]
    }

    fn crew_scripts(&self) -> &'static [&'static str] {
        &["slideview.js", "crew.js"]
    }

    fn crew_styles(&self) -> &'static [&'static str] {
        &["slideview.css"]
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["propresenter.js", "slideview.js", "ppcontrol.js", "ppsongs.js", "pplive.js", "pclink.js"]
    }

    fn routes(&self) -> Router {
        match self.parts.get() {
            Some(p) => routes::router(p.ctx.clone()),
            None => Router::new(),
        }
    }

    fn streams(&self) -> &'static [&'static str] {
        &[LYRICS_STREAM, TIMERS_STREAM]
    }

    fn stream(&self, name: &str, query: &BTreeMap<String, String>, _headers: &HeaderMap) -> Option<Response> {
        // `building` is named by the screen asking, or filled in by the server from where its panel is.
        let c = &self.buildings.ctx(&self.parts.get()?.ctx, query.get("building").map_or("", String::as_str));
        match name {
            LYRICS_STREAM => {
                let audience = query.get("for").map_or("viewer", String::as_str);
                Some(routes::refuse_audience(c, audience).unwrap_or_else(|| routes::lyrics_stream(c, audience)))
            }
            TIMERS_STREAM => {
                // Timers are not licensed text, so there is no audience switch: the stream is open while ProPresenter is set up (and says
                // `enabled: false` otherwise). `panel` selects that panel's own settings.
                if query.get("for").map_or("panel", String::as_str) != "panel" {
                    return Some(web::detail(400, "unknown audience"));
                }
                let pid = query.get("panel").map_or("", String::as_str);
                if !(pid.is_empty() || pid.len() == 32 && pid.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))) {
                    return Some(web::detail(400, "not a panel id"));
                }
                if !c.timers.allowed() {
                    return Some(web::detail(403, "ProPresenter is not set up"));
                }
                Some(routes::timers_stream(c, pid))
            }
            _ => None,
        }
    }

    fn signs(&self) -> &'static [relay_core::finds::Sign] {
        finds::SIGNS
    }

    fn adopt(&self, settings: &Value, found: &relay_core::finds::Found) -> Result<relay_core::finds::Adopt, &'static str> {
        finds::adopt(settings, found)
    }

    fn attach(&self, host: &Host) {
        let maker = self.make_client(host);
        let timing = self.timing.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let follower = Follower::new(host.clone(), maker, timing, Tags::new());
        let lyrics = LyricsFeed::new(Arc::clone(&follower));
        let timers = TimersFeed::new(Arc::clone(&follower));
        let control = Control::new(Arc::clone(&follower));
        let lobby = Lobby::new(Arc::clone(&follower), Arc::clone(&control));
        let view = View::new(Arc::clone(&follower), Arc::clone(&control));
        let sync = crate::signagesync::Sync::new(Arc::clone(&follower), Arc::clone(&control));
        let signage = SignageTags::new(host.clone());
        let link = Link::new(Arc::clone(&follower));
        let _ = self.parts.set(Parts { ctx: Ctx { host: host.clone(), follower, lyrics, timers, control, lobby, view, sync, signage, link } });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(MANIFEST.id);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let Some(p) = self.parts.get() else { return Ok(()) };
            let c = &p.ctx;
            // The message calls parent paging makes (#681), while this module is on.
            host.provide(MANIFEST.id, PRO_MESSAGES, Arc::new(ProMessages(Arc::new(messages::Messages::new(Arc::clone(&c.follower))))));
            // The computers it controls, for the network map (`gear.propresenter`).
            let (owner, primary) = (host.clone(), Arc::clone(&c.follower));
            host.provide(
                MANIFEST.id,
                relay_core::caps::GEAR_PROPRESENTER,
                Arc::new(relay_core::caps::GearFeed(Box::new(move || {
                    Some(map_devices(&settings::clean_stored(&owner.settings(MANIFEST.settings_key).unwrap_or(Value::Null)), primary.is_up()))
                }))),
            );
            // What a panel's menu may offer, asked for by name while this module is on.
            host.provide(MANIFEST.id, PRO_OFFERS, Arc::new(offers(&c.follower)));
            // What a board page set to follow ProPresenter reads: the presentation up now, the slide's group and label, and names to pick from.
            let (follower, seen) = (Arc::clone(&c.follower), Arc::new(Mutex::new(Vec::<String>::new())));
            host.provide(MANIFEST.id, &format!("{BOARD_FOLLOW}propresenter"), Arc::new(BoardFollow(Box::new(move || Some(board_follow(&follower, &seen))))));
            // An alert flashing on the panels is shown on ProPresenter's stage screens too.
            let (follower, others) = (Arc::clone(&c.follower), Arc::clone(&self.buildings));
            host.listen(
                MANIFEST.id,
                ALERT_STAGE,
                Arc::new(move |arg: &str| {
                    let Ok(v) = serde_json::from_str::<Value>(arg) else { return };
                    let id = v["id"].as_str().unwrap_or("").to_owned();
                    for follower in std::iter::once(Arc::clone(&follower)).chain(others.followers()) {
                        match v["text"].as_str() {
                            Some(text) => follower.alert_started(&id, text),
                            None => follower.alert_ended(&id),
                        }
                    }
                }),
            );
            // A panel's own timer settings changed: its readers are told at once.
            let timers = Arc::clone(&c.timers);
            host.listen(MANIFEST.id, PANEL_TIMERS_CHANGED, Arc::new(move |_: &str| timers.refresh()));
            let mut tasks = self.tasks.lock().unwrap_or_else(PoisonError::into_inner);
            // Idle until an address is entered and ProPresenter is switched on on its page.
            tasks.push(tokio::spawn(Arc::clone(&c.follower).run()));
            // Idle until the operator presses Start on the lobby rotation (never started by Relay itself).
            c.lobby.start();
            // Idle until announcement slides for signage are switched on and a playlist is picked.
            c.sync.start();
            // Idle until the Planning Center link is switched on (follow the plan, or ProPresenter drives LIVE).
            c.link.start();
            // Idle until a computer is put in a building other than the church primary's.
            tasks.push(tokio::spawn(Arc::clone(&self.buildings).run(c.clone(), self.make_client(&host), self.timing.lock().unwrap_or_else(PoisonError::into_inner).clone())));
            // The Service feed asks which plan item ProPresenter has up; the link answers while it is following the plan.
            let (link, others) = (Arc::clone(&c.link), Arc::clone(&self.buildings));
            host.provide(MANIFEST.id, FEED_EXTRA, Arc::new(FeedExtra(Box::new(move |st: &str| link.feed_extra(st).or_else(|| others.links().iter().find_map(|l| l.feed_extra(st)))))));
            let (again, others) = (Arc::clone(&c.link), Arc::clone(&self.buildings));
            host.listen(
                MANIFEST.id,
                PLAN_CHANGED,
                Arc::new(move |_: &str| {
                    again.changed();
                    others.links().iter().for_each(|l| l.changed());
                }),
            );
            // What a slide-note tag does in Relay, and what a tag may put on a screen (signage asks for the layer while it is on).
            tagactions::install(c.follower.tags(), &host, &c.signage, &c.control);
            // Stage layouts, props and video inputs on a panel's button pages (#810).
            host.provide(MANIFEST.id, &format!("{}{}", relay_core::caps::PANEL_PAGES, MANIFEST.id), Arc::new(extras::panel_pages(MANIFEST.id, &c.control)));
            // What automation rules may watch here (#933). The server hears the presentation from `PRESENTATION_UP`.
            for (kind, label) in [("presentation.up", "A ProPresenter presentation comes up"), ("slide.tag", "A slide tagged [relay:auto=Name] comes up")] {
                relay_core::automation::offer_trigger(&host, MANIFEST.id, kind, relay_core::automation::Trigger::plain(label));
            }
            let signage = Arc::clone(&c.signage);
            host.provide(MANIFEST.id, &format!("{SIGNAGE_LAYER}tag"), Arc::new(SignageLayer(Box::new(move |screen: &Value, _now: i64| signage.layer(screen)))));
            commands::offer(&host);
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let tasks: Vec<_> = self.tasks.lock().unwrap_or_else(PoisonError::into_inner).drain(..).collect();
            if let Some(p) = self.parts.get() {
                p.ctx.follower.shutdown();
                p.ctx.lobby.cancel();
                p.ctx.sync.cancel();
                p.ctx.link.cancel();
            }
            for t in tasks {
                t.abort();
                let _ = t.await;
            }
            self.buildings.clear();
            if let Some(p) = self.parts.get() {
                // The module object is used again when it is switched back on: nothing read before may show or run then.
                p.ctx.follower.reset_state();
                p.ctx.follower.tags().reset();
                p.ctx.follower.tags().clear_actions();
                p.ctx.lyrics.close();
                p.ctx.timers.close();
                p.ctx.signage.forget();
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
            let saved = p.ctx.follower.settings();
            let host = saved["host"].as_str().unwrap_or("");
            let port = saved["port"].as_u64().and_then(|n| u16::try_from(n).ok()).unwrap_or(0);
            let helper = settings::s(&saved, "helper");
            let client = if !helper.is_empty() {
                Client::through_helper(&p.ctx.host, &helper, Arc::new(|| false))
            } else if host.is_empty() || port == 0 {
                return json!({"ok": false, "detail": "Enter the machine's address and ProPresenter's port first."});
            } else {
                Client::new(p.ctx.host.net(), host, port, Arc::new(|| false))
            };
            let got = client.version().await;
            if let Ok(info) = &got {
                let name = info["name"].as_str().filter(|n| !n.is_empty()).map_or_default(|n| format!(" to {n}"));
                json!({"ok": true, "detail": format!("Connected{name}.")})
            } else if !helper.is_empty() {
                json!({"ok": false, "detail": got.err().map_or("", |e| e.operator_message())})
            } else {
                let problem = p.ctx.host.net().problem(MANIFEST.id);
                let detail = ["Could not reach ProPresenter at the saved address and port.", problem.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
                json!({"ok": false, "detail": detail})
            }
        })
    }

    fn network_changed(&self) {
        // Its port went away, came back or was re-chosen: open the live connection again through where it goes now.
        if let Some(p) = self.parts.get() {
            for follower in std::iter::once(Arc::clone(&p.ctx.follower)).chain(self.buildings.followers()) {
                tokio::spawn(async move { follower.reconnect().await });
            }
        }
    }

    fn health(&self) -> Health {
        let Some(p) = self.parts.get() else { return Health::idle() };
        let f = &p.ctx.follower;
        let st = f.state();
        if st["configured"] != Value::Bool(true) {
            return Health::new(HealthState::Warn, "Not set up: enter the address and switch it on");
        }
        if st["connected"] == Value::Bool(true) {
            return Health::owned(HealthState::Ok, connected_sentence(&f.settings(), st["version"].as_str().unwrap_or("")));
        }
        if st["connecting"] == Value::Bool(true) {
            return Health::new(HealthState::Warn, "Connecting");
        }
        match st["error"].as_str().filter(|e| !e.is_empty()) {
            Some(error) => Health::owned(HealthState::Error, error.to_owned()),
            None => Health::new(HealthState::Error, "Not connected"),
        }
    }
}

/// The configured ProPresenter computers as boxes for the network map.
fn map_devices(settings: &Value, up: bool) -> Value {
    let computers = settings["computers"].as_array().cloned().unwrap_or_default();
    let many = computers.len() > 1;
    let devices: Vec<Value> = computers
        .iter()
        .filter_map(|c| {
            let host = c["host"].as_str().filter(|h| !h.is_empty())?;
            let mut d = relay_core::caps::map_address(host);
            d["name"] = if many { c["name"].clone() } else { serde_json::json!("ProPresenter computer") };
            d["kind"] = serde_json::json!("computer");
            let primary = many && c["id"] == settings["primary"];
            d["tags"] = if primary { serde_json::json!(["ProPresenter", "primary"]) } else { serde_json::json!(["ProPresenter"]) };
            // Only the one Relay follows is asked, so only it can be said not to answer.
            d["offline"] = serde_json::json!((primary || !many) && !up);
            Some(d)
        })
        .collect();
    serde_json::json!({ "devices": devices })
}

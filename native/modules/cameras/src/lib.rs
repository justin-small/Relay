//! Network cameras that are not NDI (`app/modules/cameras`, #455): RTSP, found by address or ONVIF. The camera's H.264 is passed to the
//! browser inside fragmented MP4, never re-encoded, so watching costs little. One connection per camera however many watch, and none when
//! nobody does. While the module is off it connects to nothing and adds no route or page.

pub const KEY: &str = "cameras";

mod commands;
pub mod feed;
pub mod finds;
pub mod forward;
pub mod mp4;
pub mod onvif;
pub mod ptz;
pub mod routes;
pub mod service;
pub mod settings;
pub mod decode;
pub mod demux;
pub mod ingest;
pub mod share;
pub mod widgets;

use std::sync::{Arc, OnceLock};

use axum::Router;
use relay_core::commands::{Arg, Command, Risk};
use relay_core::caps::{BoardPress, BoardWidgets, Pictures, Pressing, TagAction, TagActionFn, TallyCap, BOARD_PRESS, BOARD_WIDGETS, PICTURES, TAG_ACTION, TALLY};
use relay_core::future::BoxFuture;
use relay_core::screens::SIGNAGE_SOURCE;
use relay_core::{AdminPage, AppError, Health, HealthState, Host, Listener, Manifest, Module, Permission};
use serde_json::{json, Value};

use crate::service::Service;

pub const MANIFEST: Manifest = Manifest {
    id: "cameras",
    name: "Cameras",
    version: "1.0.0",
    summary: "Watch network cameras (RTSP, ONVIF, RTMP, SRT, RTP, WebRTC) in Relay and move PTZ cameras to presets.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#cameras",
    uses: &["blackmagic", "obs", "tally_arbiter", "signage", "ndi", "propresenter"],
    route_prefixes: &["/api/admin/cameras", "/cameras", "/camera-share"],
    renamed_from: "",
    section: "Screens",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "cameras.view", label: "Watch cameras", group: "Cameras", min_role: "viewer" },
    Permission { id: "cameras.control", label: "Move PTZ cameras and recall presets", group: "Cameras", min_role: "operator" },
    Permission { id: "cameras.manage", label: "Add, change and remove cameras", group: "Cameras", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "cameras",
    title: "Cameras",
    template: "cameras.html",
    icon: r#"<rect x="1.5" y="4.5" width="9" height="7" rx="1"/><path d="M10.5 7l4-2v6l-4-2"/>"#,
    permission: "",
    tab_of: "",
}];

/// Recalling a preset from a ProPresenter slide tag, an automation rule (so a Planning Center item can start it) or a board button.
fn offer_moves(host: &Host, service: &Arc<Service>) {
    fn run(service: &Arc<Service>) -> Box<TagActionFn> {
        let service = Arc::clone(service);
        Box::new(move |value: Option<String>| {
            let service = Arc::clone(&service);
            Box::pin(async move { ptz::by_name(&service, value.as_deref().unwrap_or("")).await.map_err(str::to_owned) })
        })
    }
    host.provide(MANIFEST.id, &format!("{TAG_ACTION}camera"), Arc::new(TagAction(run(service))));
    let listed = Arc::clone(service);
    let arg = Arg::text("preset", "Camera / preset").choices(Box::new(move || ptz::choices(&listed.cameras()).into_iter().map(|v| (v.clone(), v)).collect()));
    let recall = Command::call("Move a camera to a preset", "Move a PTZ camera to a saved preset.", "cameras.control", Risk::Confirm, run(service)).arg(arg);
    relay_core::commands::offer(host, MANIFEST.id, "cameras.preset", recall.reads("/api/admin/cameras"));
    commands::offer(host);
    let pressed = Arc::clone(service);
    let press = BoardPress(Box::new(move |p: Pressing| {
        let service = Arc::clone(&pressed);
        Box::pin(async move {
            let shot = p.item["props"]["shot"].as_str().unwrap_or("").split_once(':');
            let done = match shot {
                Some((id, preset)) => ptz::recall(&service, id, &format!("#{preset}"), false).await.map_err(|r| r.why),
                None => Err("Choose a camera preset for this button."),
            };
            match done {
                Ok(_) => {
                    let id = shot.map_or("", |s| s.0);
                    service.host.note(&p.parts, "cameras.recall", "Moved a camera to a preset from a board", id, None).await;
                    json!({"ok": true})
                }
                Err(why) => json!({"ok": false, "error": why}),
            }
        })
    }));
    host.provide(MANIFEST.id, &format!("{BOARD_PRESS}{}", MANIFEST.id), Arc::new(press));
}

#[derive(Default)]
pub struct Cameras {
    service: OnceLock<Arc<Service>>,
}

impl Cameras {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Module for Cameras {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: forward::TRAFFIC, label: "Network cameras", media: true, exclusive: false }]
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn clean(&self, raw: &Value) -> Value {
        settings::clean(raw)
    }

    fn secret_settings(&self) -> &'static [&'static str] {
        &["passwords", "shares"]
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["player.js", "cameras.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["cameras.css"]
    }

    /// The picture stays on the operator port, so Remote access never carries it.
    fn panel_prefixes(&self) -> &'static [&'static str] {
        &["/cameras"]
    }

    /// Share links, on a plain-HTTP port of their own so they can be embedded and put on signage screens.
    fn listeners(&self) -> Vec<Listener> {
        vec![Listener {
            name: "share",
            label: "camera share links",
            port_setting: "share_port",
            default_port: settings::SHARE_PORT,
            prefixes: &["/camera-share"],
            traffic: "viewers",
        }]
    }

    fn routes(&self) -> Router {
        self.service.get().map_or_else(Router::new, |s| routes::router(Arc::clone(s)).merge(share::router(Arc::clone(s))))
    }

    fn signs(&self) -> &'static [relay_core::finds::Sign] {
        finds::SIGNS
    }

    fn adopt(&self, _settings: &Value, found: &relay_core::finds::Found) -> Result<relay_core::finds::Adopt, &'static str> {
        Ok(finds::adopt(found))
    }

    fn attach(&self, host: &Host) {
        let _ = self.service.set(Arc::new(Service::new(host.clone())));
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let Some(service) = self.service.get() else { return Ok(()) };
            service.set_running(true);
            let (defined, shown, listed) = (Arc::clone(service), Arc::clone(service), Arc::clone(service));
            let widgets = BoardWidgets {
                definitions: Box::new(move || widgets::definitions(&defined.cameras())),
                data: Box::new(move |items| {
                    let tally = shown.host.using::<TallyCap>(TALLY).map_or_default(|t| t.0.cameras());
                    widgets::data(items, &shown.cameras(), &tally)
                }),
            };
            host.provide(MANIFEST.id, &format!("{BOARD_WIDGETS}{}", MANIFEST.id), Arc::new(widgets));
            host.provide(MANIFEST.id, &format!("{SIGNAGE_SOURCE}camera"), Arc::new(widgets::source(move || listed.saved())));
            let (names, opened, tallied) = (Arc::clone(service), Arc::clone(service), Arc::clone(service));
            let handle = tokio::runtime::Handle::current();
            let pictures = Pictures {
                list: Box::new(move || if decode::ffmpeg().is_some() { names.cameras().into_iter().map(|c| (c.id, c.name)).collect() } else { Vec::new() }),
                open: Box::new(move |id, width, height| decode::open(&opened, &handle, id, width, height)),
                tally: Box::new(move |id| tallied.cameras().into_iter().find(|c| c.id == id).map_or(0, |c| c.tally)),
            };
            host.provide(MANIFEST.id, &format!("{PICTURES}{}", MANIFEST.id), Arc::new(pictures));
            offer_moves(&host, service);
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(s) = self.service.get() {
                s.host.withdraw_all(MANIFEST.id);
                s.set_running(false);
            }
        })
    }

    fn network_changed(&self) {
        if let Some(s) = self.service.get() {
            s.drop_feeds(None);
        }
    }

    fn health(&self) -> Health {
        match self.service.get().map_or(0, |s| s.failing()) {
            0 => Health::idle(),
            1 => Health::new(HealthState::Warn, "A watched camera cannot be played."),
            n => Health::owned(HealthState::Warn, format!("{n} watched cameras cannot be played.")),
        }
    }
}

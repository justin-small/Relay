//! Network cameras that are not NDI (`app/modules/cameras`, #455): RTSP, found by address or ONVIF. The camera's H.264 is passed to the
//! browser inside fragmented MP4, never re-encoded, so watching costs little. One connection per camera however many watch, and none when
//! nobody does. While the module is off it connects to nothing and adds no route or page.

pub const KEY: &str = "cameras";

pub mod feed;
pub mod forward;
pub mod mp4;
pub mod onvif;
pub mod routes;
pub mod service;
pub mod settings;
pub mod share;
pub mod widgets;

use std::sync::{Arc, OnceLock};

use axum::Router;
use relay_core::caps::{BoardWidgets, TallyCap, BOARD_WIDGETS, TALLY};
use relay_core::future::BoxFuture;
use relay_core::screens::SIGNAGE_SOURCE;
use relay_core::{AdminPage, AppError, Health, Host, Listener, Manifest, Module, Permission};
use serde_json::Value;

use crate::service::Service;

pub const MANIFEST: Manifest = Manifest {
    id: "cameras",
    name: "Cameras",
    version: "1.0.0",
    summary: "Watch security and other network cameras (RTSP and ONVIF) in Relay.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#cameras",
    uses: &["blackmagic", "obs", "tally_arbiter", "signage"],
    route_prefixes: &["/api/admin/cameras", "/cameras", "/camera-share"],
    renamed_from: "",
    section: "Screens",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "cameras.view", label: "Watch cameras", group: "Cameras", min_role: "viewer" },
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

    fn attach(&self, host: &Host) {
        let _ = self.service.set(Arc::new(Service::new(host.clone())));
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let Some(service) = self.service.get() else { return Ok(()) };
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
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(s) = self.service.get() {
                s.host.withdraw_all(MANIFEST.id);
                s.drop_feeds(None);
            }
        })
    }

    fn network_changed(&self) {
        if let Some(s) = self.service.get() {
            s.drop_feeds(None);
        }
    }

    fn health(&self) -> Health {
        Health::idle()
    }
}

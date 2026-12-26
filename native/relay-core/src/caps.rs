//! Capabilities a module offers or asks for by name (#666): the typed halves of Python's `modules.provide` / `modules.using` for what
//! Planning Center, signage, the panels and the directory hand each other. Core defines the shapes so no module crate names another.
//!
//! * [`PLAN`] ([`PlanCap`]): today's followed plan, provided by Planning Center while it is on.
//! * [`PANELS`] ([`PanelDirectory`]): what a panel's press needs of the panel registry, provided by the server while it owns the panels.
//! * [`SIGNAGE_CONTENT`] ([`SignageContent`]): signage's media library and playlists, provided by signage while it is on.
//! * [`DIRECTORY`] ([`Directory`]) and [`CHANNELS`] ([`ChannelCatalog`]): teams, positions and audio channels by ref. A module that
//!   asks while nothing provides one gets `None` and keeps what was typed.

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use serde_json::Value;

use crate::future::BoxFuture;

// ------------------------------------------------------------------------------------------------------------------ events
/// Announced (`Host::announce`) when the followed plans change: the directory reads the teams again, crew and the ProPresenter link follow.
pub const PLAN_CHANGED: &str = "plan.changed";
/// Announced with the user's id when every sign-in of that user has ended (password changed, account turned off, "sign out everywhere"): a module that
/// holds a stream open for them ends it (`users.signed_out_hooks`).
pub const USER_SIGNED_OUT: &str = "users.signed_out";
/// Announced with a browser session's key (`Authorizer::session`) when someone signs out of it: a module that gave that browser a sign-in of its own
/// ends it (#863).
pub const SESSION_ENDED: &str = "users.session_ended";
/// Announced with a provider id when a team or position was added, renamed or went missing.
pub const DIRECTORY_CHANGED: &str = "directory.changed";
/// Announced when the service feeds a panel can pick change (a service type was followed or dropped): the panels' status is pushed again.
pub const OFFERED_CHANGED: &str = "plan.offered_changed";
/// Announced when an alert goes on or off the stage display, with `{"id": "<alert id>", "text": "<text>" | null}` as JSON: ProPresenter shows
/// the text on its stage screens and takes it down when the alert ends (#145).
pub const ALERT_STAGE: &str = "alerts.stage";
/// Announced when a panel's own timer settings change: ProPresenter's timers feed sends the panel its new thresholds at once.
pub const PANEL_TIMERS_CHANGED: &str = "panels.timers_changed";
/// Announced when what the plan feeds say of ProPresenter changed (which plan item it has up): the Service feed is sent again.
pub const FEED_REFRESH: &str = "plan.feed_refresh";
/// Announced with the presentation's name when a new presentation comes up in ProPresenter (REAPER's song markers, #413).
pub const PRESENTATION_UP: &str = "presentation.up";

// ---------------------------------------------------------------------------------------------------------------- the plan
/// `Arc<PlanCap>`: what other modules and core ask of the plan Planning Center follows (`plan.*` and `directory.pco*` in Python).
pub const PLAN: &str = "plan";

/// Today's followed plan, as the rest of Relay reads it. Each field is a function of the moment it is called.
pub struct PlanCap {
    /// The service types a panel may be set to show or control (`plan.service_types`).
    pub service_types: Box<dyn Fn() -> Vec<String> + Send + Sync>,
    /// The service feeds a panel can pick, `[{"service_type", "label"}]`, empty until connected (`plan.feed`.offered).
    pub offered: Box<dyn Fn() -> Vec<Value> + Send + Sync>,
    /// "Sunday Morning 9:00 AM", or `""` when no plan is followed (`plan.label`).
    pub label: Box<dyn Fn() -> String + Send + Sync>,
    /// The next service start after now, epoch seconds (`plan.starts_at`).
    pub starts_at: Box<dyn Fn() -> Option<f64> + Send + Sync>,
    /// The service starts in `[from, to)`, epoch seconds each (`schedules.plan_times`).
    pub times: Box<dyn Fn(i64, i64) -> Vec<i64> + Send + Sync>,
    /// Everyone scheduled on the followed plans, once each: `[{"id", "name"}]` (`directory.pco`).
    pub people: Box<dyn Fn() -> Vec<Value> + Send + Sync>,
    /// The teams of the followed service types, `[{"id", "name", "positions": [{"id", "name"}]}]` (`directory.pco.teams`).
    pub teams: Box<dyn Fn() -> Vec<Value> + Send + Sync>,
    /// The time zone plan days are read in, as an IANA name: Planning Center's, else Relay's, plan or no plan (`plan.follower`.zone).
    pub zone: Box<dyn Fn() -> String + Send + Sync>,
}

/// `Arc<PlanAnsweredCap>`: whether the followed plans have been read, so [`PlanCap::times`] is the real answer and not just "not yet".
/// Without it, a [`PlanCap`] is taken to have answered.
pub const PLAN_ANSWERED: &str = "plan.answered";
pub struct PlanAnsweredCap(pub Box<dyn Fn() -> bool + Send + Sync>);

/// `Arc<PlanLiveCap>`: whether a followed service is live now. Without it, none is.
pub const PLAN_LIVE: &str = "plan.live";
pub struct PlanLiveCap(pub Box<dyn Fn() -> bool + Send + Sync>);

/// `Arc<PlanBuildingTimesCap>`: as [`PlanCap::times`], for the service types one building follows (#1025).
pub const PLAN_BUILDING_TIMES: &str = "plan.building_times";
pub struct PlanBuildingTimesCap(pub BuildingTimes);
/// The building ref, then `[from, to)` in UTC epoch seconds.
pub type BuildingTimes = Box<dyn Fn(&str, i64, i64) -> Vec<i64> + Send + Sync>;

/// `Arc<PlanStartsCap>` provided as `core.plan_starts` with the captions engine: the followed plan's service starts in `[from, to)` as
/// UTC epoch seconds, for a module that reads a named schedule's openings (`schedules::PlanSource`), such as signage's countdown.
pub const PLAN_STARTS: &str = "core.plan_starts";

/// `Arc<PanelScreens>`: the signage screens a panel may show (#211), as `(id, name)`, while signage is on.
pub const PANEL_SCREENS: &str = "signage.panel_screens";

/// `Arc<PanelVideo>`: the live video a panel may show full screen, as `(number, name)`. The panel reads number `n`
/// from `/panel-video/{n}?turn={its rotation}` as MJPEG of its whole glass; the signage app adds `?whole=1` for the picture's own shape.
pub const PANEL_VIDEO: &str = "video.panel_sources";
pub struct PanelVideo(pub Box<dyn Fn() -> Vec<(i64, String)> + Send + Sync>);
pub struct PanelScreens(pub Box<dyn Fn() -> Vec<(i64, String)> + Send + Sync>);

pub struct PlanStartsCap(pub PlanStartsOf);

pub type PlanStartsOf = Box<dyn Fn(i64, i64) -> Vec<i64> + Send + Sync>;

/// `Arc<PlanItemLeftCap>` provided as `plan.item_left` while Planning Center is on: the time left of the item that is LIVE, for the
/// panels' speaker timer (#222). The argument is the service type a panel is set to, the ref of the panel's building for whichever
/// that building follows, or `""` for whichever followed one has an item up.
pub const PLAN_ITEM_LEFT: &str = "plan.item_left";

#[derive(Clone, Debug, PartialEq)]
pub struct ItemLeft {
    pub id: String,
    pub title: String,
    /// Seconds, negative once the item has run past its length.
    pub left_s: f64,
}

pub struct PlanItemLeftCap(pub ItemLeftOf);

/// The time left of one service type's LIVE item; `""` takes the first followed one that has an item running.
pub type ItemLeftOf = Box<dyn Fn(&str) -> Option<ItemLeft> + Send + Sync>;

// ------------------------------------------------------------------------------------------------------- Planning Center, for other modules
/// `Arc<PlanApi>` provided as `plan.api` while Planning Center is on: what a module that works with the church's plans and Publishing needs of the
/// connected account (`plan.api` in Python). Every call answers JSON shaped as Python's client returned it, or a fixed sentence for the operator.
pub const PLAN_API: &str = "plan.api";

pub struct PlanApi(pub Arc<dyn PlanServices>);

pub trait PlanServices: Send + Sync + 'static {
    /// A token is saved (the module is on and connected).
    fn connected(&self) -> bool;
    /// The service types on the account, `[{"id", "name"}]`.
    fn service_types(&self) -> BoxFuture<'_, Result<Value, String>>;
    /// The service type's next plans from `after` (epoch seconds), each `{"id", "title", "series_title", "sort_date", "times": [...]}`.
    fn plans_from(&self, service_type: String, after: i64) -> BoxFuture<'_, Result<Value, String>>;
    /// Publishing channels that are not archived, `[{"id", "name", "watch_live", "url"}]`.
    fn channels(&self) -> BoxFuture<'_, Result<Value, String>>;
    /// A channel's latest episodes with their times, `[{"id", "title", "live_at", "url", "times": [{"id", "starts_at", "video_url"}]}]`.
    fn episodes(&self, channel_id: String) -> BoxFuture<'_, Result<Value, String>>;
    /// Put the video link on every time of the episode that lacks it; the episode's times as they are now.
    fn set_episode_video(&self, episode_id: String, video_url: String) -> BoxFuture<'_, Result<Value, String>>;
}

/// `Arc<CrewNotify>` provided as `crew.notify` while the crew module is on: notify chosen accounts (`message`, user ids), and the id of the notification, or
/// `None` when it could not be made (a message that is empty or too long, nobody chosen). The audio mixers' watchdog uses it (#150).
pub const CREW_NOTIFY: &str = "crew.notify";

pub type NotifyFn = dyn Fn(String, Vec<i64>) -> BoxFuture<'static, Option<i64>> + Send + Sync;

pub struct CrewNotify(pub Box<NotifyFn>);

/// `Arc<CrewPosition>` provided as `crew.position` while the crew module is on: who is serving a team or position today, and a checklist another
/// module keeps for one. The RF monitor writes its pre-service check there and pages the audio position (#365).
pub const CREW_POSITION: &str = "crew.position";

pub type PositionMembersFn = dyn Fn(String, String) -> BoxFuture<'static, Vec<i64>> + Send + Sync;
pub type PositionCheckFn = dyn Fn(PositionCheck) -> BoxFuture<'static, bool> + Send + Sync;

/// A checklist a module writes for one position: one per `source`, replaced by the next write. An item that passed is ticked for the people in the
/// position, one that failed is left open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PositionCheck {
    pub source: String,
    pub title: String,
    pub position_ref: String,
    pub position: String,
    /// `(text, passed)`.
    pub items: Vec<(String, bool)>,
}

pub struct CrewPosition {
    /// The account ids of the people on today's plan in `(position_ref, position name)`.
    pub members: Box<PositionMembersFn>,
    /// Whether the checklist was written.
    pub check: Box<PositionCheckFn>,
}

/// `Arc<WirelessReadings>` provided as `wireless_mics.readings` while Wireless mics is on: every receiver channel and manual mic as it is now,
/// `[{"name", "present", "online", "rf_dbm", "battery"}]` (`present`: its transmitter is on and heard; `rf_dbm` and `battery` are null when not
/// known). The RF monitor compares its SDR readings with them (#365).
pub const WIRELESS_READINGS: &str = "wireless_mics.readings";

pub struct WirelessReadings(pub Box<dyn Fn() -> Vec<Value> + Send + Sync>);

/// `Arc<DevicePart>` provided as `devices.part.<kind>` while its module is on: a part a module holds of a core device (a phone), for the phones list
/// (`app/devices.py` `register`). `describe` gives short sentences for what the part holds on that device, empty for none.
pub const DEVICE_PART_PREFIX: &str = "devices.part.";

pub type DescribeFn = dyn Fn(i64) -> BoxFuture<'static, Vec<String>> + Send + Sync;

pub type RevokeFn = dyn Fn(i64) -> BoxFuture<'static, ()> + Send + Sync;

pub struct DevicePart {
    pub kind: String,
    pub label: String,
    /// The module's table whose `device_id` column names the part's device.
    pub table: String,
    pub describe: Box<DescribeFn>,
    /// End what the module holds on that device (a signed-in socket, a subscription) before core deletes it; the part's rows go with the
    /// device by their foreign key.
    pub revoke: Box<RevokeFn>,
}

/// `Arc<SecretsCap>`: the machine's key for what a module keeps sealed in relay.db (`secretbox.seal` and `unseal`), bound to a purpose so a value cannot be
/// moved to another field.
pub const SECRETS: &str = "core.secrets";

pub struct SecretsCap(pub Arc<dyn Secrets>);

pub trait Secrets: Send + Sync + 'static {
    /// `text` sealed for `purpose`, or `None` when this computer has no key to seal with.
    fn seal(&self, text: &str, purpose: &str) -> Option<String>;
    /// The plain text of a sealed value (a plain one as it is), or `None` when it cannot be opened.
    fn unseal(&self, value: &str, purpose: &str) -> Option<String>;
    fn is_sealed(&self, value: &str) -> bool;
}

// ----------------------------------------------------------------------------------------------------------------- pages
/// `Arc<PagesCap>`: what a module that serves a page of its own needs of the server (`modules.page_gate`, `modules.templates` and the crew navs).
pub const PAGES: &str = "core.pages";

pub struct PagesCap(pub Arc<dyn PageService>);

pub trait PageService: Send + Sync + 'static {
    /// For a server-rendered page: the signed-in account, or the response to send instead (sign-in, a forced password change, or "not allowed").
    fn gate<'a>(&'a self, request: &'a axum::http::request::Parts, permission: &'a str) -> BoxFuture<'a, Result<crate::access::Caller, axum::response::Response>>;
    /// A template (`<module id>/<file>`) rendered with `context`, as a no-store HTML response with `status`. A template that fails is a 500.
    fn render(&self, template: &str, context: &Value, status: u16) -> axum::response::Response;
    /// The home-page links, the crew tabs and the crew scripts and styles of the modules that are on, for an account holding what `can` says.
    fn user_nav(&self, can: &dyn Fn(&str) -> bool) -> Vec<Value>;
    fn crew_nav(&self, can: &dyn Fn(&str) -> bool) -> Vec<Value>;
    fn crew_scripts(&self, can: &dyn Fn(&str) -> bool) -> Vec<String>;
    fn crew_styles(&self, can: &dyn Fn(&str) -> bool) -> Vec<String>;
    /// The HTTPS port the operator pages are served on.
    fn admin_port(&self) -> u16;
    /// Relay's own certificate (public: the key never leaves the machine), for a phone to install, or `None` before there is one.
    fn certificate(&self) -> Option<Vec<u8>>;
    /// The `.local` name Relay announces itself by, which stays when its address changes.
    fn local_name(&self) -> Option<String> {
        None
    }
}

/// `Arc<PresenceCap>` provided as `unifi.presence` while a network-controller module is on and reading its clients: who is on the network right now.
pub const PRESENCE: &str = "unifi.presence";

pub struct PresenceCap(pub Arc<dyn Presence>);

pub trait Presence: Send + Sync + 'static {
    /// The clients on the network now, `{"mac", "hostname", "name", "private", "missing"}` each (`missing` is `null` while the client is seen).
    fn online(&self) -> Vec<Value>;
    /// The client with this address, if the controller sees it.
    fn by_ip(&self, ip: &str) -> Option<Value>;
}

/// `Arc<CaptureCap>`: whether the caption engine is capturing and the "No sound?" walk as it is now: the engine's when it is in this program,
/// else asked of the app.
pub const CAPTURE: &str = "core.capture";

pub struct CaptureCap(pub Arc<dyn Capture>);

pub trait Capture: Send + Sync + 'static {
    /// `{"running": bool, "nosound": {...}}`, or `None` when the engine cannot be asked.
    fn state(&self) -> BoxFuture<'_, Option<Value>>;
}

/// `Arc<RundownNow>`: the rundown as it stands (`plan.rundown_now`), provided by Planning Center while it is on. Called with a service type id and the
/// plan time wanted (`""` for the first and for the current).
pub const RUNDOWN_NOW: &str = "plan.rundown_now";

pub type RundownFn = dyn Fn(&str, &str) -> Value + Send + Sync;

pub struct RundownNow(pub Box<RundownFn>);

// -------------------------------------------------------------------------------------------------------------- the panels
/// `Arc<PanelsCap>`: the caption panels' registry, as far as a module that moves LIVE from a panel needs it.
pub const PANELS: &str = "core.panels";

pub struct PanelsCap(pub Arc<dyn PanelDirectory>);

pub trait PanelDirectory: Send + Sync + 'static {
    /// Whether `id` is a panel id the registry could hold, and one it has heard of.
    fn known(&self, id: &str) -> bool;
    /// The key the panel must send to press, or `None` while the operator has not let it control.
    fn control_key(&self, id: &str) -> Option<String>;
    /// The panel's Service settings: `{"mode", "service_type", ...}`.
    fn service(&self, id: &str) -> Value;
    /// The name the operator gave the panel.
    fn display_name(&self, id: &str) -> String;
    /// The key the panel must send to press one of the operator's buttons (#223), or `None` while the operator has not let it.
    fn button_key(&self, _id: &str) -> Option<String> {
        None
    }
    /// The panel's own timer settings (`amber_s`, `red_s`, `show`), or `None` while it follows the global ones.
    fn timers(&self, _id: &str) -> Option<Value> {
        None
    }
    /// The key the panel must send with its voice (#827), or `None` while the operator has not let it talk.
    fn talk_key(&self, _id: &str) -> Option<String> {
        None
    }
    /// Whether the operator has let any panel talk: talkback's lanes are offered to panels only then.
    fn any_talker(&self) -> bool {
        false
    }
}

// ---------------------------------------------------------------------------------------------------------- panel buttons (#223)
/// `Arc<PanelButtons>` provided as `panel.buttons` by a module that offers a panel buttons to press: what is on them now,
/// `{"id", "label", "colour"}` each, in order (`colour` is `""`, `green`, `amber`, `red` or `blue`). The module takes the press itself.
pub const PANEL_BUTTONS: &str = "panel.buttons";

pub struct PanelButtons(pub Box<dyn Fn() -> Vec<Value> + Send + Sync>);

/// `Arc<PanelPages>` under `panel.pages.<module>`: named pages of buttons a module offers to the panels' Buttons view (#380). A page's id
/// is 16 lowercase hex digits ([`page_ref`]) and a button's is at most 16 lowercase letters and digits, so both go into a request path.
/// Core checks the panel's key and how fast it presses; the module only does what the button says.
pub const PANEL_PAGES: &str = "panel.pages.";

pub type PageRead = dyn Fn(String) -> crate::future::BoxFuture<'static, Option<Vec<Value>>> + Send + Sync;
pub type PagePress = dyn Fn(String, String, String) -> crate::future::BoxFuture<'static, Result<(), &'static str>> + Send + Sync;

pub struct PanelPages {
    /// `(page id, name)`, in the operator's order.
    pub list: Box<dyn Fn() -> Vec<(String, String)> + Send + Sync>,
    /// A page's buttons now, `{"id", "label", "colour", "on"?}` each; `None` for a page it does not have.
    pub read: Box<PageRead>,
    /// Press `(page, button, panel's name)`. The error is one of `unknown_button`, `unreachable` or `refused`.
    pub press: Box<PagePress>,
}

/// A stable 16 hex digit name for a page or button of a module (FNV-1a 64).
pub fn page_ref(owner: &str, id: &str) -> String {
    let hash = owner.bytes().chain([0]).chain(id.bytes()).fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

// ------------------------------------------------------------------------------------------------- a panel's private pane (#313)
/// `Arc<PanelPaging>` provided as `panel.paging` by a module a panel talks to over the operator (HTTPS) port: whether the panels' menu
/// offers it now.
pub const PANEL_PAGING: &str = "panel.paging";

pub struct PanelPaging(pub Box<dyn Fn() -> bool + Send + Sync>);

// ------------------------------------------------------------------------------------------------- the stage timer on a panel (#930)
/// `Arc<PanelStage>` provided as `panel.stage` by the module serving `/stream?stream=stage`, while it runs: the panels' menu offers it.
pub const PANEL_STAGE: &str = "panel.stage";

pub struct PanelStage;

// ------------------------------------------------------------------------------------------------- sound desks on a panel (#569)
/// `Arc<PanelDesks>` provided as `panel.desks` by the module serving `/stream?stream=desk`, while it runs:
/// `{"desks": [{"ref", "name", "pages"}], "status": null | {"scene", "mics": [{"name", "muted": bool | null}]}}`.
pub const PANEL_DESKS: &str = "panel.desks";

pub struct PanelDesks(pub Box<dyn Fn() -> serde_json::Value + Send + Sync>);

// ----------------------------------------------------------------------------------------------- push-to-talk from a panel (#827)
/// `Arc<PanelTalk>` provided as `panel.talk` by the module a panel may talk into, while it runs: `[{"lane": "<id>", "name": ".."}]`.
pub const PANEL_TALK: &str = "panel.talk";

pub struct PanelTalk(pub Box<dyn Fn() -> serde_json::Value + Send + Sync>);

/// The code a panel and the page that pairs it both show: from the panel's key and the certificate each of them saw, so
/// it only matches when nothing stands between them.
#[must_use]
pub fn pairing_code(fingerprint: &str, key: &str) -> String {
    let fp: String = fingerprint.chars().filter(char::is_ascii_hexdigit).map(|c| c.to_ascii_lowercase()).collect();
    let digest = ring::digest::digest(&ring::digest::SHA256, format!("{fp}:{key}").as_bytes());
    let hex: Vec<String> = digest.as_ref().chunks(2).take(4).map(|pair| pair.iter().map(|b| format!("{b:02X}")).collect()).collect();
    hex.join(" ")
}

// ------------------------------------------------------------------------------------------------- talk groups on a panel (#498)
/// `Arc<PanelIntercom>` provided as `panel.intercom` by the module a panel joins channels with over the operator (HTTPS)
/// port, while it runs: the panels' menu offers it.
pub const PANEL_INTERCOM: &str = "panel.intercom";

pub struct PanelIntercom;

/// `Arc<PanelCert>`: the operator port as a panel reaches it, and the certificate it serves (SHA-256, as the banner shows it).
pub const PANEL_CERT: &str = "core.panel_cert";

pub struct PanelCert {
    pub fingerprint: Box<dyn Fn() -> String + Send + Sync>,
    pub port: Box<dyn Fn() -> u16 + Send + Sync>,
}

// ---------------------------------------------------------------------------------------------------------- ProPresenter's offers
/// `Arc<ProOffers>`: what a panel's menu may offer from ProPresenter, provided by the ProPresenter module while it is on (`propresenter.panel_offers`).
pub const PRO_OFFERS: &str = "propresenter.offers";

pub struct ProOffers {
    /// The slide's lyrics, while the operator has them on for panels and ProPresenter is set up.
    pub lyrics: Box<dyn Fn() -> bool + Send + Sync>,
    /// The timers, while ProPresenter is set up.
    pub timers: Box<dyn Fn() -> bool + Send + Sync>,
}

/// `Arc<Pictures>` under `pictures.<module id>`: live pictures one module lends to another to draw, such as a box of a multiview.
/// A source is named `<module id>:<key>`.
pub const PICTURES: &str = "pictures.";

/// A picture being decoded for someone; dropping it stops the work.
pub trait PictureTap: Send + Sync {
    /// The newest picture, RGB at the size asked for, and when it arrived.
    fn latest(&self) -> Option<(std::sync::Arc<[u8]>, std::time::Instant)>;
    /// Why there is no picture, short enough to draw in its place, when the lender knows.
    fn note(&self) -> Option<&'static str> {
        None
    }
}

/// `(key, name)` of everything that can be drawn now; empty when this computer cannot decode.
pub type PictureList = dyn Fn() -> Vec<(String, String)> + Send + Sync;
/// Start decoding `key` at a width and height.
pub type PictureOpen = dyn Fn(&str, usize, usize) -> Option<Box<dyn PictureTap>> + Send + Sync;

pub struct Pictures {
    pub list: Box<PictureList>,
    pub open: Box<PictureOpen>,
    /// The switcher input a key is, for its tally border; 0 is none.
    pub tally: Box<dyn Fn(&str) -> i64 + Send + Sync>,
}

/// `Arc<PtzCameras>`: moves PTZ cameras reached by NDI, for a module that has no NDI of its own.
pub const PTZ_NDI: &str = "ptz.ndi";

/// What a PTZ camera can be told.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PtzMove {
    /// Go to a saved position.
    Recall(u8),
    /// Save where it points now.
    Store(u8),
    /// Keep moving at these speeds, -1 to 1 (`pan` right, `tilt` up, `zoom` in); all zero stops.
    Drive { pan: f32, tilt: f32, zoom: f32 },
}

/// Send one move to the NDI source of this name; `false` when it did not take it.
pub type PtzSend = dyn Fn(String, PtzMove) -> crate::future::BoxFuture<'static, bool> + Send + Sync;

pub struct PtzCameras {
    pub send: Box<PtzSend>,
}

/// `Arc<TagAction>` under `tag.action.<name>`: what a ProPresenter slide-note tag does in Relay, provided by whoever can do it (core for capture,
/// panels and alerts; a module for its own: `light`, `obs`, `reaper`). It takes the tag's value and says in a sentence what it did.
pub const TAG_ACTION: &str = "tag.action.";

pub type TagActionFn = dyn Fn(Option<String>) -> BoxFuture<'static, Result<String, String>> + Send + Sync;

pub struct TagAction(pub Box<TagActionFn>);

// ------------------------------------------------------------------------------------------------------- signage's content
/// `Arc<ContentCap>`: signage's library, as far as a module that adds files and playlists needs it (`signage.content`).
pub const SIGNAGE_CONTENT: &str = "signage.content";

pub struct ContentCap(pub Arc<dyn SignageContent>);

/// A change signage refused, in a fixed sentence for the log; the admin page never shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentError(pub String);

pub type ContentResult<T> = Result<T, ContentError>;

pub trait SignageContent: Send + Sync + 'static {
    /// The most bytes of an image or a video signage keeps.
    fn limit(&self, image: bool) -> u64;
    /// Every media row, as signage lists it (`id`, `name`, `sha256`, ...).
    fn media_list(&self) -> BoxFuture<'_, ContentResult<Vec<Value>>>;
    /// Keep an upload arriving as a body. `Ok(None)` is a file signage does not play or one that is too large; `Ok(Some((sha256, ext, size)))` is kept.
    fn receive(&self, body: Body) -> BoxFuture<'_, ContentResult<Option<(String, String, u64)>>>;
    fn media_add<'a>(&'a self, name: &'a str, sha: &'a str, ext: &'a str, size: u64) -> BoxFuture<'a, ContentResult<Value>>;
    /// Refused (an error) while a playlist still uses the file.
    fn media_delete<'a>(&'a self, id: &'a str) -> BoxFuture<'a, ContentResult<()>>;
    fn playlists(&self) -> BoxFuture<'_, ContentResult<Vec<Value>>>;
    fn playlist_create<'a>(&'a self, name: &'a str) -> BoxFuture<'a, ContentResult<Value>>;
    fn playlist_set_items<'a>(&'a self, id: i64, items: &'a Value) -> BoxFuture<'a, ContentResult<()>>;
    /// The address of the player showing the screen with this core id (the Screens page links it), `""` when it has none.
    fn screen_path(&self, _core_id: i64) -> BoxFuture<'_, ContentResult<String>> {
        Box::pin(async { Ok(String::new()) })
    }
    /// A screen set to show a playlist needs a player of its own: make one when it has none.
    fn ensure_screen<'a>(&'a self, _core_screen: &'a Value) -> BoxFuture<'a, ContentResult<()>> {
        Box::pin(async { Ok(()) })
    }
    /// Keep a small picture for a media row (its thumbnail in the admin page). A library without thumbnails keeps nothing.
    fn media_thumb<'a>(&'a self, _id: &'a str, _data: &'a [u8]) -> BoxFuture<'a, ContentResult<()>> {
        Box::pin(async { Ok(()) })
    }
}

// ----------------------------------------------------------------------------------------------------- signage's layers and control
/// `signage.layer.<name>` (`name` is `tag`): what a module puts on a screen above the schedule, as `Arc<SignageLayer>`. Called with the screen's record
/// and the time (epoch seconds); `Some({"playlist_id", "why"})` claims the screen.
pub const SIGNAGE_LAYER: &str = "signage.layer.";

pub type LayerFn = dyn Fn(&Value, i64) -> Option<Value> + Send + Sync;

pub struct SignageLayer(pub Box<LayerFn>);

/// `Arc<ControlCap>`: what a module that drives signage screens (ProPresenter's slide-note tags) needs of signage, provided while signage is on.
pub const SIGNAGE_CONTROL: &str = "signage.control";

pub struct ControlCap(pub Arc<dyn SignageControl>);

pub trait SignageControl: Send + Sync + 'static {
    fn screens(&self) -> BoxFuture<'_, ContentResult<Vec<Value>>>;
    fn groups(&self) -> BoxFuture<'_, ContentResult<Vec<Value>>>;
    fn playlists(&self) -> BoxFuture<'_, ContentResult<Vec<Value>>>;
    fn media_list(&self) -> BoxFuture<'_, ContentResult<Vec<Value>>>;
    /// Send one picture to a screen, a group (`target` is `screen`, `group` or `all`) to play once. `Err` carries signage's own sentence.
    fn push_set<'a>(&'a self, target: &'a str, target_id: i64, media_id: &'a str) -> BoxFuture<'a, ContentResult<()>>;
    /// Put the live captions or the service view (`captions`, `service`) on a screen until cleared.
    fn live_view_set<'a>(&'a self, target: &'a str, target_id: i64, view: &'a str) -> BoxFuture<'a, ContentResult<()>>;
    /// End what was put on a screen; `Ok(false)` when nothing was.
    fn takeover_clear<'a>(&'a self, target: &'a str, target_id: i64) -> BoxFuture<'a, ContentResult<bool>>;
    /// End every push and live view; how many ended.
    fn takeover_clear_all(&self) -> BoxFuture<'_, ContentResult<u64>>;
    /// Tell the players something changed.
    fn bump(&self);
}

// ------------------------------------------------------------------------------------------------------------- directory
/// `Arc<DirectoryCap>`: teams and positions by ref (`app/directory.py`).
pub const DIRECTORY: &str = "core.directory";

pub struct DirectoryCap(pub Arc<dyn Directory>);

/// The provider every ref here names: Planning Center.
pub const PCO: &str = "pco";

/// A team or position the provider lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirItem {
    pub reference: String,
    pub name: String,
    /// A position's team ref; `""` for a team.
    pub parent: String,
    /// A position's team name; `""` for a team.
    pub team: String,
    pub missing: bool,
}

/// How a saved ref and name are shown (`directory.describe`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Described {
    pub name: String,
    pub missing: bool,
    pub unmatched: bool,
}

pub trait Directory: Send + Sync + 'static {
    /// Every position the provider lists or listed, not missing or missing alike.
    fn positions(&self) -> Vec<DirItem>;
    fn describe(&self, reference: &str, saved: &str) -> Described;
    /// Whether this team or position ref is one the provider lists or listed (`directory.item` is not `None`).
    fn knows(&self, reference: &str) -> bool;
    /// Every team the provider lists or listed, by name (`directory.teams`); `parent` and `team` are empty.
    fn teams(&self) -> Vec<DirItem> {
        Vec::new()
    }
    /// What is cached for a team or position ref (`directory.item`), or `None` when it was never heard of.
    fn item(&self, _reference: &str) -> Option<DirItem> {
        None
    }
    /// The ref of the one team (`kind` is `"team"`) or position whose name is `text` by `text::same_name`, or `None` when none or several
    /// have it, and never one that is missing (`directory.match_name`).
    fn match_name(&self, kind: &str, text: &str) -> Option<String> {
        let all = if kind == "team" { self.teams() } else { self.positions() };
        let mut found = all.into_iter().filter(|i| !i.missing && crate::text::same_name(&i.name, text));
        let first = found.next()?;
        found.next().is_none().then_some(first.reference)
    }
    /// Bring what the methods above read up to date. A caller awaits this once before it reads, so the methods stay plain functions.
    fn refresh(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// `"team:pco:12"`.
pub fn team_ref(team_id: &str) -> String {
    format!("team:{PCO}:{team_id}")
}

/// `"position:pco:12/34"`: position 34 of team 12.
pub fn position_ref(team_id: &str, position_id: &str) -> String {
    format!("position:{PCO}:{team_id}/{position_id}")
}

/// `("position", "pco", "12/34")` from `"position:pco:12/34"`; `None` for anything that is not a team or position ref.
pub fn parse_item(text: &str) -> Option<(&str, &str, &str)> {
    let (kind, rest) = text.split_once(':')?;
    let (provider, ident) = rest.split_once(':')?;
    (matches!(kind, "team" | "position") && !provider.is_empty() && !ident.is_empty()).then_some((kind, provider, ident))
}

/// The team ref a team or position ref belongs to (a team's own ref is its own team).
pub fn team_of(text: &str) -> Option<String> {
    let (kind, provider, ident) = parse_item(text)?;
    Some(if kind == "team" { text.to_owned() } else { format!("team:{provider}:{}", ident.split('/').next().unwrap_or("")) })
}

// -------------------------------------------------------------------------------------------------------------- channels
/// `Arc<ChannelsCap>`: the channels core holds (`app/channels.py`): audio, video and talk.
pub const CHANNELS: &str = "core.channels";

pub struct ChannelsCap(pub Arc<dyn ChannelCatalog>);

/// One channel as a module reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    pub reference: String,
    /// The name shown for it.
    pub shown: String,
    pub number: Option<String>,
    pub missing: bool,
    /// `"source"` or `"destination"`.
    pub direction: String,
}

pub trait ChannelCatalog: Send + Sync + 'static {
    /// The channel a ref names, whether present or missing, or `None` when it names none.
    fn by_ref(&self, reference: &str) -> Option<Channel>;
    /// Every audio channel core holds.
    fn audio(&self) -> Vec<Channel>;
    /// `{key: channel ref}` for the ends `provider` has reported, a merged one pointing at the channel that holds it now: what a module
    /// puts on a camera it publishes into the tally.
    fn refs(&self, _provider: &str) -> HashMap<String, String> {
        HashMap::new()
    }
    /// Bring what the methods above read up to date; awaited once before a caller reads.
    fn refresh(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// The id in `"channel:relay:5"`, or `None` for anything else.
pub fn channel_id(text: &str) -> Option<i64> {
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() != 3 || parts[0] != "channel" || parts[1] != "relay" || parts[2].is_empty() || !parts[2].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    parts[2].parse().ok()
}

// ------------------------------------------------------------------------------------------------------------ feed extras
/// `Arc<FeedExtra>`: extra fields for a service type's Service feed message, a function of the service type id (`propresenter.feed_extra`):
/// which plan item ProPresenter has up. A module that is off provides none.
pub const FEED_EXTRA: &str = "propresenter.feed_extra";

pub type FeedExtraFn = dyn Fn(&str) -> Option<Value> + Send + Sync;

pub struct FeedExtra(pub Box<FeedExtraFn>);

// ---------------------------------------------------------------------------------------------------------- the link to the plan
/// `Arc<PlanLink>`: the plan Planning Center follows, as far as ProPresenter's link needs it (`plan.follower`, `plan.control` and `plan.api` in Python):
/// the followed service types with their items and LIVE state, and the means to move LIVE the way a panel's Next and Previous do. Provided by Planning
/// Center while it is on.
pub const PLAN_LINK: &str = "plan.link";

/// The songs of one plan, in order: `[{"id", "title", "key", "arrangement", "sequence": [labels], "lyrics", "author", "copyright", "ccli_number", "pdf"}]`.
/// `pdf` is the item's lyric sheet in base64, there only when it has one.
pub const PLAN_SONGS: &str = "plan.songs";

pub struct PlanSongs(pub Box<PlanSongsOf>);

/// Service type id and plan id in; the songs, or a sentence for the operator, out.
pub type PlanSongsOf = dyn Fn(String, String) -> BoxFuture<'static, Result<Vec<Value>, &'static str>> + Send + Sync;

/// One followed service type.
#[derive(Debug, Clone, Default)]
pub struct LinkTrack {
    pub service_type: String,
    /// The name Planning Center gives the service type, `""` until read.
    pub name: String,
    /// `{"id", "title", "dates"}` of the plan followed, or `None`.
    pub plan: Option<Value>,
    /// The plan's day as `YYYY-MM-DD`.
    pub day: String,
    /// The plan's items in order: `[{"id", "title", "type", "key"}]` (`key` as typed on the plan, for songs).
    pub items: Vec<Value>,
    /// Planning Center's LIVE answer: `{"current": {"item"}, "controller": {"id", "name"}}`.
    pub live: Option<Value>,
    /// Who is scheduled on the plan, one row per person per position: `{"person", "name", "team", "team_id", "position", "position_id", "status"}`.
    pub team: Vec<Value>,
    /// The plan's service times (`plan["times"]`): `{"id", "type", "name", "starts_at", ...}`, `starts_at` in epoch seconds.
    pub times: Vec<Value>,
    /// The zone plan days are read in (an IANA id such as `America/New_York`): Planning Center's, else Relay's. The same on every track.
    pub zone: String,
    /// The building refs that follow this service type as their own (#1026).
    pub buildings: Vec<String>,
    /// The service type is followed for the whole church: it is the plan of a building that picked none of its own.
    pub whole_church: bool,
}

/// The tracks a building follows: the ones it picked, else the whole church's. `""` (no building) is all of them.
pub fn tracks_in(mut tracks: Vec<LinkTrack>, building: &str) -> Vec<LinkTrack> {
    if building.is_empty() {
        return tracks;
    }
    let own = tracks.iter().any(|t| t.buildings.iter().any(|b| b == building));
    tracks.retain(|t| if own { t.buildings.iter().any(|b| b == building) } else { t.whole_church });
    tracks
}

/// How a try at moving LIVE ended: a fixed code, the steps pressed, and the name of whoever holds control when it was someone else.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriveResult {
    pub result: String,
    pub steps: u32,
    pub who: String,
}

pub type DriveFn = dyn Fn(String, Vec<String>, Vec<String>, bool) -> BoxFuture<'static, DriveResult> + Send + Sync;

pub struct PlanLink {
    /// A token is saved: Planning Center is usable.
    pub connected: Box<dyn Fn() -> bool + Send + Sync>,
    pub tracks: Box<dyn Fn() -> Vec<LinkTrack> + Send + Sync>,
    /// Move LIVE of service type `.0` to one of the item ids `.2` (`.1` is the plan's item ids in order); `.3` allows going back.
    pub drive: Box<DriveFn>,
}

// ------------------------------------------------------------------------------------------------------------------------------ helpers
/// `Arc<HelpersCap>`: the Relay Helpers paired with this install and connected to it (`app/helperhub.py`), provided by the server while it holds the
/// helpers' sockets. A module asks one that has a capability (`propresenter` can `open_files`) to run an operation on its own computer.
pub const HELPERS: &str = "core.helpers";

pub struct HelpersCap(pub Arc<dyn Helpers>);

/// Why a helper call did not give an answer: a sentence the helper or Relay wrote for the operator, never an error's own text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperError(pub String);

/// A paired helper that offers something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperSeen {
    pub id: String,
    pub name: String,
    pub online: bool,
}

pub trait Helpers: Send + Sync + 'static {
    /// Every paired helper that offers `op` of `cap`, connected now or when it was last here.
    fn list(&self, cap: &str, op: &str) -> Vec<HelperSeen>;
    /// `call`, asked of one helper by id: each computer has its own.
    fn call_on<'a>(&'a self, id: &'a str, cap: &'a str, op: &'a str, args: Value) -> BoxFuture<'a, Result<Value, HelperError>>;
    /// The name of the connected helper that can do `op` of `cap`, or `None`.
    fn find(&self, cap: &str, op: &str) -> Option<String>;
    /// How many helpers are paired, connected or not.
    fn paired(&self) -> usize;
    /// Ask a helper to run `op` of `cap` and return its data.
    fn call<'a>(&'a self, cap: &'a str, op: &'a str, args: Value) -> BoxFuture<'a, Result<Value, HelperError>>;
}

// -------------------------------------------------------------------------------------------------------------------- board follow
/// `board.follow.<source>` (`Arc<BoardFollow>`): what a board page set to follow another program reads (`Module.board_follow`): `{"name", "connected",
/// "now": {"presentation", "group", "label"}, "suggest": {"presentation": [...], "group": [...], "label": [...]}}`. `None` while it cannot say.
pub const BOARD_FOLLOW: &str = "board.follow.";

pub struct BoardFollow(pub Box<dyn Fn() -> Option<Value> + Send + Sync>);

// ------------------------------------------------------------------------------------------------------- what a module reports of itself
/// `Arc<StreamsCap>`: the shared stream status (`app/streamstatus.py`): what a module that watches a stream (OBS) says of it, one entry per module id.
/// Provided by the server while it serves the status feed.
pub const STREAMS: &str = "core.streams";

pub struct StreamsCap(pub Arc<dyn StreamBoard>);

/// One module's entry in the stream status.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StreamEntry {
    pub label: String,
    /// `None`: not known (not connected yet).
    pub on_air: Option<bool>,
    /// `ok`, `warn`, `error` or `idle`.
    pub health: String,
    /// When the stream went live, epoch seconds, so a screen counts the elapsed time itself.
    pub live_since: Option<f64>,
    /// How many are watching; `None` when the provider gives no count.
    pub viewers: Option<i64>,
    /// For the admin page only.
    pub detail: String,
}

/// How long the last on-air answer stands while the board cannot tell, in seconds. A fault on the control network is not the stream ending.
pub const ON_AIR_HOLD_S: f64 = 600.0;

/// What something acting on [`StreamBoard::on_air`] believes: the last answer, held while there is none, for [`ON_AIR_HOLD_S`].
#[derive(Debug, Clone, Copy, Default)]
pub struct HeldAir {
    last: Option<bool>,
    unknown_since: Option<f64>,
}

impl HeldAir {
    /// What was believed at the last [`HeldAir::read`]; `None` before anything said.
    pub fn last(&self) -> Option<bool> {
        self.last
    }

    /// Take what the board says at `now` (epoch seconds) and answer what to believe.
    pub fn read(&mut self, said: Option<bool>, now: f64) -> Option<bool> {
        if said.is_some() {
            (self.last, self.unknown_since) = (said, None);
        } else if now - *self.unknown_since.get_or_insert(now) >= ON_AIR_HOLD_S {
            self.last = Some(false);
        }
        self.last
    }
}

pub trait StreamBoard: Send + Sync + 'static {
    /// Replace `source`'s entry. A refusal (an id that is not a module id, a health nobody knows) is a fixed sentence.
    fn publish(&self, source: &str, entry: StreamEntry) -> Result<(), &'static str>;
    fn clear(&self, source: &str);
    /// `source` has been recording since `since` (epoch seconds), or is not (`None`). A recording is not a livestream: it does
    /// not count towards on air, and it is shown beside it.
    fn recording(&self, _source: &str, _since: Option<f64>) {}
    /// `Some(true)`: a source says the stream is on air. `None`: none does, but one that last said so can no longer tell (its connection
    /// is down). A board that cannot be read says no. Act on it through [`HeldAir`].
    fn on_air(&self) -> Option<bool> {
        Some(false)
    }
    /// Any source other than `source` says it is on air: how often a module that spends quota (YouTube) checks.
    fn others_on_air(&self, _source: &str) -> bool {
        false
    }
}

/// `Arc<BoardWidgets>` provided as `board.widgets.<module id>` while the module is on: the widget types it offers to Boards and what each
/// shows (`board_widgets` and `board_data` in Python). The types start with the module's id and a dot (`ndi.summary`).
pub const BOARD_WIDGETS: &str = "board.widgets.";

pub type WidgetData = dyn Fn(&[Value]) -> Value + Send + Sync;

pub struct BoardWidgets {
    /// The widget definitions, asked for each time since a choice (a list of sources) changes.
    pub definitions: Box<dyn Fn() -> Vec<Value> + Send + Sync>,
    /// What each of the module's items on a board shows now: `{item id: data}`. An item is `{"id", "type", "props"}`.
    pub data: Box<WidgetData>,
}

/// `Arc<BoardFetch>` provided as `board.fetch.<module id>`: [`BoardWidgets::data`] for a module that has to wait for what it shows
/// (a database). Asked as well as `data`; what it answers for an item wins.
pub const BOARD_FETCH: &str = "board.fetch.";

pub type WidgetFetch = dyn Fn(Vec<Value>) -> BoxFuture<'static, Value> + Send + Sync;

pub struct BoardFetch(pub Box<WidgetFetch>);

/// One press of a module's button, or move of its fader, on a board. Core has checked the widget's press permission.
pub struct Pressing {
    /// The board's item: `{"id", "type", "props"}`.
    pub item: Value,
    /// The JSON the screen sent, `null` when none (a fader's `{"strip", "pos"}`).
    pub body: Value,
    /// The press as a request, so the module's audit entry names who pressed (`Host::note`).
    pub parts: axum::http::request::Parts,
}

/// `Arc<BoardBuildings>` provided as `board.buildings.<module id>`: the buildings one button acts in, as `gate_in` asks them.
/// Core lets someone without the church-wide press permission press it when they hold it in all of them. `None` when the
/// button belongs to the whole church or cannot be told.
pub const BOARD_BUILDINGS: &str = "board.buildings.";

pub type ItemBuildings = dyn Fn(&Value) -> Option<Vec<String>> + Send + Sync;

pub struct BoardBuildings(pub Box<ItemBuildings>);

/// `Arc<BoardPress>` provided as `board.press.<module id>` while the module is on (`Module.board_press`): answers `{"ok": true}` or
/// `{"ok": false, "error": "<a fixed sentence>"}`. The module writes its own audit entry for what it did.
pub const BOARD_PRESS: &str = "board.press.";

pub type PressHook = dyn Fn(Pressing) -> BoxFuture<'static, Value> + Send + Sync;

pub struct BoardPress(pub Box<PressHook>);

/// `Arc<TallyCap>`: the shared tally (`app/tally.py`): which cameras are on program and preview. Provided by the server, which also answers
/// `/stream?stream=tally`.
pub const TALLY: &str = "core.tally";

pub struct TallyCap(pub Arc<dyn TallyBoard>);

pub trait TallyBoard: Send + Sync + 'static {
    /// Replace everything `source` knows: `[{"n", "name", "program", "preview"}]`.
    fn publish(&self, source: &str, cameras: Vec<Value>);
    fn clear(&self, source: &str);
    /// The cameras every source published together: `[{"n", "program", "preview"}]`, a camera on program or preview when any source says so.
    /// A board that cannot be read says none.
    fn cameras(&self) -> Vec<Value> {
        Vec::new()
    }
}

/// `Arc<AlertButtonsCap>`: the operator's alert buttons, as far as a module that raises one of them needs (`alerts.button`, `alerts.latest`, `alerts.press`).
pub const ALERT_BUTTONS: &str = "core.alert_buttons";

pub struct AlertButtonsCap(pub Arc<dyn AlertButtons>);

pub trait AlertButtons: Send + Sync + 'static {
    /// Every button, `(id, name)`, in the operator's order.
    fn buttons(&self) -> Vec<(String, String)>;
    fn exists(&self, id: &str) -> bool;
    /// The button's alert is flashing now.
    fn is_on(&self, id: &str) -> bool;
    /// Press it as `sender`; `false` when it did not go (no such button, or refused).
    fn press(&self, id: &str, sender: &str) -> bool;
    /// End the button's flashing alert (the Python `alerts.cancel`); `false` when there is no such button. The default does nothing.
    fn cancel(&self, _id: &str) -> bool {
        false
    }
    /// The newest alert on the button: its id and `on`, `seen`, `cancelled` or `missed`, so a module can tell its own alert
    /// from a later one and one nobody saw from one somebody did. `None` when there is none to tell of (the default).
    fn latest(&self, _id: &str) -> Option<(String, String)> {
        None
    }
    /// The operator's saved stage messages, `(id, text)`. The default has none.
    fn messages(&self) -> Vec<(String, String)> {
        Vec::new()
    }
    /// Show a saved stage message as `sender`; `false` when it did not go (no such message, or refused). The default does nothing.
    fn show_message(&self, _id: &str, _sender: &str) -> bool {
        false
    }
}

/// `Arc<SerialConnectionsCap>`: the serial connections the operator saved on System > Connections, so a module can open
/// its own `relay_links::serial::Link` to one. Read it again before using a handle: the operator may have changed it.
pub const SERIAL_CONNECTIONS: &str = "core.serial_connections";

/// One saved serial connection. `link` is what `relay_links::serial::Settings::clean` reads.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedSerial {
    pub id: i64,
    pub name: String,
    pub traffic: String,
    pub link: Value,
}

pub struct SerialConnectionsCap(pub Arc<dyn SerialConnections>);

pub trait SerialConnections: Send + Sync + 'static {
    /// By name; `None` when they cannot be read just now.
    fn list(&self) -> crate::future::BoxFuture<'_, Option<Vec<SavedSerial>>>;
}

/// `Arc<HubCap>`: the caption hub, so a module can be handed every committed line (`hub.add_line_sink`). Provided by the server while it runs captions.
pub const HUB: &str = "core.hub";

pub struct HubCap(pub Arc<crate::hub::Hub>);

/// Announced when the stream starts or stops (Relay's Start and Stop): the modules that follow them begin or end what they are set to.
pub const STREAM_STARTED: &str = "stream.started";
pub const STREAM_STOPPED: &str = "stream.stopped";

// ------------------------------------------------------------------------------------------------------------------ Dante (#674)
/// `Arc<InterfacesCap>`: this computer's network ports, as far as a module that must know "this computer" needs (`netinfo.interfaces`).
pub const INTERFACES: &str = "core.interfaces";

/// One network port of this computer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalPort {
    /// Its IPv4 and IPv6 addresses, without a prefix length.
    pub addresses: Vec<String>,
    /// `aa:bb:cc:dd:ee:ff`, or empty.
    pub mac: String,
    /// A virtual or tunnel port (not one a Dante network is on).
    pub virtual_: bool,
}

pub struct InterfacesCap(pub Box<dyn Fn() -> Vec<LocalPort> + Send + Sync>);

/// `Arc<GearFeed>` provided as `gear.dante` while the Dante module is on: the boxes for the network map and each device's transmit channels as
/// core channels (`{"devices": [...], "channels": [...]}`), or `None` until the first scan has run.
pub const GEAR_DANTE: &str = "gear.dante";

pub struct GearFeed(pub Box<dyn Fn() -> Option<Value> + Send + Sync>);

/// `Arc<Preflight>` provided as `preflight.<module id>`: a module's own presets on the pre-service check. `check` compares a
/// preset with the gear and changes nothing; each row is `{"name", "expected", "actual", "state": "differs" | "unknown"}`,
/// and an empty list is all as expected.
pub const PREFLIGHT_PREFIX: &str = "preflight.";

pub type PreflightPresets = dyn Fn() -> BoxFuture<'static, Vec<Value>> + Send + Sync;
pub type PreflightCheck = dyn Fn(i64) -> BoxFuture<'static, Vec<Value>> + Send + Sync;

pub struct Preflight {
    pub label: &'static str,
    /// `[{"id", "name"}]`.
    pub presets: Box<PreflightPresets>,
    pub check: Box<PreflightCheck>,
}

/// `Arc<Readiness>` provided as `ready.<owner>`: things the pre-service check looks at that are not routes (mic batteries, panels
/// checked in). Each row is `{"name", "ok": bool, "detail"}`; looking changes nothing.
pub const READINESS_PREFIX: &str = "ready.";

pub struct Readiness {
    pub label: &'static str,
    pub check: Box<dyn Fn() -> Vec<Value> + Send + Sync>,
}

/// `Arc<PreService>` provided as `core.preservice`: the pre-service check as anyone on the crew may read it,
/// `{"routes": [{"label", "state"}], "ready": [{"label", "rows"}], "modules": [{"name", "health"}]}`, or null when unknown.
pub const PRE_SERVICE: &str = "core.preservice";

pub struct PreService(pub Box<dyn Fn() -> BoxFuture<'static, Value> + Send + Sync>);

/// `Arc<NetCovers>` provided as `netwatch.covers.<module id>`: flags of network-map devices (`"dante"`) the module already
/// alerts for, so core does not alert for them a second time.
pub const NETWATCH_COVERS_PREFIX: &str = "netwatch.covers.";

pub struct NetCovers(pub &'static [&'static str]);

/// `Arc<InputLabels>` provided as `audio.input_labels`: given the audio input devices (`[{"index", "name", ...}]`), `{"<index>": {"kind", "feeds"}}`
/// for the ones that are Dante sound cards.
pub const INPUT_LABELS: &str = "audio.input_labels";

pub type InputLabelsFn = dyn Fn(&[Value]) -> Value + Send + Sync;

pub struct InputLabels(pub Box<InputLabelsFn>);

/// `Arc<NoSoundSteps>` provided as `nosound.dante`: the steps of the "No sound?" walk upstream of Relay's input. `order` is where it sits on the way
/// upstream (lower is nearer Relay: Dante is 10).
pub const NOSOUND_DANTE: &str = "nosound.dante";

pub struct NoSoundSteps {
    pub order: i64,
    pub steps: Box<StepsFn>,
}

pub type StepsFn = dyn Fn(&Value) -> Vec<Value> + Send + Sync;

/// `Arc<DeviceList>` provided as `dante.routing`: the Dante devices Relay found, read-only (the signal map joins a patch list to it).
pub const DANTE_ROUTING: &str = "dante.routing";

pub struct DeviceList(pub Box<dyn Fn() -> Vec<Value> + Send + Sync>);

/// `Arc<TraceSource>` provided as `trace.<module>`: the hops of the signal path only that module knows (#821). Core joins them to its own
/// cables and routes, and shows them to a caller who has `permission`.
pub const TRACE_PREFIX: &str = "trace.";

/// Each hop is `{"from": point, "to": point, "by": "...", "state": "ok"|"differs"|"unknown", "why": "..."}`, in the direction the signal
/// goes. A point names a core channel (`{"end": [provider, key]}`), a core connector (`{"port": [gear key, port key]}`) or, when it is
/// neither or core has not recorded it yet, itself (`{"id", "name", "device"}`, which may sit beside `end` or `port`).
pub struct TraceSource {
    pub permission: &'static str,
    pub hops: Box<TraceFn>,
}

pub type TraceFn = dyn Fn() -> BoxFuture<'static, Vec<Value>> + Send + Sync;

/// `Arc<EncoderFeed>` provided as `stream.encoder.<module>`: the encoders that module follows, and the event each one is set to send to (#1224). A
/// module that knows the scheduled event compares the two. Read-only: nothing here starts, stops or changes an encoder.
pub const ENCODERS: &str = "stream.encoder.";

/// Shown only to a caller who has `permission`, like a [`TraceSource`].
pub struct EncoderFeed {
    pub permission: &'static str,
    pub now: Box<dyn Fn() -> Vec<EncoderSeen> + Send + Sync>,
}

/// One encoder, as its module last heard it. Never a stream key or a server address.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EncoderSeen {
    /// Lower-case letters, digits, `_` and `-`, the same after a restart.
    pub id: String,
    pub name: String,
    /// Whether it is sending a stream; `None`: not known.
    pub sending: Option<bool>,
    /// The platform's ID of the event it is set to; `""`: it names none.
    pub event: String,
    /// How long ago `event` was read; `None`: not read on this connection.
    pub heard: Option<std::time::Duration>,
}

// ---------------------------------------------------------------------------------------------------------------- schedules (#723)
/// `schedules.used.<module>`: where a module picks a named schedule, for the Schedules page's "used by" and to keep a schedule in use from
/// being deleted. Called with the ref (`schedule:relay:<id>`), it gives `[{"where": "Signage", "what": "Slot on all screens"}]`.
pub const SCHEDULE_USERS_PREFIX: &str = "schedules.used.";

pub type ScheduleUsersFn = dyn Fn(String) -> BoxFuture<'static, Vec<Value>> + Send + Sync;

pub struct ScheduleUsers(pub Box<ScheduleUsersFn>);

// ---------------------------------------------------------------------------------------------------------------- /screen (#767)
/// `screen_pages.<param>`: a page a module serves at `/screen?<param>=...` (`app/main.py` `page_screen`). The value is the module's own
/// path, which `/screen` sends the browser on to with the query as it came.
pub const SCREEN_PAGE_PREFIX: &str = "screen_pages.";

pub struct ScreenPage(pub &'static str);

// ---------------------------------------------------------------------------------------------------------------- REAPER (#669)
/// `Arc<ScheduleOpenCap>`: one of the schedules the operator picked for the engine has a window open now (`schedule_open` in the Python REAPER). The
/// server provides it while it runs the engine's scheduler.
pub const SCHEDULE_OPEN: &str = "core.schedule_open";

pub struct ScheduleOpenCap(pub Box<dyn Fn() -> bool + Send + Sync>);

/// `Arc<ScheduleWindowsCap>`: the service windows of the schedules the operator picked for the engine that overlap `[from, to]` (UTC epoch seconds), merged
/// where they touch, in the zone the operator set and with Planning Center's service times when that module is on (`relay_core::schedules::windows`).
/// Talkback follows these to start and stop with the services (#841). The server provides it while it runs the engine's scheduler; it reads the schedules
/// afresh on every call, so an edited, deleted or moved service shows at once.
pub const SCHEDULE_WINDOWS: &str = "core.schedule_windows";

pub struct ScheduleWindowsCap(pub Box<dyn Fn(i64, i64) -> Vec<crate::schedules::Window> + Send + Sync>);

/// `Arc<StreamRunningCap>`: Relay's Start has been pressed and the stream is running (`stream.running`). The server provides it while it runs the
/// captions engine.
pub const STREAM_RUNNING: &str = "core.stream_running";

pub struct StreamRunningCap(pub Box<dyn Fn() -> bool + Send + Sync>);

/// Announced when a stage message is sent (alerts' `message.sent`); the argument is the message's text.
pub const MESSAGE_SENT: &str = "alerts.message_sent";

/// `Arc<GearFeed>` provided as `gear.reaper` while the REAPER module is on: the computers it records on, for the network map (`{"devices": [...]}`).
pub const GEAR_REAPER: &str = "gear.reaper";

// ---------------------------------------------------------------------------------------------------------------- UniFi (#678)
/// `Arc<GearFeed>` provided as `gear.unifi` while the UniFi module is on: its switches, access points and gateway with their ports, and the clients on the
/// network with the switch port each is on (`{"devices": [...]}`), for the network map.
pub const GEAR_UNIFI: &str = "gear.unifi";

// ---------------------------------------------------------------------------------------------------------------- Blackmagic (#670)
/// `Arc<GearFeed>` provided as `gear.blackmagic` while the Blackmagic module is on: its devices for the network map (`{"devices": [...]}`), and the connectors
/// and video channels of each device that is connected (`"ports"` and `"channels"`; none names a gear id).
pub const GEAR_BLACKMAGIC: &str = "gear.blackmagic";

/// `Arc<GearFeed>` provided as `gear.obs` and `gear.propresenter` while those modules are on: the computers they control, for the network map
/// (`{"devices": [...]}`). OBS adds the scenes of each connected computer as channels (`"channels": [{"within": "<id>:", "items": [...]}]`).
pub const GEAR_OBS: &str = "gear.obs";
pub const GEAR_PROPRESENTER: &str = "gear.propresenter";

/// A configured address as the network map's `ip` (when it is one) or `host` (a name); empty text gives neither.
pub fn map_address(host: &str) -> serde_json::Value {
    let h = host.trim();
    match h.parse::<std::net::IpAddr>() {
        Ok(ip) => serde_json::json!({"ip": ip.to_string()}),
        Err(_) if !h.is_empty() => serde_json::json!({"host": h}),
        Err(_) => serde_json::json!({}),
    }
}

/// `Arc<RecordingCap>` provided as `reaper.recording` while the REAPER module is on: what core's `control_recording` asks for. It takes the command
/// (`record`, `stop`, `marker`, `action`), its value (a marker's name, an action's number) and where it came from, and answers the names of the
/// computers that did it, or a sentence.
pub const RECORDING: &str = "reaper.recording";

pub type RecordingFn = dyn Fn(String, String, String) -> BoxFuture<'static, Result<Vec<String>, String>> + Send + Sync;

pub struct RecordingCap(pub Box<RecordingFn>);

// ---------------------------------------------------------------------------------------------------------- Alert events out (#682)
/// `Arc<AlertEventsCap>`: what the alerts hand a module that tells other products about them (`alerts.listeners` and `alerts.state()["buttons"]`).
/// Provided by the server while it runs the alerts.
pub const ALERT_EVENTS: &str = "core.alert_events";

pub struct AlertEventsCap(pub Arc<dyn AlertEvents>);

pub trait AlertEvents: Send + Sync + 'static {
    /// Call `f` with each event (`{"event": "alert.sent" | "alert.acknowledged" | "alert.ended" | "message.sent", ...}`) from now on, replacing the
    /// listener of the same `name`. `f` runs on the sender's thread and must not block.
    fn listen(&self, name: &str, f: Box<dyn Fn(&Value) + Send + Sync>);
    /// Stop calling the listener `name`.
    fn unlisten(&self, name: &str);
    /// Every button and how its newest alert stands: `{"id", "name", "state", "from", "seen_on", "reply"}`, in the operator's order.
    fn buttons(&self) -> Vec<Value>;
}

// ------------------------------------------------------------------------------------------------------------ Parent paging (#681)
/// Why a read or a write a module asked another module for did not work: a short `kind` the asker turns into its own fixed sentence, and the HTTP status
/// when there was one. Never the other product's own text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    /// Planning Center: `auth`, `rate`, `network`, `http`. ProPresenter: `view_only`, `http`, `network`, `timeout`, `bad`, `invalid`.
    pub kind: &'static str,
    /// The HTTP status of a refusal, else 0.
    pub status: u16,
}

/// `Arc<PlanCheckins>` provided as `plan.checkins` while Planning Center is on: a read of the connected account's Check-Ins (`plan.api`'s `client.get`
/// for `/check-ins/...` paths in Python). The answer is the JSON:API document as Planning Center sent it.
pub const PLAN_CHECKINS: &str = "plan.checkins";

pub struct PlanCheckins(pub Arc<dyn CheckinsReads>);

pub trait CheckinsReads: Send + Sync + 'static {
    /// A token is saved (the module is on and connected).
    fn connected(&self) -> bool;
    /// `GET path?params`, for a path under `/check-ins/`; anything else is refused as `http`.
    fn get(&self, path: String, params: Vec<(String, String)>) -> BoxFuture<'_, Result<Value, Failure>>;
}

/// `Arc<ProMessages>` provided as `propresenter.messages` while ProPresenter is on: the calls that read a message, write its text tokens and trigger or clear
/// it (`propresenter.follower` and `propresenter.api` in Python). A path is ProPresenter's (`/v1/message/<name>`).
pub const PRO_MESSAGES: &str = "propresenter.messages";

pub struct ProMessages(pub Arc<dyn MessageCalls>);

pub trait MessageCalls: Send + Sync + 'static {
    /// ProPresenter's address is saved.
    fn configured(&self) -> bool;
    fn read(&self, path: String) -> BoxFuture<'_, Result<Value, Failure>>;
    fn put(&self, path: String, body: Value) -> BoxFuture<'_, Result<Value, Failure>>;
    fn post(&self, path: String, body: Option<Value>) -> BoxFuture<'_, Result<Value, Failure>>;
    /// A GET that acts (`/v1/message/<name>/clear`).
    fn action(&self, path: String) -> BoxFuture<'_, Result<Value, Failure>>;
}

// ------------------------------------------------------------------------------------------------------------ Sound readings (#675, #684)
/// `Arc<MeteringCap>`: core's metering seam (`app/metering.py`): a module that reads a measurement from another product registers a source, publishes
/// readings as they arrive, and withdraws it when it is switched off. Boards and the status feed carry them next to Relay's own meters. Provided by the
/// server while it runs the audio bus, which holds the meters; without it a module that asks gets `None` and publishes nothing.
pub const METERING: &str = "core.metering";

pub struct MeteringCap(pub Arc<dyn MeterSources>);

pub trait MeterSources: Send + Sync + 'static {
    /// Offer a source of readings under `id`, labelled `label` (cut to 40 characters). At most eight sources; one past that is not added.
    fn register(&self, id: &str, label: &str);
    fn unregister(&self, id: &str);
    /// The newest reading of a registered source: levels in dB SPL (`a_fast`, `a_slow`, `c_fast`, `c_slow`, `leq_a`), optionally 31 `bands` and its own
    /// `warn_db` / `limit_db`. An unknown id, a junk number and a `bands` list that is not 31 numbers are dropped.
    fn publish(&self, id: &str, reading: &Value);
}

// ------------------------------------------------------------------------------------------------------------ Transcription (#680)
/// `Arc<TranscriptionCap>`: core's transcription seam (`app/transcribe.py` and the audio bus), for a module that transcribes a bus lane on a session of its own
/// (Talkback). The server provides it while it runs the captions (which need the audio bus); without it a module that asks gets `None`.
/// What a session hears is told to the callbacks only: it never reaches the caption feeds.
pub const TRANSCRIPTION: &str = "core.transcription";

pub struct TranscriptionCap(pub Arc<dyn Transcription>);

/// Text a session hands back: a partial that is still being said, or a line that is done.
pub type OnText = Arc<dyn Fn(&str) + Send + Sync>;

/// Who spoke when, as a backend that tells voices apart (Scribe v3 Live with `diarize=true`) reports it: one turn of one speaker.
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    /// The speaker's id, steady for the whole session (`speaker_0`, `speaker_1`, ...). Never empty.
    pub speaker: String,
    /// How sure the backend is, 0 to 1.
    pub confidence: f64,
    /// When the turn began and ended, in seconds since the Unix epoch, so it can be matched to a line by the time the line was said.
    pub start: f64,
    pub end: f64,
}

/// Told each [`Turn`] as it ends. A backend that cannot tell voices apart never calls it.
pub type OnTurn = Arc<dyn Fn(Turn) + Send + Sync>;

/// Told `(from, into)` when a backend decides that two speakers it reported turns for are one. `from` is not reported again.
pub type OnMerge = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// The rate of the audio a session's [`OnAudio`] is given.
pub const AUDIO_RATE: u32 = 24_000;

/// Told each chunk of what the session hears, as it hears it: mono 16-bit samples at [`AUDIO_RATE`], and when the first of them was heard (seconds since the Unix
/// epoch, on the same clock as [`Turn`]). Chunks of silence the tap gated out are not told, so a gap in the times is quiet. For a module that works out who
/// is speaking (#96); it must keep nothing it was not asked to and never send the audio anywhere.
pub type OnAudio = Arc<dyn Fn(&[i16], f64) + Send + Sync>;

/// What a session is asked to listen to and where its text goes.
pub struct SessionRequest {
    /// The session's name in the logs.
    pub name: String,
    /// The bus lane, 1 to 32.
    pub lane: usize,
    /// The backend, or `""` for the one the captions use.
    pub backend: String,
    /// The source language, or `""` for the captions'.
    pub language: String,
    pub on_delta: OnText,
    pub on_final: OnText,
    /// Where each speaker turn goes, or `None` for a caller that does not label speakers.
    pub on_turn: Option<OnTurn>,
    /// Where the backend's own speaker merges go, or `None`.
    pub on_merge: Option<OnMerge>,
    /// Where the audio the session hears goes, or `None` for a caller that does not need it (only a module that matches voices does). The session opens no
    /// second tap for it: it is the same audio the transcription gets.
    pub on_audio: Option<OnAudio>,
}

/// A start that cannot go ahead: `key` names the fixed sentence (`rehearsal`, `no_key`, `no_vercel_key`, `no_openrouter_key`, `no_elevenlabs_key`, `no_backend_key`, `capture`), `message` is what to
/// show an operator (for `capture`, the device's own sentence).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRefused {
    pub key: &'static str,
    pub message: String,
}

pub trait Transcription: Send + Sync + 'static {
    /// Rehearsal mode (`RELAY_DEMO=1`): nothing billed may be opened.
    fn demo(&self) -> bool;
    /// What a page that picks a lane, backend and language lists: `{"lanes": [{"lane", "name"}], "max_lane", "bus_running", "backends": [{"id", "label",
    /// "available"}], "main_backend", "source_language"}`.
    fn environment(&self) -> Value;
    /// What the caption feed's own sessions have streamed: `{"running", "audio_s", "cost_usd"}`.
    fn main_billed(&self) -> Value;
    /// What a lane tap reports before one is opened: the keys of `Session::audio`, all at rest.
    fn idle_audio(&self) -> Value;
    /// How many sessions a module may have open at once (#842): each is a billed stream of audio, so the module refuses a start past this and shows the number
    /// before an operator adds one. The captions' own sessions are not counted.
    fn max_sessions(&self) -> usize {
        4
    }
    /// What a session would run on, `{"label", "warning", "price_per_hour"}` (`warning` is `null` when it is the backend that was chosen; `price_per_hour` is
    /// `null` when the backend has no price), or why it could not: no key saved.
    fn plan(&self, backend: &str, language: &str) -> Result<Value, SessionRefused>;
    /// Open the lane, connect a session and start it, or say why not. A session opens its own tap on the lane, so the captions' capture is untouched.
    fn open(&self, request: SessionRequest) -> BoxFuture<'_, Result<Arc<dyn Session>, SessionRefused>>;
    /// Like [`open`](Self::open), but the session hears only what the caller hands the [`Feed`]: a panel's voice (#827).
    /// `lane` and `on_audio` are ignored, and no audio bus is needed.
    fn open_fed(&self, request: SessionRequest) -> BoxFuture<'_, Result<Fed, SessionRefused>> {
        drop(request);
        Box::pin(async { Err(SessionRefused { key: "capture", message: String::new() }) })
    }
}

/// Where the audio of a fed session goes: mono 16-bit little-endian samples at [`AUDIO_RATE`]. It never blocks; a
/// session that cannot keep up loses its oldest audio.
pub type Feed = Box<dyn Fn(&[u8]) + Send + Sync>;

/// A session and where its audio goes.
pub type Fed = (Arc<dyn Session>, Feed);

/// One live transcription session and the lane tap that feeds it.
pub trait Session: Send + Sync + 'static {
    /// The session's health (`state`, `error`, `reconnects`, `audio_s`, `cost_usd`, ...), as the captions' sessions report it.
    fn health(&self) -> Value;
    /// The state (`connecting`, `connected`, `reconnecting`, `error`, `idle`) and the error sentence, if any.
    fn state(&self) -> (&'static str, Option<String>);
    /// The lane tap's meter and speech indicator.
    fn audio(&self) -> Value;
    /// `{"id", "label", "warning", "price_per_hour"}`: what it runs on, and why that is not what was chosen.
    fn backend(&self) -> Value;
    /// The language it listens for.
    fn language(&self) -> String;
    /// Close the session and the tap.
    fn stop(&self) -> BoxFuture<'_, ()>;
}

/// `Arc<TalkbackLines>` provided as `talkback.lines` while Talkback is on: its newest lines and a way to hear each new one (`modules.using("talkback.lines")`).
/// Talkback can run several lanes (#842): every line and event says which one it came from (`lane_id`, `lane_name`), and ids (`seq`) count within a lane.
pub const TALKBACK_LINES: &str = "talkback.lines";

pub type Ear = Box<dyn Fn(&Value) + Send + Sync>;

pub type LanesOf = Box<dyn Fn(i64) -> crate::future::BoxFuture<'static, Vec<Value>> + Send + Sync>;
pub type FollowLane = Box<dyn Fn(i64, String, axum::http::HeaderMap) -> crate::future::BoxFuture<'static, axum::response::Response> + Send + Sync>;

pub struct TalkbackLines {
    /// The lanes this account may read, `{"id", "name"}` each: none unless it may read Talkback and was put on one. Whoever shows a person the text asks this
    /// and `follow`; `recent` and `subscribe` carry every lane and are for Relay's own use (#716).
    pub lanes_of: LanesOf,
    /// One of those lanes for this account, as the response to answer with: Server-Sent Events, the lines so far (only the missed ones when the request headers
    /// carry `Last-Event-ID`) and then live, ending when the account may no longer read. Any other lane is a 404.
    pub follow: FollowLane,
    /// The newest `limit` lines of all lanes together, `{"seq", "ts", "text", "lane_id", "lane_name"}` each, oldest first by time.
    pub recent: Box<dyn Fn(usize) -> Vec<Value> + Send + Sync>,
    /// Call `ear` with each event: `{"type": "delta", "text", "lane_id", "lane_name"}` while a line is open, `{"type": "line", "seq", "ts", "text", "lane_id",
    /// "lane_name", "from", "speaker", "name", "confidence"}` when it is done (`speaker`, `name` and `confidence` are `null` until a turn says who spoke; #95),
    /// `{"type": "label", "id", "seq", "speaker", "name", "confidence", "lane_id", "lane_name"}` when a turn later labels a line already told, and `{"type":
    /// "speakers", "speakers": [{"id", "name"}], "merged"?: {"from", "into"}, "lane_id", "lane_name"}` when a speaker first speaks, is renamed or is merged.
    /// A listener that does not know a `type` ignores it. Returns the way out.
    pub subscribe: Box<dyn Fn(Ear) -> Box<dyn FnOnce() + Send> + Send + Sync>,
}

/// Host event (#840): a keyword alert the operator shares was heard on a Talkback lane. The argument is the JSON of one hit: `{"alert_id", "alert",
/// "lane_id", "lane", "matched", "line", "speaker", "at"}` (`speaker` is the name or id of who spoke, `null` when not known; `at` is seconds since the Unix
/// epoch; `line` is at most 500 characters and `matched` 120). It is private crew talk: a listener sends it nowhere public and only where the operator said.
/// It is announced on a transcription thread, so a listener queues and returns.
pub const TALKBACK_HIT: &str = "talkback.hit";

/// `Arc<TalkbackHits>` provided as `talkback.hits` while Talkback is on: the shared keyword hits, each as [`TALKBACK_HIT`] carries it.
pub const TALKBACK_HITS: &str = "talkback.hits";

pub struct TalkbackHits {
    /// The newest `limit` shared hits of all lanes, oldest first.
    pub recent: Box<dyn Fn(usize) -> Vec<Value> + Send + Sync>,
    /// Call `ear` with each shared hit from now on. Returns the way out.
    pub subscribe: Box<dyn Fn(Ear) -> Box<dyn FnOnce() + Send> + Send + Sync>,
    /// The loop guard: whoever puts words of Relay's own onto a Talkback mic or chat (speech, a posted message) says them here first, and an alert
    /// whose phrase is among them does not fire for a short while.
    pub own_words: Box<dyn Fn(&str) + Send + Sync>,
}

// ------------------------------------------------------------------------------------------------------------ Cues (#883)
/// Host event: one of a module's cues happened (a phrase was heard, say). The argument is the JSON `{"id", "name", "where", "at"}`: `id` is one a [`Cues`]
/// offers, `where` says where it happened and `at` is seconds since the Unix epoch. No words that were said are in it. A listener acts only on an `id` the
/// operator picked, and queues and returns: it may be announced on a transcription thread.
pub const CUE_HEARD: &str = "cue.heard";

/// `Arc<Cues>` provided as `cues.<module id>` while the module is on: what the operator can pick, `{"id", "name"}` each, `id` starting `<module id>:`.
pub const CUES: &str = "cues.";

pub struct Cues(pub Box<dyn Fn() -> Vec<Value> + Send + Sync>);

impl Cues {
    /// Every cue that can be picked now, in the order of the modules that offer them.
    pub fn all(host: &crate::Host) -> Vec<Value> {
        let mut offers = host.using_all::<Self>(CUES);
        offers.sort_by(|a, b| a.0.cmp(&b.0));
        offers.into_iter().flat_map(|(_, c)| (c.0)()).collect()
    }
}

// ------------------------------------------------------------------------------------------------------------ Audio Mixers (#676)
/// `Arc<GearFeed>` provided as `gear.audio_mixers` while the Audio Mixers module is on: its desks for the network map and each connected desk's inputs
/// (audio sources) and mixes (audio destinations) as core channels on the desk's own gear (`{"devices": [...], "channels": [{"key": "mixer:<desk id>",
/// "name", "kind", "model", "device"?, "within": "<desk id>:", "items": [...]}]}`).
pub const GEAR_AUDIO_MIXERS: &str = "gear.audio_mixers";

/// `Arc<NoSoundSteps>` provided as `nosound.audio_mixers`: the sound desk step of the "No sound?" walk (is the desk channel that feeds Relay muted).
pub const NOSOUND_AUDIO_MIXERS: &str = "nosound.audio_mixers";

/// `Arc<GearRename>` provided as `gear.rename.<module id>` while a module that holds gear with channels it can name is on: the Network page's rename of a
/// channel goes to the gear itself (`can_rename` and `rename` of Python's `gear.<module>`).
pub const GEAR_RENAME_PREFIX: &str = "gear.rename.";

/// Send a new name to the gear: `Ok`, or a fixed sentence for the page.
pub type RenameFn = dyn Fn(&str, &str) -> Result<(), String> + Send + Sync;

pub struct GearRename {
    /// Whether a channel key (`<desk id>:<strip>`) can be renamed now: the gear is reachable and its protocol takes names.
    pub can: Box<dyn Fn(&str) -> bool + Send + Sync>,
    pub rename: Box<RenameFn>,
}

/// `Arc<PatchList>` provided as `patch.<module id>`: the I/O patches a module read from an exported show, for the signal map (`patch_list` in Python).
/// Each is `{"desk", "name", "model", "family", "firmware", "file", "read_at", "verified", "inputs", "outputs"}`.
pub const PATCH_PREFIX: &str = "patch.";

pub struct PatchList(pub Box<dyn Fn() -> Vec<Value> + Send + Sync>);

/// The capability that says where an AI task's requests go: [`AiRoutes`], from the server.
pub const AI_ROUTE: &str = "ai.route";

/// Where one AI task's chat requests go now.
#[derive(Clone, PartialEq, Eq)]
pub struct AiRoute {
    /// The chat-completions address.
    pub url: String,
    /// The provider's key; empty when none is saved.
    pub key: String,
    pub model: String,
    /// `vercel`, `openrouter` or `openai`.
    pub provider: String,
    /// Why this is not what the operator chose.
    pub warning: Option<String>,
}

/// The route for a task id of the AI models page, `None` for one it does not list.
pub struct AiRoutes(pub Box<AiRouteFn>);
/// What [`AiRoutes`] asks.
pub type AiRouteFn = dyn Fn(&str) -> Option<AiRoute> + Send + Sync;

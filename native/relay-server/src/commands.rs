//! The server's side of the command registry (#324, `relay_core::commands`): core's own commands, sending a command's request to this
//! server's own routes as the person it runs for, and the list an AI layer or a page reads.

use std::sync::{Arc, OnceLock};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use relay_captions::aimodels;
use relay_core::access::Caller;
use relay_core::caps::{AiRoute, AiRoutes, AI_ROUTE};
use relay_core::commands::{self, Arg, Command, Dispatch, Rehearsal, Risk, Sent};
use relay_core::future::BoxFuture;
use relay_core::Host;
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::accounts::{Accounts, Shared};
use crate::captions::Ext;

const ANSWER_MAX: usize = 1 << 20;

/// Give commands a way to make their requests. The router is set once it is built, which is after the parts it is made of.
pub fn provide_dispatch(host: &Host, accounts: Shared) -> Arc<OnceLock<Router>> {
    let router: Arc<OnceLock<Router>> = Arc::default();
    let here = Arc::clone(&router);
    host.provide("core", commands::DISPATCH, Arc::new(Dispatch(Box::new(move |sent: Sent, who: Caller| -> BoxFuture<'static, (u16, Value)> {
        let (router, accounts) = (here.get().cloned(), Arc::clone(&accounts));
        Box::pin(async move {
            let Some(router) = router else { return (503, json!({"detail": "Relay is still starting."})) };
            send(router, &accounts, sent, who).await
        })
    }))));
    router
}

/// What Command Center (#494) asks the server: where the chat model is, from the AI models page, and whether this is a rehearsal
/// (the automation page's switch, or `RELAY_DEMO=1`).
pub fn provide_ai(host: &Host, settings: Arc<relay_config::Settings>, demo: bool) {
    let store = Arc::clone(&settings);
    let routes = AiRoutes(Box::new(move |task| {
        let config = store.get().ok()?;
        let route = aimodels::resolve(&config, task)?;
        Some(AiRoute { url: route.url.to_owned(), key: route.key, model: route.model, provider: route.provider.to_owned(), warning: route.warning })
    }));
    host.provide("core", AI_ROUTE, Arc::new(routes));
    let rehearsal = Rehearsal(Box::new(move || demo || settings.get().is_ok_and(|c| c["automation"]["rehearsal"] == true)));
    host.provide("core", commands::REHEARSAL, Arc::new(rehearsal));
}

async fn send(router: Router, accounts: &Accounts, sent: Sent, who: Caller) -> (u16, Value) {
    let pass = accounts.lend(who);
    let body = if sent.body.is_null() { Body::empty() } else { Body::from(sent.body.to_string()) };
    let Ok(request) = axum::http::Request::builder()
        .method(sent.method)
        .uri(sent.path.as_str())
        .header(AUTHORIZATION, format!("Bearer {}", pass.credential()))
        .header(CONTENT_TYPE, "application/json")
        .body(body)
    else {
        return (400, json!({"detail": "That request is not valid."}));
    };
    let Ok(response) = router.oneshot(request).await;
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), ANSWER_MAX).await.unwrap_or_default();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

// ------------------------------------------------------------------------------------------------------------------- the list

#[derive(Clone)]
struct Ctx {
    host: Host,
    accounts: Shared,
}

pub fn routes(host: Host, accounts: Shared) -> Router {
    Router::new().route("/api/admin/commands", get(list)).with_state(Ctx { host, accounts })
}

/// Every command offered now, with whether the person asking may run it.
async fn list(State(c): State<Ctx>, conn: Ext, req: Request) -> Response {
    let who = match c.accounts.caller(req.headers(), conn.map(|x| x.0), Some("admin.open")).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let all: Vec<Value> = commands::all(&c.host)
        .into_iter()
        .map(|(id, command)| {
            let mut v = command.describe(&id);
            let somewhere = || who.user.added_in_buildings().values().any(|held| held.contains(command.permission));
            v["allowed"] = json!(command.risk != Risk::Blocked && (who.user.can(command.permission) || somewhere()));
            v
        })
        .collect();
    Json(json!({"commands": all})).into_response()
}

// ------------------------------------------------------------------------------------------------------------- core's commands

/// Where the command `id` reads how things stand once it has changed something (#494).
pub(crate) fn after(id: &str) -> Option<&'static str> {
    Some(match id.split('.').next()? {
        "captions" => "/api/admin/status",
        "alerts" => "/api/admin/alerts",
        "panels" => "/api/admin/panels",
        "routes" => "/api/admin/routes",
        "boards" => "/api/admin/boards",
        "screens" => "/api/admin/screens",
        "schedules" => "/api/admin/schedules",
        _ => return None,
    })
}

fn core(host: &Host, id: &str, command: Command) {
    let command = match after(id) {
        Some(path) => command.reads(path),
        None => command,
    };
    commands::offer(host, "core", id, command);
}

/// Captions: its language, what is translated and how captions look. Start and Stop come with the engine (`tagacts`).
pub fn offer_captions(host: &Host) {
    use Risk::Confirm;
    let config = "/api/admin/config";
    core(host, "captions.status", Command::get("Caption status", "Whether captions are running, the sound level, and any caption or stream error.", "session.view", "/api/admin/status"));
    core(host, "captions.no_sound", Command::get("Why is there no sound", "Walk the reasons no sound may be reaching Relay.", "session.view", "/api/admin/nosound"));
    core(host, "captions.target", Command::post("Turn a translation language on or off", "Turn translation into one language on or off.", "targets.manage", Confirm, "/api/admin/target/{target}")
        .arg(Arg::text("target", "Language name, like SPANISH").choices(Box::new(|| relay_core::languages::TARGETS.iter().map(|t| (t.name.to_owned(), t.label.to_owned())).collect())))
        .arg(Arg::boolean("enabled", "Whether to translate into it")));
    core(host, "captions.source_language", Command::post("Set the spoken language", "Set the language being spoken into the microphone; captions restart.", "audio.manage", Confirm, config)
        .arg(Arg::one_of("source_language", "Language name, like ENGLISH", &relay_core::languages::SOURCES)));
    core(host, "captions.translation", Command::post("Turn caption translation on or off", "Turn the translated caption stream on or off.", "settings.manage", Confirm, config)
        .arg(Arg::boolean("stream_captions", "Whether captions are streamed")));
    core(host, "captions.font_size", Command::post("Set the caption text size", "Set the default caption text size on screens.", "settings.manage", Confirm, config)
        .arg(Arg::integer("default_font_px", "Text size in pixels", 16, 160)));
    core(host, "captions.history_lines", Command::post("Set how many caption lines stay", "Set how many finished caption lines a late viewer sees.", "settings.manage", Risk::Safe, config)
        .arg(Arg::integer("history_lines", "Number of lines", 1, 500)));
    core(host, "captions.speaking_indicator", Command::post("Set the speaking indicator", "Show or hide the sign that someone is speaking.", "settings.manage", Risk::Safe, config)
        .arg(Arg::boolean("speaking_indicator_vad", "Whether it is shown")));
    offer_schedules(host);
}

/// Panels and alerts.
pub fn offer_show(host: &Host) {
    use Risk::Confirm;
    core(host, "alerts.list", Command::get("Alert buttons", "The alert buttons and which alerts are showing.", "alerts.view", "/api/admin/alerts"));
    core(host, "alerts.history", Command::get("Alert history", "Who sent which alerts, and when.", "alerts.history", "/api/admin/alerts/history"));
    core(host, "panels.list", Command::get("Caption panels", "Every caption panel, whether it is online and what it shows.", "panels.view", "/api/admin/panels"));
    core(host, "alerts.cancel", Command::post("Cancel an alert", "Stop an alert that is showing.", "alerts.send", Risk::Safe, "/api/alerts/{button}/cancel")
        .arg(Arg::text("button", "Alert button id")));
    core(host, "alerts.send_text", Command::post("Send a stage message", "Show a typed message on stage screens and panels.", "alerts.send", Confirm, "/api/alerts/messages/send")
        .with("from", "Automation").arg(Arg::text("text", "The message")));
    core(host, "alerts.clear_messages", Command::post("Clear stage messages", "Take every stage message off the screens.", "alerts.send", Confirm, "/api/alerts/messages/clear"));
    core(host, "panels.reboot", Command::post("Restart a caption panel", "Restart one caption panel; it is blank while it starts.", "panels.manage", Confirm, "/api/admin/panels/{panel}/reboot")
        .arg(Arg::text("panel", "Panel id")));
}

/// Core's channel routes, when this server runs the audio bus.
pub fn offer_routes(host: &Host) {
    core(host, "routes.list", Command::get("Audio and video routes", "What is routed to what on Relay's channels, and the saved presets.", "network.view", "/api/admin/routes"));
    core(
        host,
        "network.trace",
        Command::get("Trace a signal path", "What feeds a point and what it feeds, such as a Videohub output. Without `from`, lists the points to pick from.", "network.view", "/api/admin/network/trace")
            .arg(Arg::text("from", "The point's id, from the list this returns without it").optional()),
    );
    core(host, "routes.take_preset", Command::post("Take a route preset", "Make every audio and video route saved in a preset.", "network.manage", Risk::Confirm, "/api/admin/routes/salvos/{preset}/take")
        .arg(Arg::integer("preset", "Route preset number", 0, i64::MAX)));
}

/// Boards, screens and places, which come with the captions engine and the panels.
pub fn offer_screens(host: &Host) {
    use Risk::{Confirm, Safe};
    core(host, "boards.list", Command::get("Boards", "The boards, their pages and the screens showing them.", "boards.view", "/api/admin/boards"));
    core(host, "screens.list", Command::get("Screens and places", "Every screen and place, and what each shows.", "screens.view", "/api/admin/screens"));
    core(host, "boards.page", Command::post("Show a board page", "Show one page of a board on the screens that show it; an empty page goes back to automatic.", "boards.manage", Confirm, "/api/admin/boards/{board}/page")
        .arg(Arg::text("board", "Board id")).arg(Arg::text("page", "Page id").optional()));
    core(host, "boards.reload", Command::post("Reload a board's screens", "Make every screen showing a board load it again.", "boards.manage", Confirm, "/api/admin/boards/{board}/reload")
        .arg(Arg::text("board", "Board id")));
    core(host, "screens.flash", Command::post("Flash a screen", "Flash one screen so someone can find it.", "screens.manage", Safe, "/api/admin/screens/{screen}/flash")
        .arg(Arg::integer("screen", "Screen number", 0, i64::MAX)));
    core(host, "screens.flash_place", Command::post("Flash a place's screens", "Flash every screen in one place.", "screens.manage", Safe, "/api/admin/places/{place}/flash")
        .arg(Arg::integer("place", "Place number", 0, i64::MAX)));
}

/// Named schedules, which come with the captions engine that keeps them.
fn offer_schedules(host: &Host) {
    core(host, "schedules.list", Command::get("Schedules", "The named schedules and whether each is on.", "schedules.view", "/api/admin/schedules"));
    core(host, "schedules.enable", Command::put("Turn a schedule on or off", "Turn one named schedule on or off.", "schedules.manage", Risk::Confirm, "/api/admin/schedules/{schedule}/enabled")
        .arg(Arg::text("schedule", "Schedule id").choices(commands::saved(host, "schedules", "")))
        .arg(Arg::boolean("enabled", "Whether it runs")));
}

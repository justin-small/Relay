//! What ProPresenter's slide-note tags do in Relay, for the parts of Relay the server owns (`app/modules/propresenter/tagactions.py`): start and stop
//! captioning, switch panels to the lyrics and back, change the panels' language and raise an alert. Offered as `tag.action.<name>` (core's own) while the
//! server holds these parts; the ProPresenter module finds them when a tag fires. They are Relay's own doing, so ProPresenter's view-only mode (which is about
//! writes to ProPresenter) does not stop them, and none of them calls ProPresenter. The same actions are commands (#324), which automation rules run.

use std::sync::Arc;

use relay_core::caps::{AlertButtonsCap, TagAction, ALERT_BUTTONS, TAG_ACTION};
use relay_core::commands::{self, Arg, Command, Risk};
use relay_core::Host;

use crate::campus::Campus;
use crate::show::Api;

fn offer(host: &Host, name: &str, action: Box<relay_core::caps::TagActionFn>) {
    host.provide("core", &format!("{TAG_ACTION}{name}"), Arc::new(TagAction(action)));
}

/// Offer the tag action `tag` as the command `id` too, taking `arg` as its value.
fn also(host: &Host, tag: &str, id: &str, label: &'static str, about: &'static str, permission: &'static str, arg: Option<Arg>) {
    let Some(tag) = host.using::<TagAction>(&format!("{TAG_ACTION}{tag}")) else { return };
    let mut command = Command::call(label, about, permission, Risk::Confirm, Box::new(move |value| (tag.0)(value)));
    command.args.extend(arg);
    let command = match crate::commands::after(id) {
        Some(path) => command.reads(path),
        None => command,
    };
    commands::offer(host, "core", id, command);
}

/// The alert commands. A rule's alert is signed "Automation", not as a slide tag's is.
fn offer_alerts(host: &Host, show: &Api) {
    let (names, alerts) = (Arc::clone(&show.alerts), Arc::clone(&show.alerts));
    let buttons = Box::new(move || names.state()["buttons"].as_array().into_iter().flatten().filter_map(|b| b["name"].as_str().map(|n| (n.to_owned(), n.to_owned()))).collect());
    let raise = Command::call("Raise an alert", "Raise one of the saved alert buttons on panels and screens.", "alerts.send", Risk::Confirm, Box::new(move |value| {
        let alerts = Arc::clone(&alerts);
        Box::pin(async move { alerts.raise_named(value.as_deref().unwrap_or(""), "Automation").map_err(|r| r.detail.clone().unwrap_or_else(|| r.sentence().to_owned())) })
    }));
    commands::offer(host, "core", "alerts.raise", raise.arg(Arg::text("button", "Alert button").choices(buttons)).reads("/api/admin/alerts"));
    let (list, send) = (host.clone(), host.clone());
    let saved = Box::new(move || list.using::<AlertButtonsCap>(ALERT_BUTTONS).map_or_else(Vec::new, |c| c.0.messages().into_iter().map(|(_, name)| (name.clone(), name)).collect()));
    let message = Command::call("Show a saved stage message", "Show one of the saved stage messages on stage screens and panels.", "alerts.send", Risk::Confirm, Box::new(move |value| {
        let host = send.clone();
        Box::pin(async move {
            let want = value.unwrap_or_default();
            let cap = host.using::<AlertButtonsCap>(ALERT_BUTTONS).ok_or("Alerts are not available.")?;
            let found = cap.0.messages().into_iter().find(|(_, name)| relay_core::text::same_name(name, &want));
            match found {
                Some((id, name)) if cap.0.show_message(&id, "Automation") => Ok(format!("Showed the message {name}.")),
                _ => Err(format!("There is no saved message called {want}.")),
            }
        })
    }));
    commands::offer(host, "core", "alerts.message", message.arg(Arg::text("message", "Saved message").choices(saved)).reads("/api/admin/alerts"));
}

/// A change to the panels writes config.json, so it runs off the async threads.
async fn off_worker(change: impl FnOnce() -> Result<String, String> + Send + 'static) -> Result<String, String> {
    tokio::task::spawn_blocking(change).await.unwrap_or_else(|_| Err("The panels could not be changed.".to_owned()))
}

/// Panels and alerts, when this server serves them.
pub fn provide_show(host: &Host, show: &Api) {
    let panels = Arc::clone(&show.panels);
    offer(host, "lyrics", Box::new(move |_| {
        let panels = Arc::clone(&panels);
        Box::pin(async move { off_worker(move || panels.show_lyrics()).await })
    }));
    let panels = Arc::clone(&show.panels);
    offer(host, "captions", Box::new(move |_| {
        let panels = Arc::clone(&panels);
        Box::pin(async move { off_worker(move || Ok(panels.show_captions())).await })
    }));
    let panels = Arc::clone(&show.panels);
    offer(host, "lang", Box::new(move |value| {
        let panels = Arc::clone(&panels);
        Box::pin(async move { off_worker(move || panels.show_language(value.as_deref().unwrap_or(""))).await })
    }));
    let alerts = Arc::clone(&show.alerts);
    offer(host, "alert", Box::new(move |value| {
        let alerts = Arc::clone(&alerts);
        Box::pin(async move { alerts.raise_named(value.as_deref().unwrap_or(""), "ProPresenter").map_err(|r| r.detail.clone().unwrap_or_else(|| r.sentence().to_owned())) })
    }));
    also(host, "lyrics", "panels.lyrics", "Show lyrics on the panels", "Switch the caption panels to song lyrics.", "panels.manage", None);
    also(host, "captions", "panels.captions", "Show captions on the panels", "Switch the caption panels back to captions.", "panels.manage", None);
    also(host, "lang", "panels.language", "Change the panels' language", "Change the language the caption panels show.", "panels.manage", Some(Arg::text("language", "Language")));
    offer_alerts(host, show);
}

/// The captions engines, when this server runs them. Pressing Start or Stop by tag is the operator's own doing, so the scheduler is
/// told as it is when the button is pressed. A rule or a tag may name a building; without one it is the first (#1025).
pub fn provide_capture(host: &Host, campus: &Arc<Campus>) {
    let rooms = Arc::clone(campus);
    offer(host, "capture-start", Box::new(move |building| {
        let (rooms, building) = (Arc::clone(&rooms), building.unwrap_or_default());
        Box::pin(async move {
            let Some(site) = rooms.find(&building).await else { return Err("That building is not one of this church's.".to_owned()) };
            if site.captions.running() {
                return Ok("The stream was already running.".to_owned());
            }
            site.scheduler.manual_start();
            site.captions.start().await.map(|_| "The stream started.".to_owned()).map_err(|e| format!("The stream did not start: {}", e.message))
        })
    }));
    let rooms = Arc::clone(campus);
    offer(host, "capture-stop", Box::new(move |building| {
        let (rooms, building) = (Arc::clone(&rooms), building.unwrap_or_default());
        Box::pin(async move {
            let Some(site) = rooms.find(&building).await else { return Err("That building is not one of this church's.".to_owned()) };
            if !site.captions.running() {
                return Ok("The stream was already stopped.".to_owned());
            }
            site.scheduler.manual_stop();
            site.captions.stop().await;
            Ok("The stream stopped.".to_owned())
        })
    }));
    let building = || {
        let rooms = Arc::clone(campus);
        Some(Arg::text("building", "The building; without one, the first").optional().choices(Box::new(move || {
            rooms.all().into_iter().filter(|s| !s.building.is_empty()).map(|s| (s.building.clone(), s.name.clone())).collect()
        })))
    };
    also(host, "capture-start", "captions.start", "Start captions", "Start the captioning engine.", "session.control", building());
    also(host, "capture-stop", "captions.stop", "Stop captions", "Stop the captioning engine.", "session.control", building());
}

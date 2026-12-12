//! What ProPresenter's slide-note tags do in Relay, for the parts of Relay the server owns (`app/modules/propresenter/tagactions.py`): start and stop
//! captioning, switch panels to the lyrics and back, change the panels' language and raise an alert. Offered as `tag.action.<name>` (core's own) while the
//! server holds these parts; the ProPresenter module finds them when a tag fires. They are Relay's own doing, so ProPresenter's view-only mode (which is about
//! writes to ProPresenter) does not stop them, and none of them calls ProPresenter.

use std::sync::Arc;

use relay_captions::engine::Captions;
use relay_core::automation::{self, Action, ChoicesFn};
use relay_core::caps::{AlertButtonsCap, TagAction, ALERT_BUTTONS, TAG_ACTION};
use relay_core::Host;

use crate::scheduler::Scheduler;
use crate::show::Api;

fn offer(host: &Host, name: &str, action: Box<relay_core::caps::TagActionFn>) {
    host.provide("core", &format!("{TAG_ACTION}{name}"), Arc::new(TagAction(action)));
}

/// Offer the tag action `tag` to automation rules (#933) as `id` too.
fn also(host: &Host, tag: &str, id: &str, label: &'static str, permission: &'static str, takes: &'static str, choices: Box<ChoicesFn>) {
    let Some(tag) = host.using::<TagAction>(&format!("{TAG_ACTION}{tag}")) else { return };
    automation::offer_action(host, "core", id, Action { label, permission, takes, choices, run: Box::new(move |value| (tag.0)(value)) });
}

/// The alert actions of automation rules. A rule's alert is signed "Automation", not as a slide tag's is.
fn offer_alerts(host: &Host, show: &Api) {
    let (names, alerts) = (Arc::clone(&show.alerts), Arc::clone(&show.alerts));
    automation::offer_action(host, "core", "alerts.raise", Action {
        label: "Raise an alert",
        permission: "alerts.send",
        takes: "Alert button",
        choices: Box::new(move || names.state()["buttons"].as_array().into_iter().flatten().filter_map(|b| b["name"].as_str().map(str::to_owned)).collect()),
        run: Box::new(move |value| {
            let alerts = Arc::clone(&alerts);
            Box::pin(async move { alerts.raise_named(value.as_deref().unwrap_or(""), "Automation").map_err(|r| r.detail.clone().unwrap_or_else(|| r.sentence().to_owned())) })
        }),
    });
    let (list, send) = (host.clone(), host.clone());
    automation::offer_action(host, "core", "alerts.message", Action {
        label: "Show a saved stage message",
        permission: "alerts.send",
        takes: "Saved message",
        choices: Box::new(move || list.using::<AlertButtonsCap>(ALERT_BUTTONS).map_or_else(Vec::new, |c| c.0.messages().into_iter().map(|(_, name)| name).collect())),
        run: Box::new(move |value| {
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
        }),
    });
}

/// Panels and alerts, when this server serves them.
pub fn provide_show(host: &Host, show: &Api) {
    let panels = Arc::clone(&show.panels);
    offer(host, "lyrics", Box::new(move |_| {
        let panels = Arc::clone(&panels);
        Box::pin(async move { panels.show_lyrics() })
    }));
    let panels = Arc::clone(&show.panels);
    offer(host, "captions", Box::new(move |_| {
        let panels = Arc::clone(&panels);
        Box::pin(async move { Ok(panels.show_captions()) })
    }));
    let panels = Arc::clone(&show.panels);
    offer(host, "lang", Box::new(move |value| {
        let panels = Arc::clone(&panels);
        Box::pin(async move { panels.show_language(value.as_deref().unwrap_or("")) })
    }));
    let alerts = Arc::clone(&show.alerts);
    offer(host, "alert", Box::new(move |value| {
        let alerts = Arc::clone(&alerts);
        Box::pin(async move { alerts.raise_named(value.as_deref().unwrap_or(""), "ProPresenter").map_err(|r| r.detail.clone().unwrap_or_else(|| r.sentence().to_owned())) })
    }));
    also(host, "lyrics", "panels.lyrics", "Show lyrics on the panels", "panels.manage", "", Box::new(Vec::new));
    also(host, "captions", "panels.captions", "Show captions on the panels", "panels.manage", "", Box::new(Vec::new));
    also(host, "lang", "panels.language", "Change the panels' language", "panels.manage", "Language", Box::new(Vec::new));
    offer_alerts(host, show);
}

/// The captions engine, when this server runs it. Pressing Start or Stop by tag is the operator's own doing, so the scheduler is told
/// as it is when the button is pressed.
pub fn provide_capture(host: &Host, captions: &Arc<Captions>, scheduler: &Arc<Scheduler>) {
    let (engine, schedule) = (Arc::clone(captions), Arc::clone(scheduler));
    offer(host, "capture-start", Box::new(move |_| {
        let (engine, schedule) = (Arc::clone(&engine), Arc::clone(&schedule));
        Box::pin(async move {
            if engine.running() {
                return Ok("The stream was already running.".to_owned());
            }
            schedule.manual_start();
            engine.start().await.map(|_| "The stream started.".to_owned()).map_err(|e| format!("The stream did not start: {}", e.message))
        })
    }));
    let (engine, schedule) = (Arc::clone(captions), Arc::clone(scheduler));
    offer(host, "capture-stop", Box::new(move |_| {
        let (engine, schedule) = (Arc::clone(&engine), Arc::clone(&schedule));
        Box::pin(async move {
            if !engine.running() {
                return Ok("The stream was already stopped.".to_owned());
            }
            schedule.manual_stop();
            engine.stop().await;
            Ok("The stream stopped.".to_owned())
        })
    }));
    also(host, "capture-start", "captions.start", "Start captions", "session.control", "", Box::new(Vec::new));
    also(host, "capture-stop", "captions.stop", "Stop captions", "session.control", "", Box::new(Vec::new));
}

//! Each player as a page of buttons on a touch panel (`panel.pages.music`): the first names the song playing and is lit while
//! it plays, then the transport and the volume. Core checks the panel's own key and how fast it presses.

use std::sync::Arc;

use relay_core::caps::{page_ref, PanelPages};
use serde_json::{json, Value};

use crate::players::{Players, Refused};
use crate::MANIFEST;

const APPS: [(&str, &str); 2] = [("spotify", "Spotify"), ("music", "Apple Music")];
const VOLUME_STEP: u64 = 10;

fn app_of(page: &str) -> Option<&'static str> {
    APPS.iter().map(|(app, _)| *app).find(|app| page_ref(MANIFEST.id, app) == page)
}

fn of<'a>(players: &'a Value, app: &str) -> Option<&'a Value> {
    players.as_array()?.iter().find(|p| p["player"] == app)
}

/// What the first button says.
fn now_playing(player: &Value) -> String {
    let (track, artist) = (player["track"].as_str().unwrap_or(""), player["artist"].as_str().unwrap_or(""));
    match (player["state"].as_str().unwrap_or(""), track.is_empty(), artist.is_empty()) {
        ("closed", ..) => "Not open".to_owned(),
        ("unavailable", ..) => "Unavailable".to_owned(),
        (_, true, _) => "Nothing playing".to_owned(),
        (_, false, true) => track.to_owned(),
        (_, false, false) => format!("{track} - {artist}"),
    }
}

fn buttons(player: &Value) -> Vec<Value> {
    let playing = player["state"] == "playing";
    let button = |id: &str, label: &str, colour: &str, on: bool| json!({"id": id, "label": label, "colour": colour, "on": on});
    vec![
        button("now", &now_playing(player), "green", playing),
        button("toggle", if playing { "Pause" } else { "Play" }, "blue", false),
        button("previous", "Previous", "", false),
        button("next", "Next", "", false),
        button("down", "Volume -", "", false),
        button("up", "Volume +", "", false),
    ]
}

async fn read(players: &Players, page: &str) -> Option<Vec<Value>> {
    let app = app_of(page)?;
    Some(match players.status().await {
        Ok(all) => of(&all, app).map_or_default(buttons),
        Err(_) => vec![json!({"id": "now", "label": "No music computer connected", "colour": ""})],
    })
}

async fn press(players: &Players, page: &str, button: &str) -> Result<(), &'static str> {
    let app = app_of(page).ok_or("unknown_button")?;
    let failed = |why| match why {
        Refused::NoHelper => "unreachable",
        Refused::Said(_) => "refused",
    };
    let all = players.status().await.map_err(failed)?;
    let player = of(&all, app).ok_or("refused")?;
    let toggle = if player["state"] == "playing" { "pause" } else { "play" };
    let (op, mut args) = match button {
        "now" | "toggle" => (toggle, json!({})),
        "previous" => ("previous", json!({})),
        "next" => ("next", json!({})),
        "up" | "down" => {
            let level = player["volume"].as_u64().unwrap_or(0);
            let level = if button == "up" { level.saturating_add(VOLUME_STEP).min(100) } else { level.saturating_sub(VOLUME_STEP) };
            ("volume", json!({"level": level}))
        }
        _ => return Err("unknown_button"),
    };
    args["player"] = json!(app);
    players.run(op, args).await.map(|_| ()).map_err(failed)
}

pub(crate) fn pages(players: &Arc<Players>) -> PanelPages {
    let (reads, presses) = (Arc::clone(players), Arc::clone(players));
    PanelPages {
        list: Box::new(|| APPS.iter().map(|(app, name)| (page_ref(MANIFEST.id, app), (*name).to_owned())).collect()),
        read: Box::new(move |page| {
            let players = Arc::clone(&reads);
            Box::pin(async move { read(&players, &page).await })
        }),
        press: Box::new(move |page, button, _panel| {
            let players = Arc::clone(&presses);
            Box::pin(async move { press(&players, &page, &button).await })
        }),
    }
}

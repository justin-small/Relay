//! The pre-service check (#812): what is not ready, said before the service. It only reads ProPresenter ([`Client::read`] refuses anything that
//! acts), so running it changes nothing there.

use std::collections::BTreeSet;

use futures_util::StreamExt;
use relay_core::text::same_name;
use serde_json::{json, Value};

use crate::client::{slide_notes, text, Client};
use crate::control::{seg, MAX_DIAG_CHECKS, THUMB_PARALLEL};
use crate::routes::Ctx;
use crate::slidetags::parse_deck;

const MAX_LISTED: usize = 40;

fn row(id: &str, label: &str, status: &str, detail: String, fix: &str, mut items: Vec<String>) -> Value {
    let fix = if status == "fail" { fix } else { "" };
    let more = items.len().saturating_sub(MAX_LISTED);
    items.truncate(MAX_LISTED);
    if more > 0 {
        items.push(format!("and {more} more"));
    }
    json!({"id": id, "label": label, "status": status, "detail": detail, "fix": fix, "items": items})
}

fn na(id: &str, label: &str, why: &str) -> Value {
    row(id, label, "na", why.to_owned(), "", Vec::new())
}

fn unread(id: &str, label: &str) -> Value {
    row(id, label, "fail", "ProPresenter did not answer.".into(), "Run the check again; if it keeps failing, restart ProPresenter.", Vec::new())
}

/// Every name in a listing, groups' children included.
fn names(v: &Value, out: &mut Vec<String>) {
    for o in v.as_array().into_iter().flatten() {
        let id = if o["id"].is_object() { &o["id"] } else { o };
        let name = text(id, "name").trim().to_owned();
        if !name.is_empty() {
            out.push(name);
        }
        names(&o["children"], out);
        names(&o["playlists"], out);
    }
}

/// The playlist called `name`, anywhere in the tree.
fn find_playlist(v: &Value, name: &str) -> Option<String> {
    v.as_array().into_iter().flatten().find_map(|o| {
        let id = if o["id"].is_object() { &o["id"] } else { o };
        let group = ["field_type", "type"].iter().any(|k| o[*k] == "group");
        if !group && same_name(&text(id, "name"), name) {
            return Some(text(id, "uuid"));
        }
        find_playlist(&o["children"], name).or_else(|| find_playlist(&o["playlists"], name))
    })
}

async fn expected(client: &Client, id: &str, label: &str, path: &str, wanted: &Value) -> Value {
    let wanted: Vec<&str> = wanted.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if wanted.is_empty() {
        return na(id, label, "None picked. Choose what to expect below.");
    }
    let Ok(body) = client.read(path).await else { return unread(id, label) };
    let mut have = Vec::new();
    names(&body, &mut have);
    let missing: Vec<String> = wanted.iter().filter(|w| !have.iter().any(|h| same_name(h, w))).map(|w| (*w).to_owned()).collect();
    if missing.is_empty() {
        row(id, label, "pass", format!("All {} are there.", wanted.len()), "", Vec::new())
    } else {
        row(id, label, "fail", format!("{} missing.", missing.len()), "Make them in ProPresenter under these names, or change what is expected.", missing)
    }
}

async fn songs(c: &Ctx) -> Value {
    const ID: &str = "songs";
    const LABEL: &str = "Plan songs matched";
    if !c.link.pc_on() {
        return na(ID, LABEL, "Planning Center is off or not connected.");
    }
    if c.link.track().is_none_or(|t| t.plan.is_none()) {
        return na(ID, LABEL, "There is no upcoming plan.");
    }
    if c.link.refresh().await.is_err() {
        return unread(ID, LABEL);
    }
    let rows: Vec<Value> = c.link.rows().into_iter().filter(|r| r["type"] == "song").collect();
    let bad: Vec<String> = rows.iter().filter(|r| r["status"] != "matched").map(|r| text(r, "title")).collect();
    if rows.is_empty() {
        na(ID, LABEL, "The plan has no songs.")
    } else if bad.is_empty() {
        row(ID, LABEL, "pass", format!("All {} songs have a presentation.", rows.len()), "", Vec::new())
    } else {
        row(ID, LABEL, "fail", format!("{} of {} songs have no presentation.", bad.len(), rows.len()), "Import the song, or pair it under Settings, Planning Center.", bad)
    }
}

async fn screens(client: &Client, kind: &str, label: &str) -> Value {
    let id = format!("{kind}_screens");
    match client.read(&format!("/v1/status/{kind}_screens")).await {
        Ok(Value::Bool(true)) => row(&id, label, "pass", "On.".into(), "", Vec::new()),
        Ok(Value::Bool(false)) => row(&id, label, "fail", "Off.".into(), "Turn them on from the Screens tab.", Vec::new()),
        _ => unread(&id, label),
    }
}

/// Slide-tag warnings of every presentation in the expected playlist, or else the active or focused one.
async fn tags(c: &Ctx, client: &Client, playlists: &Value, expected: &str) -> Value {
    const ID: &str = "tags";
    const LABEL: &str = "Slide tags";
    if c.follower.settings()["tags"]["enabled"] != Value::Bool(true) {
        return na(ID, LABEL, "Slide tags are switched off.");
    }
    let mut playlist = if expected.is_empty() { None } else { find_playlist(playlists, expected) };
    if playlist.is_none() && expected.is_empty() {
        let active = c.follower.data("playlist/active");
        playlist = active["presentation"]["playlist"]["uuid"].as_str().filter(|u| !u.is_empty()).map(str::to_owned);
    }
    let Some(Ok(playlist)) = playlist.as_deref().map(seg) else {
        return na(ID, LABEL, "No playlist to read: pick an expected one, or trigger an item in ProPresenter.");
    };
    let Ok(body) = client.read(&format!("/v1/playlist/{playlist}")).await else { return unread(ID, LABEL) };
    let uuids: BTreeSet<String> = body["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| o["type"] == "presentation")
        .filter_map(|o| seg(o["presentation_info"]["presentation_uuid"].as_str().or_else(|| o["target_uuid"].as_str()).unwrap_or("")).ok())
        .collect();
    let read: Vec<_> = uuids
        .into_iter()
        .take(MAX_DIAG_CHECKS)
        .map(|u| async move { client.read(&format!("/v1/presentation/{u}")).await })
        .collect();
    let read: Vec<_> = futures_util::stream::iter(read).buffered(THUMB_PARALLEL).collect().await;
    let (mut warnings, mut failed) = (Vec::new(), 0);
    for got in &read {
        let Ok(body) = got else {
            failed += 1;
            continue;
        };
        let detail = if body.get("presentation").is_some() { &body["presentation"] } else { body };
        let name = text(&detail["id"], "name").trim().to_owned();
        warnings.extend(parse_deck(&slide_notes(detail)).warnings.into_iter().map(|w| format!("{name}: {w}")));
    }
    if !warnings.is_empty() {
        row(ID, LABEL, "fail", format!("{} warning(s).", warnings.len()), "Correct the tags in those slides' notes.", warnings)
    } else if failed > 0 {
        row(ID, LABEL, "fail", format!("{failed} presentation(s) could not be read."), "Check the playlist for missing presentations.", Vec::new())
    } else {
        row(ID, LABEL, "pass", format!("No warnings in {} presentation(s).", read.len()), "", Vec::new())
    }
}

/// Every check, in the order shown.
pub async fn run(c: &Ctx) -> Value {
    const CONNECTED: (&str, &str) = ("connected", "ProPresenter connected");
    let saved = c.follower.settings();
    let want = &saved["check"];
    let playlist = want["playlist"].as_str().unwrap_or("");
    let client = c.follower.client_for_calls().ok();
    let version = match &client {
        Some(client) => client.version().await.ok(),
        None => None,
    };
    let (Some(client), Some(version)) = (client, version) else {
        let mut rows = vec![row(CONNECTED.0, CONNECTED.1, "fail", "Not connected.".into(), "Start ProPresenter, switch Network on, and check the address under Settings.", Vec::new())];
        for (id, label) in [("macros", "Macros"), ("looks", "Looks"), ("timers", "Timers"), ("playlist", "Playlist"), ("songs", "Plan songs matched"), ("audience_screens", "Audience screens"), ("stage_screens", "Stage screens"), ("tags", "Slide tags")] {
            rows.push(na(id, label, "ProPresenter is not connected."));
        }
        return json!({"rows": rows, "expected": want});
    };
    let said = text(&version, "host_description");
    let mut rows = vec![row(CONNECTED.0, CONNECTED.1, "pass", if said.is_empty() { "Connected.".into() } else { said }, "", Vec::new())];
    rows.push(expected(&client, "macros", "Macros", "/v1/macros", &want["macros"]).await);
    rows.push(expected(&client, "looks", "Looks", "/v1/looks", &want["looks"]).await);
    rows.push(expected(&client, "timers", "Timers", "/v1/timers", &want["timers"]).await);
    let playlists = client.read("/v1/playlists").await;
    rows.push(match (&playlists, playlist) {
        (_, "") => na("playlist", "Playlist", "None picked. Choose what to expect below."),
        (Err(_), _) => unread("playlist", "Playlist"),
        (Ok(all), name) if find_playlist(all, name).is_some() => row("playlist", "Playlist", "pass", format!("\"{name}\" is there."), "", Vec::new()),
        (Ok(_), name) => row("playlist", "Playlist", "fail", format!("\"{name}\" is missing."), "Make or sync the playlist in ProPresenter, or change what is expected.", Vec::new()),
    });
    rows.push(songs(c).await);
    rows.push(screens(&client, "audience", "Audience screens").await);
    rows.push(screens(&client, "stage", "Stage screens").await);
    rows.push(tags(c, &client, &playlists.unwrap_or(Value::Null), playlist).await);
    json!({"rows": rows, "expected": want})
}

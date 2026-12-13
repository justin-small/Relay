//! What Relay's command list (#324) may do with the lighting program while it is on: each is the cue page's own route.

use relay_core::commands::{offer as add, Arg, Command, Risk};
use relay_core::Host;

const CONTROL: &str = "lighting.control";

/// A cue on a cue page, by its id.
fn cue(host: &Host) -> Arg {
    let host = host.clone();
    Arg::text("cue", "The cue").choices(Box::new(move || {
        let settings = host.settings(crate::KEY).unwrap_or_default();
        settings["pages"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|p| p["cues"].as_array().into_iter().flatten())
            .filter_map(|c| Some((c["id"].as_str()?.to_owned(), c["name"].as_str().unwrap_or("").to_owned())))
            .collect()
    }))
}

pub(crate) fn offer(host: &Host) {
    let on = |id: &str, command: Command| add(host, crate::MANIFEST.id, id, command.reads("/api/admin/lighting"));
    on("lighting.status", Command::get("Lighting status", "The lighting program's connection, cue pages and which cues are on.", "lighting.view", "/api/admin/lighting"));
    let at = |label, about, path| Command::post(label, about, CONTROL, Risk::Confirm, path).arg(cue(host));
    on("lighting.press", at("Press a lighting cue", "Press one cue on a cue page.", "/api/admin/lighting/press"));
    on("lighting.release", at("Release a lighting cue", "Let go of a held or toggled cue.", "/api/admin/lighting/release"));
    on("lighting.level", at("Set a cue's level", "Set the level of a fader cue.", "/api/admin/lighting/level").arg(Arg::integer("level", "Per cent", 0, 100)));
}

//! What Relay's command list (#324) may do with REAPER while it is on: each is the admin page's own route.

use relay_core::commands::{offer as add, saved, Arg, Command, Risk};
use relay_core::Host;

const CONTROL: &str = "reaper.control";

pub(crate) fn offer(host: &Host) {
    let on = |id: &str, command: Command| add(host, crate::MANIFEST.id, id, command.reads("/api/admin/reaper"));
    on("reaper.status", Command::get("REAPER status", "Each REAPER computer: whether it is recording, its tracks and alarms.", "reaper.view", "/api/admin/reaper"));
    on("reaper.projects", Command::get("Service projects", "The service projects made and to make.", "reaper.view", "/api/admin/reaper/projects"));
    let machine = || Arg::text("machine", "The REAPER computer; leave out for every one").optional().choices(saved(host, crate::KEY, "machines"));
    let at = |label, about, path| Command::post(label, about, CONTROL, Risk::Confirm, path).arg(machine());
    on("reaper.record", at("Start recording", "Start recording in REAPER.", "/api/admin/reaper/record"));
    on("reaper.stop", at("Stop recording", "Stop recording in REAPER.", "/api/admin/reaper/stop"));
    // REAPER's own transport actions: 1007 is Play, 1008 is Pause.
    on("reaper.play", at("Play", "Start playback in REAPER.", "/api/admin/reaper/action").with("action", 1007));
    on("reaper.pause", at("Pause", "Pause REAPER's playback.", "/api/admin/reaper/action").with("action", 1008));
    on("reaper.marker", at("Add a marker", "Drop a marker into the REAPER recording.", "/api/admin/reaper/marker").arg(Arg::text("name", "The marker's name").optional()));
    on("reaper.action", at("Run a REAPER action", "Run one action of REAPER's Actions list.", "/api/admin/reaper/action").arg(Arg::integer("action", "REAPER's Command ID, like 40157", 1, 99_999_999)));
    on(
        "reaper.track",
        Command::post("Arm or mute a track", "Arm or mute one track on a REAPER computer.", CONTROL, Risk::Confirm, "/api/admin/reaper/track")
            .arg(Arg::text("machine", "The REAPER computer").choices(saved(host, crate::KEY, "machines")))
            .arg(Arg::integer("track", "The track's number", 1, 1000))
            .arg(Arg::boolean("arm", "Whether the track is armed").optional())
            .arg(Arg::boolean("mute", "Whether the track is muted").optional()),
    );
    let project = |label, about, path| Command::post(label, about, CONTROL, Risk::Confirm, path).arg(Arg::integer("start", "When the service starts, as Unix seconds", 0, i64::MAX));
    on(
        "reaper.project_create",
        project("Make a service project", "Make the REAPER project for a coming service.", "/api/admin/reaper/projects/create").arg(Arg::boolean("replace", "Replace one already made").optional()),
    );
    on("reaper.project_open", project("Open a service project", "Open the REAPER project of a coming service.", "/api/admin/reaper/projects/open"));
}

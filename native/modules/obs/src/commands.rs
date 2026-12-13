//! What Relay's command list (#324) may do with OBS while it is on: each is the admin page's own route.

use relay_core::commands::{offer as add, saved, Arg, Command, Risk};
use relay_core::Host;

const CONTROL: &str = "obs.control";

pub(crate) fn offer(host: &Host) {
    let on = |id: &str, command: Command| add(host, crate::MANIFEST.id, id, command.reads("/api/admin/obs"));
    on("obs.status", Command::get("OBS status", "Each OBS computer's scene, scene list, outputs, audio inputs and health.", "obs.view", "/api/admin/obs"));
    let machine = || Arg::text("machine", "The OBS computer").choices(saved(host, crate::KEY, "machines"));
    let at = |label, about, path| Command::post(label, about, CONTROL, Risk::Confirm, path).arg(machine());
    on(
        "obs.machine_scene",
        at("Switch one OBS to a scene", "Put a scene on program on one OBS computer.", "/api/admin/obs/scene").arg(Arg::text("scene", "The scene's name")),
    );
    let output = |label, about, output: &'static str, actions| {
        at(label, about, "/api/admin/obs/output").with("output", output).arg(Arg::one_of("action", "What to do", actions))
    };
    on("obs.stream", output("Start or stop the stream", "Start or stop OBS's live stream.", "stream", &["start", "stop"]));
    on("obs.recording", output("Control the recording", "Start, stop, pause or resume OBS's recording.", "record", &["start", "stop", "pause", "resume"]));
    on("obs.replay_buffer", output("Control the replay buffer", "Start, stop or save OBS's replay buffer.", "replay", &["start", "stop", "save"]));
    let studio = |label, about| at(label, about, "/api/admin/obs/studio");
    on("obs.studio_mode", studio("Turn studio mode on or off", "Turn OBS studio mode on or off.").arg(Arg::one_of("action", "On or off", &["on", "off"])));
    on("obs.preview_scene", studio("Put a scene in preview", "Put a scene in OBS's preview, without showing it.").with("action", "preview").arg(Arg::text("scene", "The scene's name")));
    on("obs.take", studio("Take the preview to program", "Put OBS's preview scene on program.").with("action", "take"));
    on(
        "obs.mute",
        at("Mute or unmute an audio input", "Mute or unmute one OBS audio input.", "/api/admin/obs/mute")
            .arg(Arg::text("input", "The audio input's name"))
            .arg(Arg::boolean("muted", "Whether it is muted")),
    );
    // These two routes answer with what they left behind, so they read nothing back.
    let direct = |id: &str, command: Command| add(host, crate::MANIFEST.id, id, command);
    let scene = || Arg::text("scene", "The scene's name");
    direct("obs.sources", Command::get("A scene's sources", "The sources of one scene on one OBS computer, and which are shown.", "obs.view", "/api/admin/obs/sources").arg(machine()).arg(scene()));
    direct(
        "obs.source",
        at("Show or hide a source", "Show or hide one source in a scene.", "/api/admin/obs/source").arg(scene()).arg(Arg::text("source", "The source's name")).arg(Arg::boolean("visible", "Whether it is shown")),
    );
    direct(
        "obs.volume",
        at("Set an input's volume", "Set one OBS audio input's volume.", "/api/admin/obs/volume").arg(Arg::text("input", "The audio input's name")).arg(Arg::number("db", "The level in dB", -100.0, 26.0)),
    );
}

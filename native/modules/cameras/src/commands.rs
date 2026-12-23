//! What Relay's command list (#324) may do with PTZ cameras while the module is on: each is the camera page's own route. Recalling a
//! preset by name is `cameras.preset`. Moving a camera that is on program still asks the operator: no command overrides that.

use relay_core::commands::{offer as add, saved, Arg, Command, Risk};
use relay_core::Host;

pub(crate) fn offer(host: &Host) {
    let on = |id: &str, command: Command| add(host, crate::MANIFEST.id, id, command.reads("/api/admin/cameras"));
    on("cameras.status", Command::get("Camera status", "The PTZ cameras, whether each answers, and their presets.", "cameras.view", "/api/admin/cameras"));
    let at = |label, about, risk| {
        Command::post(label, about, "cameras.control", risk, "/api/admin/cameras/{camera}/ptz").arg(Arg::text("camera", "The camera").choices(saved(host, crate::KEY, "cameras")))
    };
    let speed = |name, about| Arg::number(name, about, -1.0, 1.0).optional();
    on(
        "cameras.move",
        at("Move a camera", "Start a PTZ camera panning, tilting or zooming. It stops by itself after five seconds unless sent again; cameras.stop stops it sooner.", Risk::Confirm)
            .with("action", "move")
            .arg(speed("pan", "Left (-1) to right (1)"))
            .arg(speed("tilt", "Down (-1) to up (1)"))
            .arg(speed("zoom", "Out (-1) to in (1)")),
    );
    on("cameras.stop", at("Stop a camera moving", "Stop a PTZ camera's movement.", Risk::Safe).with("action", "stop"));
}

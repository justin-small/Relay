//! What Relay's command list (#324) may do with the NDI router while the module is on: each is the NDI page's own route.

use relay_core::commands::{offer as add, Arg, Command, Risk};
use relay_core::Host;

/// Apart from what stays offered while the module is off.
pub(crate) const OWNER: &str = "ndi.commands";

pub(crate) fn offer(host: &Host) {
    // While the module is off the route refuses, which the read says.
    let on = |id: &str, command: Command| add(host, OWNER, id, command.reads("/api/admin/ndi"));
    add(host, crate::MANIFEST.id, "ndi.status", Command::get("NDI status", "The NDI sources found, the router's outputs and what feeds each.", "ndi.view", "/api/admin/ndi"));
    let output = || Arg::text("output", "The NDI router output's id");
    let source = |about| Arg::text("source", about).optional();
    on(
        "ndi.route",
        Command::put("Route an NDI output", "Send an NDI source to a router output; with no source, clear it.", "ndi.manage", Risk::Confirm, "/api/admin/ndi/router/outputs/{output}/source")
            .arg(output())
            .arg(source("The source's name")),
    );
    on(
        "ndi.route_audio",
        Command::put("Set an NDI output's sound", "Take a router output's sound from another source; with no source, its picture's own.", "ndi.manage", Risk::Confirm, "/api/admin/ndi/router/outputs/{output}/audio")
            .arg(output())
            .arg(source("The source's name")),
    );
    on("ndi.salvo", Command::post("Take an NDI salvo", "Apply a saved set of NDI routes.", "ndi.manage", Risk::Confirm, "/api/admin/ndi/router/salvos/{salvo}/take").arg(Arg::text("salvo", "The salvo's id")));
}

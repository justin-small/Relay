//! What Relay's command list (#324) may do with Dante routing while the module is on: each is the Dante page's own route. A command is
//! only run once a person has said yes to it (its risk is `confirm`), so it carries the route's `confirm`.

use relay_core::commands::{offer as add, Arg, Command, Risk};
use relay_core::Host;

pub(crate) fn offer(host: &Host) {
    let on = |id: &str, command: Command| add(host, crate::MANIFEST.id, id, command.reads("/api/admin/dante/routing"));
    on("dante.status", Command::get("Dante devices", "The Dante devices found and whether each answers.", "dante.view", "/api/admin/dante"));
    on("dante.routes", Command::get("Dante routing", "Every Dante receive channel, what feeds it, and the presets.", "dante.view", "/api/admin/dante/routing"));
    on("dante.history", Command::get("Dante changes", "What changed in the Dante network and when.", "dante.view", "/api/admin/dante/history"));
    let post = |label, about, path| Command::post(label, about, "dante.control", Risk::Confirm, path).with("confirm", true);
    let receiver = |label, about| {
        post(label, about, "/api/admin/dante/routing/subscribe")
            .arg(Arg::text("device", "The receiving device's name"))
            .arg(Arg::integer("channel", "The receive channel's number", 1, 1024))
    };
    on("dante.subscribe", receiver("Change a Dante route", "Send a Dante transmit channel to a receive channel.").arg(Arg::text("source", "The source, as channel@device")));
    on("dante.unsubscribe", receiver("Clear a Dante route", "Stop a receive channel listening to anything.").with("source", ""));
    on("dante.undo", post("Undo the last Dante change", "Put the last routing change back.", "/api/admin/dante/routing/undo"));
    on("dante.preset", post("Apply a Dante preset", "Apply a saved set of Dante routes.", "/api/admin/dante/presets/{preset}/apply").arg(Arg::text("preset", "The preset's id")));
}

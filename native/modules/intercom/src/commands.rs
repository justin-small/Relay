//! What Relay's command list (#324) may do with the intercom while it is on: each is the live page's own route.

use relay_core::commands::{offer as add, Arg, Command, Risk};
use relay_core::Host;

pub(crate) fn offer(host: &Host) {
    let on = |id: &str, command: Command| add(host, crate::MANIFEST.id, id, command.reads("/api/admin/intercom/live"));
    on("intercom.status", Command::get("Intercom now", "Who is on the intercom, who is talking and what is muted.", "intercom.view", "/api/admin/intercom/live"));
    on("intercom.health", Command::get("Intercom health", "Whether the intercom server and links are healthy, and why not.", "intercom.view", "/api/admin/intercom/health"));
    let post = |label, about, path| Command::post(label, about, "intercom.live", Risk::Confirm, path);
    let mute = || Arg::boolean("on", "Muted (true) or not (false)");
    on("intercom.mute_all", post("Mute or unmute everyone", "Mute or unmute every intercom user.", "/api/admin/intercom/live/mute-all").arg(mute()));
    on("intercom.release_all", post("Release every talk button", "End every held or latched talk.", "/api/admin/intercom/live/release-all"));
    on(
        "intercom.mute_channel",
        post("Mute or unmute a channel", "Mute or unmute one intercom channel.", "/api/admin/intercom/live/channels/{channel}/mute")
            .arg(Arg::integer("channel", "The channel's number", 1, i64::MAX))
            .arg(mute()),
    );
    on(
        "intercom.mute_user",
        post("Mute or unmute a person", "Mute or unmute one person on the intercom.", "/api/admin/intercom/live/users/{user}/mute")
            .arg(Arg::integer("user", "The user's number", 1, i64::MAX))
            .arg(mute()),
    );
}

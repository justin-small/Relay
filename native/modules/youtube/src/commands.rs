//! What Relay's command list (#324) may do with `YouTube` while the module is on: the page's own route.

use relay_core::commands::{offer as add, Arg, Command, Risk};
use relay_core::Host;

/// Apart from what stays offered while the module is off.
pub(crate) const OWNER: &str = "youtube.commands";

pub(crate) fn offer(host: &Host) {
    add(host, crate::MANIFEST.id, "youtube.status", Command::get("YouTube status", "Whether the stream is live and healthy, how many are watching, and any warning.", "youtube.view", "/api/admin/youtube"));
    add(
        host,
        OWNER,
        "youtube.send_link",
        Command::post("Publish a video link", "Send a service's YouTube link to where it is published.", "youtube.publish", Risk::Confirm, "/api/admin/youtube/links/{link}/send")
            .arg(Arg::text("link", "The link's id"))
            .reads("/api/admin/youtube"),
    );
}

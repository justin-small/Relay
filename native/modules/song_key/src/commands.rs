//! What Relay's command list (#324) may do with song keys while the module is on: the page's own route.

use relay_core::commands::{offer as add, Arg, Command, Risk};
use relay_core::Host;

pub(crate) fn offer(host: &Host) {
    add(host, crate::MANIFEST.id, "song_key.status", Command::get("Song keys", "Which song keys were sent, and where to.", "song_key.view", "/api/admin/song-key"));
    add(
        host,
        crate::MANIFEST.id,
        "song_key.send",
        Command::post("Send a song key", "Send a song's key to the pitch correction, or the last one again.", "song_key.control", Risk::Confirm, "/api/admin/song-key/send")
            .arg(Arg::text("key", "The key, such as G, Bb or F#m; leave out to send the last one").optional())
            .reads("/api/admin/song-key"),
    );
}

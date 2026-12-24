//! What Relay's command list (#324) may do with the players while the module is on: each is the admin page's own route.

use relay_core::commands::{offer as add, Arg, Command, Risk};
use relay_core::Host;

const CONTROL: &str = "music.control";

pub(crate) fn offer(host: &Host) {
    let on = |id: &str, command: Command| add(host, crate::MANIFEST.id, id, command.reads("/api/admin/music"));
    on("music.status", Command::get("Music players", "What Spotify and Apple Music are playing on the music computer.", "music.view", "/api/admin/music"));
    on("music.playlists", Command::get("Apple Music playlists", "The playlists Apple Music can start.", "music.view", "/api/admin/music/playlists"));
    let player = || Arg::text("player", "spotify, or music for Apple Music").choices(Box::new(|| [("spotify", "Spotify"), ("music", "Apple Music")].map(|(v, l)| (v.to_owned(), l.to_owned())).to_vec()));
    let at = |label, about, path| Command::post(label, about, CONTROL, Risk::Confirm, path).arg(player());
    on("music.play", at("Play music", "Start or resume playing.", "/api/admin/music/play"));
    on("music.pause", at("Pause music", "Pause the player.", "/api/admin/music/pause"));
    on("music.next", at("Next track", "Skip to the next track.", "/api/admin/music/next"));
    on("music.previous", at("Previous track", "Go back a track.", "/api/admin/music/previous"));
    on("music.volume", at("Set the music volume", "Set the player's own volume.", "/api/admin/music/volume").arg(Arg::integer("level", "0 to 100", 0, 100)));
    on("music.open", at("Play a playlist", "Start a playlist.", "/api/admin/music/open").arg(Arg::text("playlist", "Apple Music: the playlist's name. Spotify: a link or URI.")));
}

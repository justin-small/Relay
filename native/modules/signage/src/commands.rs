//! What Relay's command list (#324) may do with signage screens while the module is on: each is the signage page's own route.

use relay_core::commands::{offer as add, Arg, Command, Risk};
use relay_core::Host;

const MANAGE: &str = "signage.manage";
const OVERRIDE: &str = "/api/admin/signage/override";
const TAKEOVER: &str = "/api/admin/signage/takeover";

fn target(allowed: &'static [&'static str]) -> Arg {
    Arg::one_of("target", "One screen, a group of screens, or all of them", allowed)
}

fn target_id() -> Arg {
    Arg::integer("target_id", "The screen's or group's number", 0, i64::MAX)
}

fn seconds() -> Arg {
    Arg::integer("seconds", "How long for, in seconds; 0 until cleared", 0, 86_400).optional()
}

pub(crate) fn offer(host: &Host) {
    let on = |id: &str, command: Command| add(host, crate::MANIFEST.id, id, command.reads("/api/admin/signage"));
    on("signage.status", Command::get("Signage status", "The screens, groups, playlists, media and takeovers, with their numbers.", "signage.view", "/api/admin/signage"));
    let put = |label, about, path| Command::put(label, about, MANAGE, Risk::Confirm, path).arg(target(&["screen", "group"])).arg(target_id());
    on(
        "signage.playlist",
        put("Put a playlist on screens", "Play one playlist on a screen or group instead of what the schedule says.", OVERRIDE)
            .arg(Arg::integer("playlist_id", "The playlist's number", 1, i64::MAX))
            .arg(Arg::one_of("until", "How long it stays", &["next_change", "cleared"]).optional()),
    );
    on(
        "signage.playlist_clear",
        Command::delete("Return screens to the schedule", "Undo a playlist put on by hand.", MANAGE, Risk::Confirm, OVERRIDE).arg(target(&["screen", "group", "all"])).arg(target_id().optional()),
    );
    on(
        "signage.live_view",
        put("Put a live view on screens", "Take over a screen or group with a live view.", TAKEOVER).with("kind", "live").arg(Arg::one_of("view", "The live view", &crate::takeover::VIEWS)),
    );
    on(
        "signage.push",
        put("Push a picture or video to screens", "Take over a screen or group with one file from the signage library.", TAKEOVER)
            .with("kind", "push")
            .arg(Arg::text("media_id", "The file's id in the library"))
            .arg(Arg::one_of("mode", "When it goes away: played once, after the seconds, or when cleared", &crate::takeover::MODES).optional())
            .arg(seconds()),
    );
    on(
        "signage.takeover_clear",
        Command::delete("End a takeover", "Return screens from a pushed file or live view.", MANAGE, Risk::Confirm, TAKEOVER).arg(target(&["screen", "group", "all"])).arg(target_id().optional()),
    );
    on("signage.takeover_clear_all", Command::delete("End every takeover", "Return every screen to its playlist.", MANAGE, Risk::Confirm, "/api/admin/signage/takeovers"));
}

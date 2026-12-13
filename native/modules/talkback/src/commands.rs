//! What Relay's command list (#324) may do with talkback while it is on: each is the talkback page's own route.

use relay_core::commands::{offer as add, saved, Arg, Command, Risk};
use relay_core::Host;

/// Apart from what stays offered while the module is off.
pub(crate) const OWNER: &str = "talkback.commands";

pub(crate) fn offer(host: &Host) {
    let on = |id: &str, command: Command| add(host, OWNER, id, command.reads("/api/admin/talkback").heard(&["lines", "hits", "partial"]));
    let post = |label, about, path| Command::post(label, about, "talkback.control", Risk::Confirm, path);
    let lane = |label, about, path| post(label, about, path).arg(Arg::text("lane", "The talkback lane").choices(saved(host, crate::KEY, "lanes")));
    on("talkback.start", post("Start talkback", "Start writing what is said on talkback.", "/api/admin/talkback/start"));
    on("talkback.stop", post("Stop talkback", "Stop talkback captions.", "/api/admin/talkback/stop"));
    on("talkback.restart", post("Restart talkback", "Stop and start talkback again.", "/api/admin/talkback/restart"));
    on("talkback.lane_start", lane("Start a talkback lane", "Start one talkback lane.", "/api/admin/talkback/lanes/{lane}/start"));
    on("talkback.lane_stop", lane("Stop a talkback lane", "Stop one talkback lane.", "/api/admin/talkback/lanes/{lane}/stop"));
    on("talkback.lane_restart", lane("Restart a talkback lane", "Restart one talkback lane.", "/api/admin/talkback/lanes/{lane}/restart"));
}

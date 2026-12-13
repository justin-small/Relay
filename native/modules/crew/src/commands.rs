//! What Relay's command list (#324) may do with the crew while the module is on: the page's own route.

use relay_core::commands::{offer as add, Arg, Command, Risk};
use relay_core::Host;

pub(crate) fn offer(host: &Host) {
    add(host, crate::MANIFEST.id, "crew.people", Command::get("Crew people", "The crew, their numbers, teams and roles.", "crew.view", "/api/admin/crew/people"));
    add(
        host,
        crate::MANIFEST.id,
        "crew.notify",
        Command::post("Message the crew", "Send a notification to crew members' phones.", "crew.page", Risk::Confirm, "/api/admin/crew/notifications")
            .arg(Arg::text("message", "What it says"))
            .arg(Arg::list("users", "The people, by user number or name").optional())
            .arg(Arg::list("teams", "The teams, by name").optional())
            .reads("/api/admin/crew/notifications"),
    );
}

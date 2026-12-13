//! What Relay's command list (#324) may do with Planning Center while it is on: each is the admin page's own route.

use relay_core::commands::{offer as add, Arg, Command, Risk};
use relay_core::Host;

const CONTROL: &str = "planning_center.control";

pub(crate) fn offer(host: &Host) {
    let on = |id: &str, command: Command| add(host, crate::MANIFEST.id, id, command.reads("/api/admin/planning-center/live"));
    let view = "planning_center.view";
    on("planning_center.live", Command::get("Services LIVE", "The current and next item of Services LIVE.", view, "/api/admin/planning-center/live"));
    on(
        "planning_center.rundown",
        Command::get("Rundown", "The service's items, who is scheduled and which mic each person has.", view, "/api/admin/planning-center/rundown")
            .arg(Arg::text("type", "The service type's id").optional())
            .arg(Arg::text("time", "The service time, as HHMM").optional()),
    );
    let live = |label, about, path| Command::post(label, about, CONTROL, Risk::Confirm, path).arg(Arg::text("type", "The service type's id"));
    on("planning_center.live_next", live("Services LIVE: next item", "Move Planning Center Services LIVE to the next item.", "/api/admin/planning-center/live/next"));
    on("planning_center.live_previous", live("Services LIVE: previous item", "Move Services LIVE back one item.", "/api/admin/planning-center/live/previous"));
    on("planning_center.live_take_control", live("Services LIVE: take control", "Take control of Services LIVE.", "/api/admin/planning-center/live/take_control"));
    on("planning_center.live_release", live("Services LIVE: release control", "Give up control of Services LIVE.", "/api/admin/planning-center/live/release"));
    on(
        "planning_center.pick_plan",
        Command::post("Choose today's plan", "Choose which plan Relay follows today for a service type; with no plan, go back to choosing by itself.", CONTROL, Risk::Safe, "/api/admin/planning-center/plan")
            .arg(Arg::text("service_type", "The service type's id"))
            .arg(Arg::text("plan", "The plan's number; leave out to clear the choice").optional()),
    );
    on(
        "planning_center.redraw_mics",
        Command::post("Redraw mic assignments", "Draw the random mic assignments again for a service time.", CONTROL, Risk::Confirm, "/api/admin/planning-center/rundown/redraw")
            .arg(Arg::text("type", "The service type's id").optional())
            .arg(Arg::text("time", "The service time, as HHMM").optional())
            .arg(Arg::text("team", "The team, with position").optional())
            .arg(Arg::text("position", "Only this position").optional()),
    );
}

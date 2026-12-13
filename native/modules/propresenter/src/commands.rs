//! What Relay's command list (#324) may do with `ProPresenter` while it is on: each is the control page's own route.

use relay_core::commands::{offer as add, Arg, Command, Risk};
use relay_core::Host;

use crate::control::LAYERS;

const CONTROL: &str = "propresenter.control";

/// A route that changes what the room sees.
fn live(label: &'static str, about: &'static str, path: &'static str) -> Command {
    Command::post(label, about, CONTROL, Risk::Confirm, path)
}

fn id(name: &'static str, about: &'static str) -> Arg {
    Arg::text(name, about)
}

/// What it shows, including the ids the commands that change it take.
fn reads(host: &Host) {
    let on = |command_id: &str, label, about, path| add(host, crate::MANIFEST.id, command_id, Command::get(label, about, "propresenter.view", path));
    on("propresenter.status", "Live slide", "The slide, presentation and timers ProPresenter is showing now.", "/api/admin/propresenter/live");
    on("propresenter.playlists", "Playlists", "The playlists and their ids.", "/api/admin/propresenter/playlists");
    on("propresenter.macros", "Macros", "The macros and their ids.", "/api/admin/propresenter/macros");
    on("propresenter.looks", "Looks", "The audience looks and their ids.", "/api/admin/propresenter/looks");
    on("propresenter.stage_layouts", "Stage layouts", "The stage screens, layouts and their ids.", "/api/admin/propresenter/stage-layouts");
    on("propresenter.props", "Props", "The props and their ids.", "/api/admin/propresenter/props");
    on("propresenter.video_inputs", "Video inputs", "The video inputs and their ids.", "/api/admin/propresenter/video-inputs");
    on("propresenter.timers", "Timers", "The timers, their ids and their state.", "/api/admin/propresenter/timers");
    on("propresenter.messages", "Messages", "The messages, their ids and blanks.", "/api/admin/propresenter/messages");
    add(
        host,
        crate::MANIFEST.id,
        "propresenter.playlist",
        Command::get("A playlist's items", "The items of one playlist.", "propresenter.view", "/api/admin/propresenter/playlists/{playlist}").arg(id("playlist", "The playlist's id")),
    );
}

pub(crate) fn offer(host: &Host) {
    let on = |command_id: &str, command: Command| add(host, crate::MANIFEST.id, command_id, command.reads("/api/admin/propresenter/live"));
    reads(host);
    on("propresenter.next_slide", live("Next slide", "Advance ProPresenter to the next slide.", "/api/admin/propresenter/step").with("direction", "next"));
    on("propresenter.previous_slide", live("Previous slide", "Go back one ProPresenter slide.", "/api/admin/propresenter/step").with("direction", "previous"));
    on("propresenter.next_presentation", live("Next presentation", "Move to the next presentation in the playlist.", "/api/admin/propresenter/next-presentation"));
    on("propresenter.next_item", live("Next playlist item", "Trigger the next item of the active playlist.", "/api/admin/propresenter/item").with("direction", "next"));
    on("propresenter.previous_item", live("Previous playlist item", "Trigger the previous item of the active playlist.", "/api/admin/propresenter/item").with("direction", "previous"));
    on(
        "propresenter.screens",
        live("Turn screens on or off", "Turn ProPresenter's audience or stage screens on or off.", "/api/admin/propresenter/screens")
            .arg(Arg::one_of("kind", "Which screens", &["audience", "stage"]))
            .arg(Arg::boolean("on", "Whether they are on")),
    );
    on(
        "propresenter.slide",
        live("Show a slide", "Show one slide of a presentation by its place in it.", "/api/admin/propresenter/slide")
            .arg(id("uuid", "The presentation's id"))
            .arg(Arg::integer("index", "The slide, counted from 0", 0, 10_000)),
    );
    on("propresenter.clear", live("Clear a layer", "Take one layer off ProPresenter's screens.", "/api/admin/propresenter/clear").arg(Arg::one_of("layer", "The layer to clear", &LAYERS)));
    on(
        "propresenter.playlist_item",
        live("Trigger a playlist item", "Trigger one item of a playlist.", "/api/admin/propresenter/playlists/{playlist}/trigger")
            .arg(id("playlist", "The playlist's id"))
            .arg(Arg::integer("index", "The item, counted from 0", 0, 10_000)),
    );
    on("propresenter.macro", live("Run a macro", "Run a ProPresenter macro.", "/api/admin/propresenter/macros/{macro}/trigger").arg(id("macro", "The macro's id")));
    on("propresenter.look", live("Change the look", "Switch ProPresenter's audience look.", "/api/admin/propresenter/looks/{look}/trigger").arg(id("look", "The look's id")));
    on(
        "propresenter.stage_layout",
        live("Change a stage layout", "Put a layout on a stage screen.", "/api/admin/propresenter/stage-layouts/{screen}/{layout}")
            .arg(id("screen", "The stage screen's id"))
            .arg(id("layout", "The layout's id")),
    );
    on("propresenter.prop_show", live("Show a prop", "Put a prop on the screens.", "/api/admin/propresenter/props/{prop}/trigger").arg(id("prop", "The prop's id")));
    on("propresenter.prop_clear", live("Clear a prop", "Take a prop off the screens.", "/api/admin/propresenter/props/{prop}/clear").arg(id("prop", "The prop's id")));
    on("propresenter.video_input", live("Show a video input", "Put a ProPresenter video input on the screens.", "/api/admin/propresenter/video-inputs/{input}/trigger").arg(id("input", "The video input's id")));
    on("propresenter.timer_start", live("Start a timer", "Start a ProPresenter timer.", "/api/admin/propresenter/timers/{timer}/start").arg(id("timer", "The timer's id")));
    on("propresenter.timer_stop", live("Stop a timer", "Stop a ProPresenter timer.", "/api/admin/propresenter/timers/{timer}/stop").arg(id("timer", "The timer's id")));
    on("propresenter.timer_reset", live("Reset a timer", "Reset a ProPresenter timer.", "/api/admin/propresenter/timers/{timer}/reset").arg(id("timer", "The timer's id")));
    on(
        "propresenter.message_show",
        live("Show a message", "Put a ProPresenter message on the screens, filling its blanks.", "/api/admin/propresenter/messages/{message}/trigger")
            .arg(id("message", "The message's id"))
            .arg(Arg::list("tokens", "Words for the message's blanks, each as Name=words").optional()),
    );
    on("propresenter.message_clear", live("Clear a message", "Take a ProPresenter message off the screens.", "/api/admin/propresenter/messages/{message}/clear").arg(id("message", "The message's id")));
    on("propresenter.seek", live("Jump in the video", "Move the playing video to a time.", "/api/admin/propresenter/transport").arg(Arg::number("seconds", "Seconds from the start", 0.0, 86_400.0)));
    on("propresenter.stage_message", live("Send a stage message", "Show a message to the people on stage.", "/api/admin/propresenter/stage").arg(Arg::text("text", "The message")));
    on("propresenter.stage_message_clear", Command::delete("Clear the stage message", "Take the message off the stage display.", CONTROL, Risk::Safe, "/api/admin/propresenter/stage"));
    on("propresenter.lobby_start", live("Start the lobby loop", "Start rotating the lobby announcements playlist.", "/api/admin/propresenter/lobby/start"));
    on("propresenter.lobby_resume", live("Resume the lobby loop", "Resume a paused lobby rotation.", "/api/admin/propresenter/lobby/resume"));
    on(
        "propresenter.lobby_stop",
        live("Stop the lobby loop", "Stop the lobby rotation.", "/api/admin/propresenter/lobby/stop").arg(Arg::boolean("clear", "Also clear the announcement from the screens").optional()),
    );
    on(
        "propresenter.quit",
        Command::post("Quit ProPresenter", "Close the ProPresenter program.", "propresenter.manage", Risk::Blocked, "/api/admin/propresenter/app/quit"),
    );
}

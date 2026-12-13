//! What Relay's command list (#324) may do with Blackmagic gear while it is on: each is the admin page's own route.

use relay_core::commands::{offer as add, Arg, Command, Risk};
use relay_core::Host;

const CONTROL: &str = "blackmagic.control";

/// A device of one kind, by its id.
fn device(host: &Host, kind: &'static str, about: &'static str) -> Arg {
    let host = host.clone();
    Arg::text("device", about).choices(Box::new(move || {
        let settings = host.settings(crate::KEY).unwrap_or_default();
        settings["devices"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| d["kind"] == kind)
            .filter_map(|d| Some((d["id"].as_str()?.to_owned(), d["name"].as_str().unwrap_or("").to_owned())))
            .collect()
    }))
}

pub(crate) fn offer(host: &Host) {
    let on = |id: &str, command: Command| add(host, crate::MANIFEST.id, id, command.reads("/api/admin/blackmagic"));
    on("blackmagic.status", Command::get("Blackmagic status", "Every ATEM, HyperDeck and Videohub: connection, inputs, tally, recording and routes.", "blackmagic.view", "/api/admin/blackmagic"));
    let post = |label, about, path| Command::post(label, about, CONTROL, Risk::Confirm, path);
    let atem = |label, about, path| post(label, about, path).arg(device(host, "atem", "The ATEM switcher"));
    let me = || Arg::integer("me", "The mix effect, counted from 0", 0, 3).optional();
    let source = || Arg::integer("source", "The input's number on the switcher", 0, 65_535);
    on("blackmagic.cut", atem("Cut", "Cut from preview to program on an ATEM.", "/api/admin/blackmagic/cut").arg(me()));
    on("blackmagic.auto", atem("Auto transition", "Take an auto transition on an ATEM.", "/api/admin/blackmagic/auto").arg(me()));
    on("blackmagic.fade_to_black", atem("Fade to black", "Fade an ATEM to black, or back.", "/api/admin/blackmagic/fade-to-black").arg(me()));
    on("blackmagic.program", atem("Put an input on program", "Put an input on an ATEM's program.", "/api/admin/blackmagic/program").arg(source()).arg(me()));
    on("blackmagic.preview", atem("Put an input on preview", "Put an input on an ATEM's preview.", "/api/admin/blackmagic/preview").arg(source()).arg(me()));
    on(
        "blackmagic.downstream_key",
        atem("Change a downstream key", "Turn an ATEM downstream key on, off or auto.", "/api/admin/blackmagic/downstream-key")
            .arg(Arg::one_of("action", "What to do", &["auto", "on", "off"]))
            .arg(Arg::integer("keyer", "The key, counted from 0", 0, 3).optional()),
    );
    on(
        "blackmagic.macro_control",
        atem("Run or stop a macro", "Run or stop a macro on one ATEM.", "/api/admin/blackmagic/macro")
            .arg(Arg::integer("slot", "The macro, counted from 0", 0, 99))
            .arg(Arg::one_of("action", "Run or stop", &["run", "stop"])),
    );
    let deck = |label, about, path| post(label, about, path).arg(device(host, "hyperdeck", "The HyperDeck recorder"));
    on("blackmagic.hyperdeck_record", deck("HyperDeck: record", "Start recording on a HyperDeck.", "/api/admin/blackmagic/hyperdeck/record"));
    on("blackmagic.hyperdeck_stop", deck("HyperDeck: stop", "Stop a HyperDeck.", "/api/admin/blackmagic/hyperdeck/stop"));
    on("blackmagic.hyperdeck_play", deck("HyperDeck: play", "Play on a HyperDeck.", "/api/admin/blackmagic/hyperdeck/play"));
    let hub = |label, about, path| post(label, about, path).arg(device(host, "videohub", "The Videohub router"));
    on(
        "blackmagic.videohub_route",
        hub("Change a Videohub route", "Send a Videohub input to an output.", "/api/admin/blackmagic/videohub/route")
            .arg(Arg::integer("output", "The output, counted from 0", 0, 999))
            .arg(Arg::integer("input", "The input, counted from 0", 0, 999)),
    );
    on("blackmagic.videohub_preset", hub("Apply a Videohub preset", "Apply a saved set of Videohub routes.", "/api/admin/blackmagic/videohub/presets/apply").arg(Arg::text("preset", "The preset's id")));
}

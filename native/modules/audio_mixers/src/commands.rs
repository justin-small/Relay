//! What Relay's command list (#324) may do with the sound desks while the module is on: each is the mixer page's own route. Recalling a
//! scene by name is `audio_mixers.scene`.

use relay_core::commands::{offer as add, saved, Arg, Command, Risk};
use relay_core::Host;

pub(crate) fn offer(host: &Host) {
    let on = |id: &str, command: Command| add(host, crate::AUTOMATION_OWNER, id, command);
    let at = |label, about, action: &'static str| {
        Command::post(label, about, "audio_mixers.control", Risk::Confirm, "/api/admin/audio_mixers/{desk}/control")
            .with("action", action)
            .arg(Arg::text("desk", "The sound desk").choices(saved(host, crate::KEY, "desks")))
            .arg(Arg::text("strip", "The channel or mix on the desk"))
    };
    on("audio_mixers.mute", at("Mute or unmute a channel", "Mute or unmute a channel on a sound desk.", "mute").arg(Arg::boolean("value", "Whether it is muted")));
    on("audio_mixers.level", at("Move a fader", "Set a channel's fader on a sound desk.", "level").arg(Arg::number("value", "The level in dB", -120.0, 20.0)));
    on("audio_mixers.rename", at("Rename a channel", "Change a channel's name on a sound desk.", "name").arg(Arg::text("value", "The new name")));
    on("audio_mixers.colour", at("Colour a channel", "Change a channel's colour on a sound desk.", "colour").arg(Arg::text("value", "The colour")));
}

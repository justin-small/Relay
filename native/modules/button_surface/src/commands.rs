//! What Relay's command list (#324) may do with the button surface while the module is on: the page's own route.

use relay_core::commands::{offer as add, Arg, Command, Risk};
use relay_core::Host;

pub(crate) fn offer(host: &Host) {
    add(
        host,
        crate::MANIFEST.id,
        "button_surface.press",
        Command::post("Press a surface button", "Press one configured button on the button surface.", "button_surface.manage", Risk::Confirm, "/api/admin/button-surface/press/{button}")
            .arg(Arg::text("button", "The button's id")),
    );
}

"""The Bluetooth and Audio sections of the Settings page. The emulator has no Bluetooth radio, so the headset half
is what a panel without one shows; the levels are real, and kept across a restart."""

from __future__ import annotations

from test_feed_picker import open_menu, panel, relay, tap_and_wait, wait_report  # noqa: F401 (pytest fixtures)

from layout import AUDIO_SECTION, BLUETOOTH_SECTION, VOLUME_UP
from qemu import Board


def test_the_settings_page_has_bluetooth_and_audio(panel: Board) -> None:  # noqa: F811
    wait_report(panel, lambda r: r.known, "the feeds on offer")
    open_menu(panel)
    tap_and_wait(panel, BLUETOOTH_SECTION, r"view: menu section bluetooth")
    tap_and_wait(panel, AUDIO_SECTION, r"view: menu section audio")
    tap_and_wait(panel, VOLUME_UP, r"audio: hs_vol 80")
    # Tapped again, the section's button goes back to the feeds.
    tap_and_wait(panel, AUDIO_SECTION, r"view: menu (?:one feed|two feeds), \d+ on offer")

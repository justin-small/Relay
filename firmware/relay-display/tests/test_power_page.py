"""The Power section of the Settings page: Turn off and Factory reset. The emulator has nothing that could wake a
panel turned off, so there "off" is the restart into it; waking is tried on a board."""

from __future__ import annotations

import time

from test_caption_view import tap
from test_feed_picker import open_menu, panel, relay, tap_and_wait, wait_report  # noqa: F401 (pytest fixtures)

from layout import FACTORY_RESET, HEIGHT, POWER_SECTION, TURN_OFF, WIDTH
from qemu import Board


def open_power(board: Board) -> None:
    wait_report(board, lambda r: r.known, "the feeds on offer")
    open_menu(board)
    tap_and_wait(board, POWER_SECTION, r"view: menu section power")


def test_turning_off_takes_two_taps(panel: Board) -> None:  # noqa: F811
    open_power(panel)
    tap_and_wait(panel, TURN_OFF, r"view: menu section power")
    tap_and_wait(panel, TURN_OFF, r"button: turning off")


def test_a_factory_reset_needs_the_button_held(panel: Board) -> None:  # noqa: F811
    open_power(panel)
    tap_and_wait(panel, FACTORY_RESET, r"view: menu section power")
    uart = panel.uart
    assert uart is not None
    mark = uart.mark()
    # A tap on "Hold 3 s to erase" does nothing.
    tap(panel, *FACTORY_RESET)
    time.sleep(4)  # allow-sleep: shows that no reset follows a tap
    assert "factory reset" not in uart.text[mark:]
    x, y = FACTORY_RESET
    uart.send_line(f"touch {WIDTH - 1 - x} {HEIGHT - 1 - y}")
    uart.wait_for_after(mark, r"button: factory reset from the Settings page", timeout=60)
    uart.send_line("touch up")

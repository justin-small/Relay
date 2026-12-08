"""The Buttons feed on the panel (#223), against a fake Relay: offered only while Relay has buttons, set by the operator
like any feed, a tap sent with the panel's key, and **nothing sent by a panel the operator has not let press**.

The fake copies native/relay-server/src/web/buttons.rs and the button_surface module's press route by hand
(`native/relay-server/tests/panel_buttons.rs` checks the real server's side). The parsing and the words are
`test_native.cpp`'s (`check_surface`).
"""

from __future__ import annotations

from collections.abc import Callable

import pytest

from conftest import wait_ready
from fake_relay import FakeRelay
from qemu import Board
from test_caption_view import HEIGHT, WIDTH, tap
from test_feed_picker import relay, wait_report  # noqa: F401 - `relay` is a fixture
from test_propresenter_view import wait_view

KEY = "a" * 32
ONE = [{"id": "b1", "label": "House lights", "colour": "green"}]


@pytest.fixture
def panel(boot: Callable[[str | None], Board], relay: FakeRelay) -> Board:  # noqa: F811
    machine = boot("nvs")
    wait_ready(machine)
    assert machine.uart is not None
    mark = machine.uart.mark()
    machine.uart.send_line(f"relay {relay.url}")
    machine.uart.wait_for_after(mark, r"console: relay set")
    relay.wait_checkins(1)
    relay.wait_panel_streams(1)
    return machine


def show_one(panel: Board, relay: FakeRelay) -> None:
    relay.set_buttons(ONE)
    relay.set_feed([{"stream": "buttons"}])
    wait_report(panel, lambda r: r.shows[0] == "buttons", "pane 1 shows the buttons")
    wait_view(panel, r"view: report: pane 1 buttons, 1 shown", "one button")


def test_offered_only_while_there_are_buttons(panel: Board, relay: FakeRelay) -> None:
    relay.set_buttons(ONE)
    wait_report(panel, lambda r: "buttons" in r.options, "buttons offered")
    relay.set_buttons([])
    wait_report(panel, lambda r: "buttons" not in r.options, "gone with the last button")


def test_a_tap_presses_with_the_panels_key(panel: Board, relay: FakeRelay) -> None:
    relay.set_button_key(KEY)
    assert panel.uart is not None
    panel.uart.wait_for(r"may press buttons", timeout=60)
    show_one(panel, relay)
    mark = panel.uart.mark()
    tap(panel, WIDTH // 2, HEIGHT // 2)
    panel.uart.wait_for_after(mark, r"buttons: b1: 200, Done")
    assert relay.presses == [("b1", {"key": KEY})]


def test_a_panel_not_let_press_sends_nothing(panel: Board, relay: FakeRelay) -> None:
    show_one(panel, relay)
    assert panel.uart is not None
    mark = panel.uart.mark()
    tap(panel, WIDTH // 2, HEIGHT // 2)
    panel.uart.wait_for_after(mark, r"buttons: b1: 403, This panel may not press buttons")
    assert relay.presses == []

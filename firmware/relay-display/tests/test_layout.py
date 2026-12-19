"""Panes the operator lays out (#826), against a fake Relay: applied live, sized to their cells, kept over a restart,
and left for one feed again. The grid's rules and the wire are `test_native.cpp`'s (`check_layout`).
"""

from __future__ import annotations

from collections.abc import Callable

import pytest

from conftest import wait_ready
from fake_relay import FakeRelay
from qemu import Board
from layout import DONE, arrangement, feed_count
from test_feed_picker import open_menu, relay, tap_and_wait, wait_report  # noqa: F401 - `relay` is a fixture
from test_propresenter_view import wait_view

FOUR = [{"stream": "transcription", "at": [0, 0, 6, 4]}, {"stream": "clock", "at": [6, 0, 6, 4]},
        {"stream": "status", "at": [0, 4, 6, 4]}, {"stream": "stage", "at": [6, 4, 6, 4]}]


@pytest.fixture
def panel(boot: Callable[[str | None], Board], relay: FakeRelay) -> Board:  # noqa: F811
    relay.status_offered = relay.clock_offered = relay.stage_offered = True
    machine = boot("nvs")
    wait_ready(machine)
    assert machine.uart is not None
    mark = machine.uart.mark()
    machine.uart.send_line(f"relay {relay.url}")
    machine.uart.wait_for_after(mark, r"console: relay set")
    relay.wait_checkins(1)
    return machine


def test_the_settings_page_sets_the_count_and_the_arrangement(panel: Board, relay: FakeRelay) -> None:
    """At the screen: four feeds, then three, then three the other way round, and back to one."""
    wait_report(panel, lambda r: r.known, "Relay's live set")
    open_menu(panel)
    tap_and_wait(panel, feed_count(4), r"feeds: a layout of 4")
    tap_and_wait(panel, feed_count(3), r"feeds: a layout of 3")
    wait_view(panel, r"view: layout: pane 1 at 0,0 424x800", "three columns")
    tap_and_wait(panel, arrangement(1), r"feeds: a layout of 3")
    wait_view(panel, r"view: layout: pane 1 at 0,0 851x800", "one large pane on the left")
    tap_and_wait(panel, feed_count(1), r"feeds: one feed")
    tap_and_wait(panel, DONE, r"view: menu closed")


def test_four_panes_then_one(panel: Board, relay: FakeRelay) -> None:
    relay.set_feed(FOUR)
    wait_report(panel, lambda r: r.shows[1] == "clock", "the layout's second pane")
    wait_view(panel, r"view: layout: pane 1 at 0,0 638x398", "the first quarter")
    wait_view(panel, r"view: layout: pane 4 at 642,402 638x398", "the fourth quarter")
    wait_view(panel, r"view: report: pane 4 stage timer", "each pane is its own view")

    relay.set_feed([{"stream": "clock"}])
    wait_report(panel, lambda r: not r.split and r.shows[0] == "clock", "back to one feed")
    wait_view(panel, r"view: menu closed, one feed", "no layout left")

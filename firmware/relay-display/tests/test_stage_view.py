"""The Stage timer on the panel (#930), against a fake Relay: offered only while the module is on, set by the operator
like any feed, counting by itself between messages, and the message to the stage shown and dropped.

The fake copies native/modules/stage_timer's wire format by hand (its `tests/stage.rs` checks the real one). The
parsing, the colours and the counting are `test_native.cpp`'s (`check_stage`).
"""

from __future__ import annotations

import time
from collections.abc import Callable

import pytest

from conftest import wait_ready
from fake_relay import FakeRelay
from qemu import Board
from test_feed_picker import relay, wait_report  # noqa: F401 - `relay` is a fixture
from test_propresenter_view import wait_request, wait_view


def state(*, running: bool = False, held: int = 90, message: str | None = None) -> dict:
    return {
        "kind": "down", "label": "Message", "running": running,
        "at": time.time() + held if running else None, "held": held, "total": 90, "warn": 60, "alert": 10,
        "message": {"text": message, "until": None} if message else None,
    }


@pytest.fixture
def panel(boot: Callable[[str | None], Board], relay: FakeRelay) -> Board:  # noqa: F811
    relay.stage_offered = True
    machine = boot("nvs")
    wait_ready(machine)
    assert machine.uart is not None
    mark = machine.uart.mark()
    machine.uart.send_line(f"relay {relay.url}")
    machine.uart.wait_for_after(mark, r"console: relay set")
    relay.wait_checkins(1)
    return machine


def test_offered_only_while_the_module_is_on(panel: Board, relay: FakeRelay) -> None:
    wait_report(panel, lambda r: "stage" in r.options, "stage timer offered")
    relay.offer_stage(False)
    wait_report(panel, lambda r: "stage" not in r.options, "gone with the module off")


def test_the_clock_and_the_message(panel: Board, relay: FakeRelay) -> None:
    relay.set_stage(state())
    relay.set_feed([{"stream": "stage"}])
    wait_report(panel, lambda r: r.shows[0] == "stage", "pane 1 shows the stage timer")
    wait_request(relay, lambda q: q.get("stream") == "stage", "asked for the stage feed")
    wait_view(panel, r"view: report: pane 1 stage timer 1:30", "the time it was set to")

    relay.set_stage(state(message="Wrap up"))
    wait_view(panel, r"view: report: pane 1 stage timer 1:30, with a message", "the message is up")
    relay.set_stage(state())
    wait_view(panel, r"view: report: pane 1 stage timer 1:30(?!, with)", "and gone again")

    # Running, the panel counts with no further message.
    relay.set_stage(state(running=True))
    wait_view(panel, r"view: report: pane 1 stage timer 1:[01]\d", "counting down by itself")


def test_beside_captions_over_time(panel: Board, relay: FakeRelay) -> None:
    relay.set_stage(state(held=-45))
    relay.set_feed([{"stream": "transcription"}, {"stream": "stage"}])
    wait_report(panel, lambda r: r.split and r.shows[1] == "stage", "pane 2 shows the stage timer")
    wait_view(panel, r"view: report: pane 2 stage timer -0:45", "run over, with the minus sign")

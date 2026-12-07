"""The Clock feed on the panel (#222), against a fake Relay: offered only while Relay offers it, set by the operator like
any feed, asked for with the panel's id, one row for the time of day and one more each for a speaker and a next service,
**time passing costing no announcement**, and an older Relay saying so on the pane.

The fake copies native/relay-server/src/web/clock.rs's wire format by hand (`native/relay-server/tests/clock.rs` checks
the real server's side). The parsing, the words and the counting are `test_native.cpp`'s (`check_clock`).
"""

from __future__ import annotations

import time
from collections.abc import Callable

import pytest

from conftest import wait_ready
from fake_relay import FakeRelay
from qemu import Board
from test_feed_picker import relay, wait_report  # noqa: F401 - `relay` is a fixture
from test_propresenter_view import count, wait_request, wait_view


def state(*, speaker: bool = True, coming: bool = True, left: float = 312.4) -> dict:
    return {
        "utc_offset_s": -18000,
        "next": {"name": "Sunday", "starts_at": 4_000_000_000} if coming else None,
        "speaker": {"id": "12", "title": "Message", "left_s": left} if speaker else None,
        "amber_s": 120, "red_s": 30,
    }


@pytest.fixture
def panel(boot: Callable[[str | None], Board], relay: FakeRelay) -> Board:  # noqa: F811
    relay.clock_offered = True
    machine = boot("nvs")
    wait_ready(machine)
    assert machine.uart is not None
    mark = machine.uart.mark()
    machine.uart.send_line(f"relay {relay.url}")
    machine.uart.wait_for_after(mark, r"console: relay set")
    relay.wait_checkins(1)
    return machine


def test_offered_only_while_relay_offers_it(panel: Board, relay: FakeRelay) -> None:
    wait_report(panel, lambda r: "clock" in r.options, "clock offered")
    relay.offer_clock(False)
    wait_report(panel, lambda r: "clock" not in r.options, "gone when an older Relay does not offer it")


def test_the_clock_view(panel: Board, relay: FakeRelay) -> None:
    relay.set_clock(state())
    relay.set_feed([{"stream": "clock"}])
    wait_report(panel, lambda r: r.shows[0] == "clock", "pane 1 shows the clock")
    wait_request(relay, lambda q: q.get("stream") == "clock" and len(q.get("panel", "")) == 32, "asked with its id")
    wait_view(panel, r"view: report: pane 1 clock, 3 rows", "time, speaker and next service")

    # Time passing is not a change: the speaker's seconds move and the state is repeated.
    relay.set_clock(state(left=300.0))
    time.sleep(4)
    assert count(panel, r"captions\[0\]: clock changed") == 1

    relay.set_clock(state(speaker=False))
    wait_view(panel, r"view: report: pane 1 clock, 2 rows", "nothing LIVE")
    relay.set_clock(state(speaker=False, coming=False))
    wait_view(panel, r"view: report: pane 1 clock, 1 rows", "the time of day alone")


def test_beside_captions_with_an_item_run_over(panel: Board, relay: FakeRelay) -> None:
    relay.set_clock(state(left=-45.0))
    relay.set_feed([{"stream": "transcription"}, {"stream": "clock"}])
    wait_report(panel, lambda r: r.split and r.shows[1] == "clock", "pane 2 shows the clock")
    wait_view(panel, r"view: report: pane 2 clock, 3 rows", "pane 2 with all three rows")


def test_an_older_relay_says_so(panel: Board, relay: FakeRelay) -> None:
    relay.clock_offered = False
    relay.set_feed([{"stream": "clock"}])
    wait_report(panel, lambda r: r.shows[0] == "clock", "pane 1 stays on the clock")
    assert panel.uart is not None
    panel.uart.wait_for(r"captions\[0\]: Relay answered 400", timeout=30)
    wait_view(panel, r"view: report: pane 1 clock, 0 rows", "no rows without a message")

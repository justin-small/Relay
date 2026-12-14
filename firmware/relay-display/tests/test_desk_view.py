"""The sound desk views on the panel (#569), against a fake Relay: offered while Audio Mixers is on, the channel wall,
the micboard and the mics under the Status view.

The fake copies native/modules/audio_mixers/src/panel.rs's wire format by hand (its `tests/desks.rs` checks the real
one). The parsing, the dB text and the layout sums are `test_native.cpp`'s (`check_desk`).
"""

from __future__ import annotations

from collections.abc import Callable

import pytest

from conftest import wait_ready
from fake_relay import FakeRelay
from qemu import Board
from test_feed_picker import relay, wait_report  # noqa: F401 - `relay` is a fixture
from test_propresenter_view import wait_request, wait_view

REF = "0123456789abcdef"


def strips(muted: int) -> dict:
    return {"name": "FOH", "scene": "Sunday", "page": 1, "pages": 2, "strips": [
        {"n": n, "name": f"Ch {n}", "colour": "red", "db": -10.0, "muted": True if n <= muted else None} for n in range(1, 17)]}


@pytest.fixture
def panel(boot: Callable[[str | None], Board], relay: FakeRelay) -> Board:  # noqa: F811
    relay.desks = [{"ref": REF, "name": "FOH", "pages": 2}]
    machine = boot("nvs")
    wait_ready(machine)
    assert machine.uart is not None
    mark = machine.uart.mark()
    machine.uart.send_line(f"relay {relay.url}")
    machine.uart.wait_for_after(mark, r"console: relay set")
    relay.wait_checkins(1)
    return machine


def test_the_channel_wall(panel: Board, relay: FakeRelay) -> None:
    relay.set_desk("wall", strips(3))
    relay.set_feed([{"stream": "wall", "desk": REF, "page": 1}])
    wait_report(panel, lambda r: r.shows[0].startswith("wall"), "pane 1 shows the wall")
    wait_request(relay, lambda q: q.get("stream") == "desk" and q.get("desk") == REF and q.get("page") == "1",
                 "asked for that desk's first page")
    wait_view(panel, r"view: report: pane 1 wall 16 tiles, 3 muted", "sixteen strips")
    relay.set_desk("wall", strips(0))
    wait_view(panel, r"view: report: pane 1 wall 16 tiles, 0 muted", "follows the desk")


def test_the_micboard_beside_the_status_mics(panel: Board, relay: FakeRelay) -> None:
    relay.status_offered = True
    relay.set_desk("mics", {"tiles": [{"n": "1", "who": "Ann", "role": "Vocals", "muted": False},
                                      {"n": "2", "who": "Ben", "role": "Guitar", "muted": True}]})
    relay.set_status({"running": False, "input": {"state": "off", "dbfs": -60}, "languages": [], "viewers": 0,
                      "on_air": None, "streams": [], "desk": {"scene": "Sunday", "mics": [{"name": "Ann", "muted": False}]}})
    relay.set_feed([{"stream": "mics"}, {"stream": "status"}])
    wait_report(panel, lambda r: r.split and r.shows[0] == "micboard" and r.shows[1] == "status", "both panes")
    wait_request(relay, lambda q: q.get("stream") == "status" and q.get("desk") == "1", "the status asks for the mics")
    wait_view(panel, r"view: report: pane 1 micboard 2 tiles, 1 muted", "a tile per mic")

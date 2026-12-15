"""The Sound view on the panel (#149), against a fake Relay: the status feed's sound block as numbers and a spectrum,
called SPL only when calibrated, and a tap stepping through the meters.

The fake copies `Metering::public` (native/relay-audio/src/metering.rs) by hand. The parsing, the colours and the
thresholds are `test_native.cpp`'s (`check_sound`).
"""

from __future__ import annotations

from collections.abc import Callable

import pytest

from conftest import wait_ready
from fake_relay import FakeRelay
from qemu import Board
from test_caption_view import tap
from test_feed_picker import relay, wait_report  # noqa: F401 - `relay` is a fixture
from test_propresenter_view import wait_request, wait_view


def meter(a: float, *, calibrated: bool = True, state: str = "ok") -> dict:
    return {
        "state": state, "kind": "room", "calibrated": calibrated, "warn_db": 85, "limit_db": 95,
        "a_slow": a, "c_slow": a + 8, "leq_a": a - 1, "bands": [60.0] * 31,
    }


def status(*meters: tuple[str, str, dict]) -> dict:
    """A status message whose sound block holds these `(id, label, reading)`; the first is Relay's default."""
    out: dict = {"running": False, "input": {"state": "off", "dbfs": -60}, "languages": [], "viewers": 0,
                 "on_air": None, "streams": []}
    if meters:
        out["sound"] = {**meters[0][2], "sources": {i: {"label": label, **m} for i, label, m in meters}}
    return out


@pytest.fixture
def panel(boot: Callable[[str | None], Board], relay: FakeRelay) -> Board:  # noqa: F811
    relay.status_offered = True
    machine = boot("nvs")
    wait_ready(machine)
    assert machine.uart is not None
    mark = machine.uart.mark()
    machine.uart.send_line(f"relay {relay.url}")
    machine.uart.wait_for_after(mark, r"console: relay set")
    relay.wait_checkins(1)
    return machine


def test_the_levels_the_labels_and_a_tap(panel: Board, relay: FakeRelay) -> None:
    wait_report(panel, lambda r: "sound" in r.options, "sound offered")
    relay.set_status(status())
    relay.set_feed([{"stream": "sound"}])
    wait_report(panel, lambda r: r.shows[0] == "sound", "pane 1 shows the sound view")
    wait_request(relay, lambda q: q.get("stream") == "status" and q.get("sound") == "1", "asked for the sound")
    wait_view(panel, r"view: report: pane 1 sound idle", "no meter is on")

    relay.set_status(status(("m1", "Room", meter(72.4)), ("m2", "Lobby", meter(64.0, calibrated=False))))
    wait_view(panel, r"view: report: pane 1 sound Room: A 72 C 80 Leq 71 SPL, 31 bars, 1 of 2", "the levels")

    tap(panel, 640, 400)
    wait_view(panel, r"view: report: pane 1 sound Lobby: A 64 C 72 Leq 63 relative, 31 bars, 2 of 2",
              "a tap shows the next, not called SPL")

    relay.set_status(status(("m1", "Room", meter(72.4)), ("m2", "Lobby", meter(64.0, state="no_input"))))
    wait_view(panel, r"view: report: pane 1 sound Lobby: A -- C -- Leq -- SPL, 0 bars, 2 of 2", "no signal")


def test_beside_captions(panel: Board, relay: FakeRelay) -> None:
    relay.set_status(status(("m1", "Room", meter(90.0))))
    relay.set_feed([{"stream": "transcription"}, {"stream": "sound"}])
    wait_report(panel, lambda r: r.split and r.shows[1] == "sound", "pane 2 shows the sound view")
    wait_view(panel, r"view: report: pane 2 sound Room: A 90", "the level")

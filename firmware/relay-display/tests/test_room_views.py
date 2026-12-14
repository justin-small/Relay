"""A page of buttons (#380), one camera's tally (#246) and parent paging (#313) on the panel, against fakes.

The parsing and the words are `test_native.cpp`'s; the server's side is the Rust tests'. What only a running image
shows is here: the views come up, a tap goes where it should, a tally is not kept through a drop, and a panel sends its
paging key to no certificate but the one it was paired with.
"""

from __future__ import annotations

import time
from collections.abc import Callable

from fake_paging import FakePaging
from fake_relay import FakeRelay
from qemu import Board
from test_caption_view import HEIGHT, WIDTH, tap
from test_feed_picker import relay, wait_report  # noqa: F401 - `relay` is a fixture
from test_propresenter_view import wait_view
from test_surface_view import KEY, panel  # noqa: F401 - `panel` is a fixture

PAGE = "0123456789abcdef"


def wait_until(ready: Callable[[], bool], what: str, timeout: float = 60.0) -> None:
    deadline = time.monotonic() + timeout
    while not ready():
        assert time.monotonic() < deadline, f"waited {timeout}s for {what}"
        time.sleep(0.1)


def test_a_page_of_buttons_presses_its_page(panel: Board, relay: FakeRelay) -> None:  # noqa: F811
    relay.offer_room(button_pages=[{"page": PAGE, "name": "Lighting: Worship"}])
    relay.set_page({"title": "Lighting: Worship", "more": 0,
                    "buttons": [{"id": "00000000000000aa", "label": "Verse", "colour": "blue", "on": True}]})
    relay.set_button_key(KEY)
    assert panel.uart is not None
    panel.uart.wait_for(r"may press buttons", timeout=60)
    wait_report(panel, lambda r: f"page:{PAGE}" in r.options, "the page is offered")
    relay.set_feed([{"stream": "buttons", "page": PAGE}])
    wait_view(panel, r"view: report: pane 1 buttons, 1 shown", "one button")
    mark = panel.uart.mark()
    tap(panel, WIDTH // 2, HEIGHT // 2)
    panel.uart.wait_for_after(mark, r"buttons: 00000000000000aa: 200, Done")
    assert relay.page_presses == [(PAGE, "00000000000000aa", {"key": KEY})]


def test_a_tally_shows_the_camera_and_is_not_kept_through_a_drop(panel: Board, relay: FakeRelay) -> None:  # noqa: F811
    relay.offer_room(tally=[{"n": 3, "name": "Wide"}])
    relay.set_tally({"camera": 3, "name": "Wide", "program": True, "preview": False, "active": True, "known": True})
    wait_report(panel, lambda r: "tally:3" in r.options, "the camera is offered")
    relay.set_feed([{"stream": "tally", "camera": 3}])
    wait_view(panel, r"view: report: pane 1 tally, ON AIR", "on air")
    relay.set_tally({"camera": 3, "name": "Wide", "program": False, "preview": True, "active": True, "known": True})
    wait_view(panel, r"view: report: pane 1 tally, PREVIEW", "preview")
    relay.door.clear()
    relay.drop()
    wait_view(panel, r"view: report: pane 1 tally, NO TALLY", "no colour while the connection is down")
    relay.door.set()


def test_paging_pairs_pages_and_keeps_to_its_certificate(panel: Board, relay: FakeRelay) -> None:  # noqa: F811
    paging = FakePaging()
    port = paging.port
    try:
        relay.offer_room(paging={"port": port})
        wait_report(panel, lambda r: "paging" in r.options, "paging offered")
        relay.set_feed([{"stream": "paging"}])
        wait_until(lambda: any(what == "state" for what, _ in paging.requests), "the panel asks")
        key = paging.requests[0][1]["key"]
        wait_view(panel, rf"pane 1 paging, phase 1, 0 children, 0 paged, code \[{paging.code(key)}\]", "the code")

        paging.state = {"state": "ok", "room": "Room 3", "note": "", "more": 0, "pages": [],
                        "kids": [{"id": "101", "name": "Emma S.", "code": "X7K", "page": ""}]}
        wait_view(panel, r"pane 1 paging, phase 3, 1 children", "the room's list")
        # The child's row, then Page on the card that asks.
        # At 75% the header is 42 px: the row sits under the room's name, and the card's buttons 60 px below its middle.
        tap(panel, WIDTH // 2, 120)
        tap(panel, WIDTH * 3 // 4, 481)
        wait_until(lambda: any(what == "page" and body.get("kid") == "101" for what, body in paging.requests),
                   "the page is sent")
    finally:
        paging.close()
    other = FakePaging(port=port)
    try:
        wait_view(panel, r"pane 1 paging, phase 4", "another certificate is refused")
        assert other.requests == [], "nothing, and so no key, was sent to it"
    finally:
        other.close()

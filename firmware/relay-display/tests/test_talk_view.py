"""Push to talk on the panel (#827), against a fake Relay: a lane is offered while Talkback is on, holding the button
sends 100 ms chunks with the panel's key and ends the press on release, and **a panel the operator has not let talk
sends nothing**.

The fake copies native/modules/talkback/src/talk.rs by hand (`native/modules/talkback/tests/talkback.rs` checks the
real module's side). The request and the words are `test_native.cpp`'s (`check_talk`). The emulator has no codec, so
the audio is silence; the microphone itself is only tried on a board.
"""

from __future__ import annotations

from collections.abc import Callable

from fake_relay import FakeRelay
from qemu import Board
from test_caption_view import HEIGHT, WIDTH
from test_feed_picker import relay, wait_report  # noqa: F401 - `relay` is a fixture
from test_propresenter_view import wait_view
from test_surface_view import panel  # noqa: F401 - a board already talking to `relay`

KEY = "b" * 32
LANE = {"lane": "talkback", "name": "Production"}


def show(board: Board, relay: FakeRelay) -> None:  # noqa: F811
    relay.offer_talk([LANE])
    wait_report(board, lambda r: "talk talkback" in r.options or "talk" in r.options, "the lane offered")
    relay.set_feed([{"stream": "talk", "lane": "talkback"}])
    wait_view(board, r"view: report: pane 1 talk into talkback", "the talk pane")


def hold_and_release(board: Board, until: Callable[[], object]) -> None:
    assert board.uart is not None
    board.uart.send_line(f"touch {WIDTH // 2} {HEIGHT // 2}")
    until()
    board.uart.send_line("touch up")


def test_holding_the_button_sends_audio_until_it_is_let_go(panel: Board, relay: FakeRelay) -> None:  # noqa: F811
    relay.set_talk_key(KEY)
    show(panel, relay)
    assert panel.uart is not None
    mark = panel.uart.mark()
    hold_and_release(panel, lambda: panel.uart.wait_for_after(mark, r"talk: started", timeout=30))
    chunks = relay.wait_talk_end()
    panel.uart.wait_for_after(mark, r"talk: \d+ chunks, Sent")
    head, body = chunks[0]
    assert head["x-talk-key"] == KEY and head["x-talk-lane"] == "talkback" and head["x-talk-seq"] == "0"
    assert len(body) == 4800
    assert [h["x-talk-seq"] for h, _ in chunks] == [str(i) for i in range(len(chunks))]
    assert len({h["x-talk-id"] for h, _ in chunks}) == 1


def test_a_panel_not_let_talk_sends_nothing(panel: Board, relay: FakeRelay) -> None:  # noqa: F811
    show(panel, relay)
    assert panel.uart is not None
    mark = panel.uart.mark()
    hold_and_release(panel, lambda: panel.uart.wait_for_after(mark, r"talk: not allowed", timeout=30))
    assert relay.talk == []

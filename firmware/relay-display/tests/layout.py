"""Where the panel's controls are, in logical pixels, for the UI scale in `main/ui_scale.h`.

The firmware writes every size as `ui_px(<size at 100%>)`; this is the same rounding, with the scale read from the
header, so the tests' tap positions follow the scale. The numbers passed in are the sizes at 100%.
"""

import re
from pathlib import Path

_header = (Path(__file__).resolve().parent.parent / "main" / "boards" / "jc8012p4a1c.h").read_text()
SCALE_PCT = int(re.search(r"#define RELAY_UI_SCALE_PCT (\d+)", _header).group(1))


def ui_px(at_100: int) -> int:
    return (at_100 * SCALE_PCT + 50) // 100


# The JC8012P4A1C as it hangs on a wall.
WIDTH, HEIGHT = 1280, 800

HEADER_H = ui_px(56)

# The jump button: centred, `ui_px(20)` above the bottom edge.
JUMP_W, JUMP_H = ui_px(280), ui_px(64)
JUMP_X, JUMP_Y = WIDTH // 2, HEIGHT - ui_px(20) - JUMP_H // 2

# The menu button, at the top right.
MENU_W, MENU_H = ui_px(64), ui_px(44)
MENU_BUTTON = (WIDTH - ui_px(12) - MENU_W // 2, (HEADER_H - MENU_H) // 2 + MENU_H // 2)

# The settings page it opens, the whole screen (`caption_view.cpp`, landscape). The "Locked" strip, when it shows,
# moves what is under the top bar down, which none of these positions allow for.
_pad, _bar_h, _label_h, _gap = ui_px(32), ui_px(64), ui_px(36), ui_px(16)
_btn_h, _btn_gap, _thumb_h = ui_px(64), ui_px(12), ui_px(104)
_page_w, _page_h = WIDTH - 2 * _pad, HEIGHT - 2 * _pad
_left_w = ui_px(940)
_top = _bar_h + _gap
_count_y = _top + _label_h
_thumb_y = _count_y + _btn_h + _gap + _label_h
_preview_y = _thumb_y + _thumb_h + _gap + _label_h
_preview_h = _page_h - _btn_h - _label_h - _gap - _preview_y
_preview_w = _preview_h * WIDTH // HEIGHT

DONE = (_pad + _page_w - ui_px(140) // 2, _pad + _bar_h // 2)


def feed_count(count: int) -> tuple[int, int]:
    """The centre of the "Feeds on screen" button for `count`."""
    return _pad + (ui_px(120) + _btn_gap) * (count - 1) + ui_px(120) // 2, _pad + _count_y + _btn_h // 2


def arrangement(index: int) -> tuple[int, int]:
    """The centre of the `index`th arrangement picture for the count on screen."""
    width = _thumb_h * WIDTH // HEIGHT
    return _pad + (width + _btn_gap) * index + width // 2, _pad + _thumb_y + _thumb_h // 2


ONE_FEED, TWO_FEEDS = feed_count(1), feed_count(2)
# The two places of the side-by-side preview.
LEFT_TAB = (_pad + _preview_w // 4, _pad + _preview_y + _preview_h // 2)
RIGHT_TAB = (_pad + _preview_w * 3 // 4, LEFT_TAB[1])

_list_x = _left_w + _pad
_list_y = _top + _label_h
_row_h, _row_gap = ui_px(56), ui_px(8)


def feed_row(index: int, *, split: bool) -> tuple[int, int]:
    """The centre of the menu's `index`th feed. The list is in the same place for one feed and two."""
    return _pad + _list_x + (_page_w - _list_x) // 2, _pad + _list_y + _row_h // 2 + (_row_h + _row_gap) * index


# The notice under the header (a language that is not live) and the status dot's row.
NOTICE_Y = HEADER_H + ui_px(32) // 2
DOT_Y = HEADER_H // 2

# The take-control confirmation: centred; its "Take control" button at the bottom left.
CONFIRM_YES = (
    (WIDTH - ui_px(600)) // 2 + ui_px(30) + ui_px(250) // 2,
    (HEIGHT + ui_px(220)) // 2 - ui_px(24) - ui_px(72) // 2,
)

# The Settings page's other sections: the bar's Power, Bluetooth and Audio buttons, the first "+" under Audio, and
# the buttons under Power.
_after_done = _pad + _page_w - ui_px(140) - ui_px(200) - 2 * ui_px(12)
AUDIO_SECTION = (_after_done - ui_px(130) // 2, _pad + _bar_h // 2)
BLUETOOTH_SECTION = (_after_done - ui_px(130) - ui_px(12) - ui_px(170) // 2, _pad + _bar_h // 2)
POWER_SECTION = (_after_done - ui_px(130) - ui_px(170) - 2 * ui_px(12) - ui_px(130) // 2, _pad + _bar_h // 2)
_power_off_y = _pad + _bar_h + ui_px(16) + ui_px(96)
TURN_OFF = (_pad + ui_px(420) // 2, _power_off_y + ui_px(72) // 2)
FACTORY_RESET = (TURN_OFF[0], TURN_OFF[1] + ui_px(72) + ui_px(64) + ui_px(96))
VOLUME_UP = (_pad + ui_px(340) + ui_px(120) + ui_px(160) + ui_px(120) // 2, _pad + _bar_h + ui_px(16) + ui_px(72) // 2)

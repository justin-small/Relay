#pragma once

// The clock view on the glass (#222): a pane on the Clock feed (`kFeedClock`) under the header
// `caption_view.cpp` draws. Up to three rows, each a small name over large digits: the time of day, the speaker's
// time left while an item is LIVE (amber, then red, red with a minus sign once over), and the countdown to the next
// service. **The panel counts all three itself** between Relay's messages.
//
// The rules (parsing, counting, the words, the colours) are in `clock_format.h`, checked on a laptop. **Everything
// that draws runs on the LVGL task under `screen_lock`.**

#include <cstdint>

#include "clock_format.h"
#include "lvgl.h"

// Build the Clock pane `pane` (0 or 1) in `box`, a column `w` x `h`, reading caption slot `slot`.
void clock_view_build(int pane, lv_obj_t *box, int slot, int w, int h);

// Count on, and take in what changed.
void clock_view_tick(int pane, uint32_t now_ms);

// Stop drawing both panes; the objects go with the screen.
void clock_view_teardown();

// The console's `view`: what each clock pane shows.
void clock_view_report();

#pragma once

// The Parent paging view on the glass (#313): a pane on `kFeedPaging` under the header `caption_view.cpp` draws. The
// pairing code until the panel is paired; then who is paged now and the room's children, in one scrolling list. A tap on
// a child asks before it pages. Without CONFIG_RELAY_PAGING it only says the panel cannot. **Everything that draws runs
// on the LVGL task under `screen_lock`.**

#include <cstdint>

#include "lvgl.h"

// Build the Paging pane `pane` (0 or 1) in `box`, a column `w` x `h`.
void paging_view_build(int pane, lv_obj_t *box, int w, int h);

// Take in what changed.
void paging_view_tick(int pane, uint32_t now_ms);

// Stop drawing both panes; the objects go with the screen.
void paging_view_teardown();

// The console's `view`: what each Paging pane shows.
void paging_view_report();

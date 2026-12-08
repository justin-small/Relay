#pragma once

// The Tally view on the glass (#246): a pane on the Tally feed (`kFeedTally`) under the header `caption_view.cpp`
// draws, filled with the camera's colour. The rules are in `tally_format.h`. **Everything that draws runs on the LVGL
// task under `screen_lock`.**

#include <cstdint>

#include "lvgl.h"

// Build the Tally pane `pane` (0 or 1) in `box`, a column `w` x `h`, reading caption slot `slot`.
void tally_view_build(int pane, lv_obj_t *box, int slot, int w, int h);

// Take in what changed.
void tally_view_tick(int pane);

// Stop drawing both panes; the objects go with the screen.
void tally_view_teardown();

// The console's `view`: what each Tally pane shows.
void tally_view_report();

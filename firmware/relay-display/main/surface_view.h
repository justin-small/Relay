#pragma once

// The Buttons view on the glass (#223): a pane on the Buttons feed (`kFeedButtons`) under the header
// `caption_view.cpp` draws. A grid of the operator's buttons, and a line under it saying how the last press went.
// The rules are in `surface_format.h`. **Everything that draws runs on the LVGL task under `screen_lock`.**

#include <cstdint>

#include "lvgl.h"
#include "surface_format.h"

// Build the Buttons pane `pane` (0 or 1) in `box`, a column `w` x `h`, reading caption slot `slot`.
void surface_view_build(int pane, lv_obj_t *box, int slot, int w, int h);

// Take in what changed.
void surface_view_tick(int pane, uint32_t now_ms);

// Stop drawing both panes; the objects go with the screen.
void surface_view_teardown();

// The console's `view`: what each Buttons pane shows.
void surface_view_report();

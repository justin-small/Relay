#pragma once

// A signage screen's pictures on the glass (#211): a pane on the Signage feed (`kFeedSignage`) under the header
// `caption_view.cpp` draws. Each picture is fetched from Relay at the pane's size, decoded by the ESP32-P4's JPEG
// decoder on a task of its own, and put up for its seconds, cut or faded in. **Only the 10.1" panel has it**: a build
// for another chip says so in the pane.
//
// The rules (parsing, which picture is up) are in `signage_format.h`, checked on a laptop. **Everything that draws runs
// on the LVGL task under `screen_lock`.**

#include <cstdint>

#include "lvgl.h"

// Build the Signage pane `pane` (0 or 1) in `box`, a column `w` x `h`, reading caption slot `slot`.
void signage_view_build(int pane, lv_obj_t *box, int slot, int w, int h);

// Take in what changed, and move on when a picture's time is up.
void signage_view_tick(int pane, uint32_t now_ms);

// Stop drawing both panes; the objects go with the screen.
void signage_view_teardown();

// The console's `view`: what each signage pane shows.
void signage_view_report();

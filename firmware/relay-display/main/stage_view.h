#pragma once

// The Stage timer view (#930): a pane on the stage feed (`kFeedStage`) under the header. The clock as large as
// fits, its label, and the message to the stage in a box under it while there is one. **All of it runs on the LVGL
// task**; `caption_view.cpp` calls these. `pane` is 0 or 1.

#include <cstdint>

#include "lvgl.h"

// Make this pane's clock inside `box` (`w` x `h`), reading caption slot `slot`.
void stage_view_build(int pane, lv_obj_t *box, int slot, int w, int h);

// Count, colour, and show or drop the message. `now_ms` is `lv_tick_get()`.
void stage_view_tick(int pane, uint32_t now_ms);

// The screen is going: forget every object.
void stage_view_teardown();

// One log line for the emulator and a bench: what each pane shows.
void stage_view_report();

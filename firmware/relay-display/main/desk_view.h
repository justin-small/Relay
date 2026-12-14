#pragma once

// The sound desk views (#569): a pane on the wall feed (`kFeedWall`) draws a page of sixteen strips with their names,
// colours and faders, and one on the micboard feed (`kFeedMics`) a tile per mic, green while live, red while muted and
// grey while the desk has not said. Read-only. `desk_format.h` has the rules.
//
// Everything here runs on the LVGL task with its lock held, like `caption_view.cpp`, which owns the pane.

#include <cstdint>

#include "lvgl.h"

void desk_view_build(int pane, lv_obj_t *box, int slot, int w, int h);
void desk_view_tick(int pane, uint32_t now_ms);
void desk_view_teardown();
void desk_view_report();

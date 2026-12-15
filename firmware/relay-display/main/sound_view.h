#pragma once

// The Sound view (#149), on the 10.1" panel: a pane on `kFeedSound` shows the room's level (A slow, C slow and the
// one-minute Leq(A)) over a 31-band spectrum. With more than one meter or source, a tap shows the next. It takes its
// memory only while a pane shows it. Every function runs on the LVGL task under `screen_lock`.

#include <cstdint>

#include "lvgl.h"

void sound_view_build(int pane, lv_obj_t *box, int slot, int w, int h);
void sound_view_tick(int pane);
void sound_view_teardown();

// One log line per built pane, for the emulator suite.
void sound_view_report();

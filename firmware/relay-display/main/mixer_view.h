#pragma once

// The sound desk as a mixer (#1276, #1277): what a full-screen channel wall on the JC8012P4A1C becomes once the panel is
// paired with the desk. `desk_view.cpp` owns the pane and its read-only wall, which shows while the panel is not paired;
// this is drawn over it. `mixer_client.h` is the desk, `mixer_format.h` the rules. LVGL task only.

#include "sdkconfig.h"

#if CONFIG_IDF_TARGET_ESP32P4

#include <cstdint>

#include "lvgl.h"

// The height at the foot of the pane the read-only wall leaves for the pairing bar; 0 when this pane cannot be a mixer.
int mixer_view_room(int w, int h, const char *pick);
void mixer_view_build(lv_obj_t *box, int w, int h, const char *pick);
// True while the mixer covers the wall, which then has nothing to draw.
bool mixer_view_tick();
void mixer_view_teardown();

// One strip's fader scale, which the read-only wall draws too.
void mixer_view_scale(lv_event_t *event);

#endif

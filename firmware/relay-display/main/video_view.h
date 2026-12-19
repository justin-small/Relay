#pragma once

#include "lvgl.h"

// Live video on the whole glass (`kFeedVideo`), on the 10.1" panel. Relay sends each frame as a JPEG of the glass,
// already turned for this panel, and the decoder writes it into the frame buffer that is not being shown; LVGL's
// drawing is held back meanwhile (`display_video_begin`). A tap, the menu, or a message over the screen brings the
// ordinary picture back for a while.
//
// Every call is the LVGL task's, with the screen lock held.

// `sole` is whether this is the only pane: video takes the whole screen or none of it.
void video_view_build(lv_obj_t *box, const char *number, int w, int h, bool sole);
void video_view_tick(uint32_t now_ms, bool menu_open);
void video_view_teardown();
void video_view_report();

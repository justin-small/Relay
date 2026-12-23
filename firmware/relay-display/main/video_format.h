#pragma once

// The video pane's pause after a tap, with no LVGL in it. `test_native.cpp` checks it.

#include <cstdint>

// The millisecond counter wraps at 49.7 days, so "not paused" is its own flag: no time value can mean it.
struct video_pause {
    bool on = false;
    uint32_t until = 0;

    void start(uint32_t now_ms, uint32_t for_ms)
    {
        on = true;
        until = now_ms + for_ms;
    }

    bool paused(uint32_t now_ms)
    {
        if (on && static_cast<int32_t>(until - now_ms) <= 0) {
            on = false;
        }
        return on;
    }
};

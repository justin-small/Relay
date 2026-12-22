#pragma once

// What a tap carries in LVGL's user data: the pane and an index in it, never a pointer into data a redraw may
// change. No LVGL here, so `test_native.cpp` checks it on a laptop.

#include <cstdint>

#include "settings_format.h"

constexpr intptr_t pane_tag(int pane, int index)
{
    return (static_cast<intptr_t>(pane) << 16) | (index & 0xFFFF);
}

constexpr int pane_tag_index(intptr_t tag)
{
    return static_cast<int>(tag & 0xFFFF);
}

// The pane, or -1 for one this board does not have: a tap is dropped, not moved to another pane.
constexpr int pane_tag_pane(intptr_t tag, int panes = kFeedPanes)
{
    const intptr_t pane = tag >> 16;
    return pane >= 0 && pane < panes ? static_cast<int>(pane) : -1;
}

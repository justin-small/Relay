#pragma once

// The Power, Bluetooth and Audio sections of the 10.1" panel's Settings page. `caption_view.cpp` owns the page and
// its bar; these draw the rest of it.

#include <cstdint>

#include "lvgl.h"

enum class settings_section { feeds, bluetooth, audio, power };

struct device_page {
    lv_obj_t *card;
    int width;
    int top;                                   // where the section starts, under the bar
    lv_obj_t *(*button)(lv_obj_t *parent, const char *label, int w, int h, bool selected, lv_event_cb_t cb,
                        void *arg);
    bool (*locked)();                          // the operator's lock refuses a change
    void (*changed)();                         // draw the page again on the next tick
};

// Forget a button tapped once; on opening a section.
void device_page_reset();
void device_page_build(settings_section which, const device_page &page);
// Changes whenever what a section shows has changed by itself (the headset connecting, say).
uint32_t device_page_revision(settings_section which);

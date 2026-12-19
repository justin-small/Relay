#pragma once

// The Talk view (#827): a pane on `kFeedTalk` is one button. Held, the panel is heard in a talkback lane; let go,
// it is not. The pane turns red while it is heard. **Everything but `talk_client_start` runs on the LVGL task.**

#include <cstdint>

#include "esp_err.h"
#include "lvgl.h"
#include "settings.h"

// The task that sends what is said, on a PSRAM stack. Idle until a button is held.
esp_err_t talk_client_start(const relay_settings_t &settings);

void talk_view_build(int pane, lv_obj_t *box, const char *lane, int w, int h);
// `offered`: whether Relay still offers this pane's lane (Talkback on, the lane there).
void talk_view_tick(int pane, bool offered);
// Lets go first: a pane taken down mid-press must not keep listening.
void talk_view_teardown();
void talk_view_report();

#pragma once

// Sends a Buttons pane's presses (#223) from a task of its own, one at a time. The requests are `surface_format.h`'s.

#include <cstdint>

#include "esp_err.h"
#include "settings_format.h"
#include "surface_format.h"

struct surface_client_state {
    surface_result result = surface_result::none;
    uint32_t at_ms = 0;
};

esp_err_t surface_client_start(const relay_settings_t &settings);

// A tap on `page` (empty for the operator's own buttons). False while the last press is still waiting for its answer,
// or for an id that is not one.
bool surface_client_press(const char *button, const char *page);

surface_client_state surface_client_get();

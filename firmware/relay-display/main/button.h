#pragma once

#include "esp_err.h"

// The BOOT button. Let go within five seconds and the panel turns off (JC8012P4A1C only; a press turns it on
// again); let go after five and the setup network opens, as the serial console's `recover`; hold on for
// fifteen and it is a factory reset and a restart. The screen says which while the button is down.
// `button_policy.h` decides what a press means.

// The Settings page's Power section asks for the same two things. The button's task does them on its next
// sample, off the screen's task.
void button_request_off();
void button_request_factory_reset();

// If the panel was turned off, waits here with everything off until the button or the screen is pressed, then restarts.
// Returns at once otherwise. Called from `app_main` after the backlight is made dark and before anything
// else is started.
void button_stay_off();

// Configure the BOOT pin and start its sampling task. Called once from `app_main`, after `screen_start` and
// `provision_start`. The emulator has no button, so its task only answers the Settings page (`button.cpp`).
esp_err_t button_start();

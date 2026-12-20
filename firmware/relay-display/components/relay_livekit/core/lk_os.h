// Added by Relay: the few media_lib_sal calls the SDK used, on FreeRTOS.
#pragma once

#include <string.h>
#include "freertos/FreeRTOS.h"
#include "freertos/event_groups.h"
#include "freertos/task.h"

static inline void lk_sleep(uint32_t ms) { vTaskDelay(pdMS_TO_TICKS(ms)); }

static inline bool lk_thread(const char *name, void (*fn)(void *), void *arg)
{
    bool peer = strncmp(name, "lk_peer", 7) == 0;
    return xTaskCreatePinnedToCore(fn, name, peer ? 25 * 1024 : 4 * 1024, arg, peer ? 18 : 15, NULL, 1) == pdPASS;
}

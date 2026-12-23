// The tones' player. `chime.h` says what it does.

#include "chime.h"

#include "sdkconfig.h"

#if CONFIG_IDF_TARGET_ESP32P4

#include "esp_heap_caps.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/idf_additions.h"
#include "freertos/queue.h"
#include "freertos/task.h"
#include "talk_format.h"
#include "talk_mic.h"

static_assert(kChimeRate == kTalkRate);

namespace {

const char *TAG = "chime";

// A tone held back longer than this for push-to-talk is old news.
constexpr TickType_t kChimeStale = pdMS_TO_TICKS(30000);

QueueHandle_t s_queue = nullptr;

void sound(chime_kind kind)
{
    static int16_t pcm[kChimeChunk];
    const size_t length = chime_length(kind);
    talk_play_hold();
    TickType_t woke = xTaskGetTickCount();
    for (size_t at = 0, chunk = 0; at < length && !talk_mic_busy(); at += kChimeChunk, ++chunk) {
        for (size_t i = 0; i < kChimeChunk; ++i) {
            pcm[i] = chime_sample(kind, at + i);
        }
        talk_play(pcm, kChimeChunk);
        // Kept to two chunks ahead: what is already queued still sounds after a button is pressed.
        if (chunk >= 2) {
            vTaskDelayUntil(&woke, pdMS_TO_TICKS(20));
        }
    }
    talk_play_end();
    talk_play_release();
}

void task(void *)
{
    for (;;) {
        chime_kind kind;
        if (xQueueReceive(s_queue, &kind, portMAX_DELAY) != pdTRUE) {
            continue;
        }
        const TickType_t asked = xTaskGetTickCount();
        while (talk_mic_busy() && xTaskGetTickCount() - asked < kChimeStale) {
            vTaskDelay(pdMS_TO_TICKS(100));
        }
        if (!talk_mic_busy()) {
            ESP_LOGI(TAG, "tone %d", static_cast<int>(kind));
            sound(kind);
        }
    }
}

}  // namespace

void chime_start()
{
    if (s_queue != nullptr) {
        return;
    }
    s_queue = xQueueCreate(4, sizeof(chime_kind));
    if (s_queue == nullptr ||
        xTaskCreateWithCaps(task, "chime", 8192, nullptr, 5, nullptr, MALLOC_CAP_SPIRAM) != pdPASS) {
        ESP_LOGE(TAG, "not enough memory");
    }
}

void chime_play(chime_kind kind)
{
    if (s_queue != nullptr) {
        xQueueSend(s_queue, &kind, 0);
    }
}

#else

void chime_start()
{
}

void chime_play(chime_kind)
{
}

#endif

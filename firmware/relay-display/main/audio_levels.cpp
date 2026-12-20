#include "audio_levels.h"

#include <cstdint>

#include "esp_log.h"
#include "nvs.h"
#include "relay_headset.h"

namespace {

constexpr int kCount = static_cast<int>(audio_level::count);
// The panel's own microphone is quiet at the codec's start, and so are the AirPods': hence the starting gains.
const audio_range kRanges[kCount] = {
    {"Headset volume", "%", 0, 100, 10, 70},
    {"Headset microphone", "%", 100, 600, 50, 300},
    {"Panel microphone", " dB", 0, 42, 3, 30},
    {"Panel speaker", "%", 0, 100, 10, 70},
};
const char *const kKeys[kCount] = {"hs_vol", "hs_mic", "panel_mic", "panel_spk"};
int s_values[kCount] = {70, 300, 30, 70};

void apply(audio_level which)
{
    if (which == audio_level::headset_volume) {
        headset_set_volume(s_values[static_cast<int>(which)]);
    }
}

}  // namespace

const audio_range &audio_level_range(audio_level which)
{
    return kRanges[static_cast<int>(which)];
}

int audio_level_get(audio_level which)
{
    return s_values[static_cast<int>(which)];
}

void audio_level_step(audio_level which, int by)
{
    const int i = static_cast<int>(which);
    const audio_range &r = kRanges[i];
    int v = s_values[i] + by * r.step;
    v = v < r.low ? r.low : v > r.high ? r.high : v;
    if (v == s_values[i]) {
        return;
    }
    s_values[i] = v;
    ESP_LOGI("audio", "audio: %s %d", kKeys[i], v);
    apply(which);
    nvs_handle_t h;
    if (nvs_open("audio", NVS_READWRITE, &h) == ESP_OK) {
        nvs_set_i32(h, kKeys[i], v);
        nvs_commit(h);
        nvs_close(h);
    }
}

void audio_levels_load()
{
    nvs_handle_t h;
    if (nvs_open("audio", NVS_READONLY, &h) == ESP_OK) {
        for (int i = 0; i < kCount; ++i) {
            int32_t v = 0;
            if (nvs_get_i32(h, kKeys[i], &v) == ESP_OK && v >= kRanges[i].low && v <= kRanges[i].high) {
                s_values[i] = static_cast<int>(v);
            }
        }
        nvs_close(h);
    }
    apply(audio_level::headset_volume);
}

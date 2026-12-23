#pragma once

// The tones the panel sounds (#1137): a parent page arriving on the paging pane, and an alert flashing. No ESP-IDF
// here, so `test_native.cpp` checks them; `chime.cpp` plays them.

#include <cmath>
#include <cstddef>
#include <cstdint>

#include "alert_format.h"

enum class chime_kind : uint8_t { page, alert_info, alert_attention, alert_urgent };

inline chime_kind chime_for_alert(alert_level level)
{
    return level == alert_level::info        ? chime_kind::alert_info
           : level == alert_level::attention ? chime_kind::alert_attention
                                             : chime_kind::alert_urgent;
}

constexpr uint32_t kChimeRate = 24000;                  // the speaker's (`kTalkRate`)
constexpr size_t kChimeChunk = kChimeRate / 50;         // 20 ms
constexpr size_t kChimeSlot = kChimeChunk * 10;         // each note's place: 200 ms
constexpr size_t kChimeSound = kChimeChunk * 8;         // of which 160 ms sound
constexpr size_t kChimeLead = kChimeChunk * 3;          // silence first: the speaker's amplifier takes a moment
constexpr size_t kChimeFade = kChimeRate / 125;         // 8 ms in and out, so a note does not click
constexpr float kChimePeak = 13000.0f;

struct chime_tune {
    uint8_t count;
    uint16_t hz[3];
};

inline chime_tune chime_notes(chime_kind kind)
{
    switch (kind) {
    case chime_kind::page: return {2, {660, 880, 0}};               // a rising pair
    case chime_kind::alert_info: return {1, {880, 0, 0}};
    case chime_kind::alert_attention: return {2, {880, 880, 0}};
    default: return {3, {1320, 1320, 1320}};
    }
}

inline size_t chime_length(chime_kind kind)
{
    return kChimeLead + chime_notes(kind).count * kChimeSlot;
}

inline int16_t chime_sample(chime_kind kind, size_t at)
{
    if (at < kChimeLead || at >= chime_length(kind)) {
        return 0;
    }
    at -= kChimeLead;
    const uint16_t hz = chime_notes(kind).hz[at / kChimeSlot];
    const size_t in = at % kChimeSlot;
    if (in >= kChimeSound) {
        return 0;
    }
    const size_t edge = in < kChimeSound - in ? in : kChimeSound - in;
    const float fade = edge < kChimeFade ? static_cast<float>(edge) / kChimeFade : 1.0f;
    return static_cast<int16_t>(kChimePeak * fade * sinf(6.2831853f * hz * static_cast<float>(in) / kChimeRate));
}

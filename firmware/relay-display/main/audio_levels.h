#pragma once

// How loud things are, set on the panel's Audio settings and kept in NVS.

enum class audio_level { headset_volume, headset_mic, panel_mic, panel_speaker, count };

struct audio_range {
    const char *label;
    const char *unit;
    int low, high, step, start;
};

const audio_range &audio_level_range(audio_level which);
int audio_level_get(audio_level which);
// One step up (`by` 1) or down (-1), held inside the range, saved, and applied to what is playing.
void audio_level_step(audio_level which, int by);
// Read what is stored and hand the headset its volume. Once, after NVS is up.
void audio_levels_load();

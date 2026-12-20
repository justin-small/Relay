// Added by Relay: the sound goes in and out through these, instead of esp_capture and av_render.
#pragma once

#include <stdint.h>

/// Opus in and out of a room. Both are called from the SDK's own tasks and must not block for long.
typedef struct {
    /// The microphone is wanted from now on, or no longer.
    void (*start)(void *ctx);
    void (*stop)(void *ctx);
    /// Copies the next encoded packet into `packet` and returns its length, or 0 when none is waiting.
    int (*read)(void *ctx, uint8_t *packet, int cap);
    /// One encoded packet heard in the room.
    void (*write)(void *ctx, const uint8_t *packet, int len);
    void *ctx;
} livekit_audio_io_t;

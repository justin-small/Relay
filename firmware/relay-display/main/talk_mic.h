#pragma once

// The panel's microphone (#827): 24 kHz mono 16-bit. On the JC8012P4A1C it is the ES8311's own input; a build
// with no codec (the emulator) reads silence at the same pace.

#include <cstddef>
#include <cstdint>

// Play on the panel's speaker, 24 kHz mono 16-bit, waiting for room (the intercom). Nothing where there is none.
void talk_speaker_write(const int16_t *pcm, size_t samples);

// Start listening. False when the codec does not answer.
bool talk_mic_open();
// Fill `out` with the next `len` bytes, waiting for them. False when the microphone stopped answering.
bool talk_mic_read(void *out, size_t len);
void talk_mic_close();

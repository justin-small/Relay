#pragma once

// The panel's microphone (#827): 24 kHz mono 16-bit. On the JC8012P4A1C it is the ES8311's own input; a build
// with no codec (the emulator) reads silence at the same pace.

#include <cstddef>

// Start listening. False when the codec does not answer.
bool talk_mic_open();
// Fill `out` with the next `len` bytes, waiting for them. False when the microphone stopped answering.
bool talk_mic_read(void *out, size_t len);
void talk_mic_close();

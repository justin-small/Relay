#pragma once

// Sound a tone on the panel's speaker, or its headset (#1137). Never over an open push-to-talk: a tone asked for
// while the microphone is open waits for it to close, and one already sounding is cut. Nothing on a board with no
// speaker.

#include "chime_format.h"

void chime_start();
// From any task; returns at once.
void chime_play(chime_kind kind);

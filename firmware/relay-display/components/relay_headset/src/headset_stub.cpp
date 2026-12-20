// No radio on this chip.

#include <cstring>

#include "relay_headset.h"

void headset_start(const char *) {}
void headset_get(headset_status *out) { memset(out, 0, sizeof *out); }
void headset_search() {}
void headset_connect(int) {}
void headset_connect_saved() {}
void headset_disconnect() {}
void headset_forget() {}
void headset_test_tone() {}
void headset_update_radio() {}
void headset_set_volume(int) {}
bool headset_play(const int16_t *, size_t, uint32_t) { return false; }
void headset_play_end() {}
bool headset_mic_open(int) { return false; }
bool headset_mic_read(void *, size_t) { return false; }
void headset_mic_close() {}

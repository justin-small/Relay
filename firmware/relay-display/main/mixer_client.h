#pragma once
#include "sdkconfig.h"
#if CONFIG_IDF_TARGET_ESP32P4
#include "mixer_format.h"

namespace mixer {
void load();
bool save(const char *form);
bool matches(const char *pick);
struct Status {
    bool online = false;
    bool armed = false;
    bool busy = false;
    int selected = 0;
    char detail[384] = {};
    char notice[96] = {};
};
void read(int page, int bank, desk_state &snapshot, Status &status);
void select(int input);
void arm(bool enabled);
bool request(Action action, int input, int value, int before);
}
#endif

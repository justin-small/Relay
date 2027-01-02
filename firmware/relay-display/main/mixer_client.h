#pragma once

// The client of the sound desk a full-screen pane controls (#1276, #1277): its pairing, its two tasks (the desk's stream, and
// one request at a time), and the banks kept in NVS. `mixer_format.h` has the rules. Everything here is called on the LVGL
// task and answers at once.

#include "sdkconfig.h"

#if CONFIG_IDF_TARGET_ESP32P4

#include "mixer_format.h"

namespace mixer {

// Read the pairing and the banks from NVS. Banks of a panel set up before pairing are moved over; its API token is kept,
// unused, until the panel is paired and then erased.
void load(const char *panel_id);

struct Status {
    Phase phase = Phase::off;
    bool online = false;       // the desk is connected and the stream is fresh
    bool armed = false;
    bool busy = false;         // a change is waiting or on its way
    bool old_token = false;    // this panel still holds the API token it was set up with
    char code[kPagingPairCodeBytes] = {};
    char notice[96] = {};      // what became of the last change, for a few seconds
    bool failed = false;       // and whether it was refused
    uint32_t desk_rev = 0;     // change when there is something new to copy
    uint32_t levels_rev = 0;
    uint32_t read_rev = 0;
};

// The pane shows the desk `pick` ("<ref>:<page>"). Call on every tick: the tasks stop asking soon after it stops.
bool want(const char *pick);
void get(Status *out);
void get_desk(Desk *out);
void get_levels(Levels *out);
void get_channel(Channel *out);
void get_sends(Sends *out);
void get_scenes(Scenes *out);

void pair();                   // ask for the pane's desk with a new key
void pair_cancel();
void arm(bool on);
// One change, refused here when the panel is locked, not armed, offline, busy or the strip has moved since.
bool change(const Job &job);
// One reading: the words say what, and are empty while it is well. False when another request is on its way.
bool read_channel(int input);
bool read_sends(const char *to);
bool read_scenes();

const Bank (&banks())[kBanks];
bool save_banks(const Bank (&banks)[kBanks]);

}  // namespace mixer

#endif

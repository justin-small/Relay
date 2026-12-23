#pragma once

// The panel's Bluetooth headset (AirPods) on the JC8012P4A1C, through the ESP32-C6 running Relay's radio
// firmware (`firmware/relay-radio`). Every call returns at once; a task of this component does the work and
// `headset_get` says where it has got to. A build for another chip reports `unsupported` and does nothing.

#include <cstddef>
#include <cstdint>

enum class headset_state : uint8_t {
    unsupported,      // this board has no radio for it
    starting,
    needs_radio,      // the co-processor does not run Relay's radio firmware
    updating_radio,   // it is being sent; the panel restarts when it is done
    ready,            // nothing connected; a saved headset is listened for
    searching,
    connecting,
    connected,
    failed,           // Bluetooth did not start
};

constexpr int kHeadsetFound = 6;

struct headset_device {
    uint8_t addr[6];
    char name[64];
};

struct headset_status {
    headset_state state;
    char name[64];       // the connected headset, or the saved one
    bool saved;          // a pairing is remembered
    bool mic;            // the connected headset's microphone can be used
    bool can_update;     // this build carries the radio firmware
    bool update_offered; // the radio runs an older build of it than this one
    int update_percent;  // while `updating_radio`
    char note[48];       // why the last action did not work; empty otherwise
    headset_device found[kHeadsetFound];
    int found_count;
};

// Once, after the network has started. `name` is what headsets see.
void headset_start(const char *name);
void headset_get(headset_status *out);

void headset_search();                 // about 7 s; results in `found`
void headset_connect(int found_index);
void headset_connect_saved();
void headset_disconnect();
void headset_forget();
void headset_test_tone();
void headset_update_radio();
void headset_set_volume(int percent);  // 0..100

// Play mono 16-bit sound in the connected headset, waiting for room. False with no headset. `end` once no more is
// coming, so the radio stops streaming.
bool headset_play(const int16_t *pcm, size_t samples, uint32_t rate);
void headset_play_end();

// The connected headset's microphone as 24 kHz mono 16-bit, for push to talk. `open` is false with no headset
// microphone; `read` fills `out`, waiting, and is false when the headset stopped sending.
bool headset_mic_open(int gain_percent);
bool headset_mic_read(void *out, size_t len);
void headset_mic_close();
